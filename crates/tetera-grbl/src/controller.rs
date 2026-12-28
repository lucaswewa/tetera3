//! The protocol over a [`Link`]: lines answered `ok` or `error:N` in order and sent within
//! the controller's receive buffer, the real-time bytes, reports asked for at a pace with the
//! controller's silence seen, and what it pushes, handed on as [`Event`]s.
//!
//! What it counts on, from grbl 1.1's and grblHAL's documentation (`docs/hardware/grblhal.md`,
//! ADR-0026):
//!
//! - **Each line is answered once, in order,** `ok` or `error:N`, so an answer is matched to
//!   its line by order alone. Lines go while their bytes, newlines counted, fit in the receive
//!   buffer that `$I` gives, less one; until `$I` is read, grbl's 128 bytes, less one.
//! - **An error repeats.** At compatibility level 0, grblHAL answers the lines after an error
//!   with the same error until an empty line or a `$` command, which it takes as it comes.
//!   Such an answer is [`Reply::Repeated`]: the line wasn't tried. Before the next line after
//!   an error, the controller sends an empty line, so that line is tried.
//! - **A welcome means a reset,** asked for or not: the lines waiting for an answer won't get
//!   one, and fail.
//! - **There is no welcome to count on** on connecting: [`Controller::greet`] listens, then
//!   asks with 0x87 and `$I+`.
//! - **No `?` is answered while it homes:** no report is due from `$H` until its answer.

use crate::codes;
use crate::link::{self, Address, Got, Link, Lost, Port};
use crate::parse::{self, BuildInfo, Line, Report, Settings, State, Welcome};
use crate::record::Recorder;
use crate::watch::{self, Look, Wakes, lock};
use std::collections::VecDeque;
use std::fmt;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, ErrorKind, MonoTime, Result};
use tetera_hal::Events;

/// How long a [`Controller`] waits for grblHAL, and how often it asks for a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// How long [`Controller::greet`] listens before it asks anything, and then waits for an
    /// answer to 0x87; the poller asks nothing before it has passed. grblHAL advises half a
    /// second.
    pub hello: Duration,
    /// How long an answer may take: a safety net, as a controller answers in milliseconds.
    pub answer: Duration,
    /// How often to ask for a report unasked, and when the controller's silence loses the
    /// link; None asks only when a caller does.
    pub pace: Option<Pace>,
}

impl Default for Options {
    /// Half a second's hello, 5 s for an answer, and [`Pace::default`].
    fn default() -> Self {
        Self {
            hello: Duration::from_millis(500),
            answer: Duration::from_secs(5),
            pace: Some(Pace::default()),
        }
    }
}

/// How often the controller asks for a report unasked, and how long it waits for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pace {
    /// While the controller may be moving: a line is waiting for its answer, one was answered
    /// since the last `?`, or the last report says so. grbl 1.1 advises 5 reports a second
    /// at most on a serial port.
    pub moving: Duration,
    /// While it is still, or None to ask nothing more until it may be moving.
    pub still: Option<Duration>,
    /// How long a `?` may go unanswered, homing and resets aside, before the link is closed
    /// as silent.
    pub silence: Duration,
}

impl Default for Pace {
    /// 5 reports a second while moving, one a second while still, and 2 s of silence.
    fn default() -> Self {
        Self {
            moving: Duration::from_millis(200),
            still: Some(Duration::from_secs(1)),
            silence: Duration::from_secs(2),
        }
    }
}

/// grbl's real-time commands that this crate sends: a byte each, acted on as it comes, even
/// in the middle of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RealTime {
    /// `?`: a status report.
    Report,
    /// `~`: start, or resume after a hold.
    Resume,
    /// `!`: a feed hold, slowing to a stop.
    Hold,
    /// 0x18, Ctrl-X: a soft reset, which empties the buffers; while moving, it alarms.
    Reset,
    /// 0x85: cancels a jog, slowing to a stop, and empties the jogs queued.
    JogCancel,
    /// 0x87, grblHAL's: a full report, every field in it.
    FullReport,
}

impl RealTime {
    /// Its byte.
    pub fn byte(self) -> u8 {
        match self {
            RealTime::Report => b'?',
            RealTime::Resume => b'~',
            RealTime::Hold => b'!',
            RealTime::Reset => 0x18,
            RealTime::JogCancel => 0x85,
            RealTime::FullReport => 0x87,
        }
    }
}

/// A line sent, for its answer: [`Controller::answer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticket(u64);

/// How the controller answered a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// `ok`: taken.
    Ok,
    /// `error:N`: refused.
    Error(u16),
    /// `error:N` for an error before it, as grblHAL refuses the lines after an error until
    /// an empty line or a `$` command: the line wasn't tried.
    Repeated(u16),
}

/// A line's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    /// The line, as sent.
    pub command: String,
    /// How the controller answered it.
    pub reply: Reply,
    /// The lines that came before its answer, other than reports: `$$`'s settings, `$I`'s
    /// build, a `[GC:…]`, and any message or alarm pushed meanwhile.
    pub lines: Vec<String>,
    /// When it was sent.
    pub sent: MonoTime,
    /// When its answer came.
    pub at: MonoTime,
}

impl Answer {
    /// The answer if it is `ok`; a [`Hardware`](ErrorKind::Hardware) error, saying why, if
    /// the line was refused.
    pub fn check(self) -> Result<Answer> {
        match self.reply {
            Reply::Ok => Ok(self),
            Reply::Error(n) => Err(Error::hardware(format!(
                "'{}' was refused: {}",
                self.command,
                codes::describe_error(n)
            ))),
            Reply::Repeated(n) => Err(Error::hardware(format!(
                "'{}' was refused, as a line before it was: {}",
                self.command,
                codes::describe_error(n)
            ))),
        }
    }
}

/// What the controller says unasked, or that a caller didn't wait for, as it comes.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A status report, asked for or pushed.
    Report {
        /// When it came.
        at: MonoTime,
        /// The report.
        report: Report,
    },
    /// `ALARM:N`: the controller is in alarm, locked.
    Alarm {
        /// When it came.
        at: MonoTime,
        /// Its number: [`codes::alarm`].
        code: u16,
    },
    /// The welcome: the controller was reset, or restarted; what waited for an answer failed.
    Reset {
        /// When it came.
        at: MonoTime,
        /// The welcome line.
        welcome: Welcome,
    },
    /// A bracketed message, `[MSG:…]` and the others, as it came.
    Message {
        /// When it came.
        at: MonoTime,
        /// Before its first colon: `MSG`, `GC`, `VER`, ...
        key: String,
        /// After it.
        value: String,
    },
    /// A line this crate couldn't read, and why.
    Refused {
        /// When it came.
        at: MonoTime,
        /// The line.
        text: String,
        /// Why it was refused, naming the field.
        why: String,
    },
    /// The link is lost: nothing comes after it.
    Lost(Lost),
}

/// What [`Controller::greet`] learnt of the controller.
#[derive(Debug, Clone, PartialEq)]
pub struct Greeting {
    /// The lines heard since the start, before anything was asked, the last 64 at most.
    pub heard: Vec<String>,
    /// The last welcome heard since the start, if one was.
    pub welcome: Option<Welcome>,
    /// The first report: a full one if the controller answered 0x87.
    pub report: Report,
    /// Whether it answered 0x87 with a full report, as grblHAL does and grbl doesn't.
    pub extended: bool,
    /// `$I+`'s build, or `$I`'s where `$I+` is refused.
    pub build: BuildInfo,
    /// `$$`'s settings.
    pub settings: Settings,
}

/// What [`crate::stage`] reads of the controller in one look, under its lock: counts, so
/// that nothing that came between two looks goes unseen.
#[derive(Debug, Clone)]
pub(crate) struct Snapshot {
    /// How many reports have come, and the last, with when it came.
    pub(crate) reports: u64,
    pub(crate) latest: Option<(MonoTime, Report)>,
    /// The last work offset a report gave.
    pub(crate) wco: Option<Vec<f64>>,
    /// How many `ALARM:N` lines have come, and the last one's number.
    pub(crate) alarms: u64,
    pub(crate) alarmed: Option<u16>,
    /// How many welcomes have come.
    pub(crate) welcomes: u64,
    /// The link's loss, once it is lost.
    pub(crate) lost: Option<Lost>,
}

/// grbl's receive buffer, less one: the room for lines until `$I` gives the controller's.
const GRBL_BUFFER: usize = 127;
/// The most answers kept for callers that haven't taken them.
const KEPT: usize = 1024;
/// The most lines kept of those heard.
const HEARD: usize = 64;

/// A line sent and not yet answered.
#[derive(Debug)]
struct Pending {
    id: u64,
    text: String,
    /// Its bytes in the controller's buffer, its newline counted.
    bytes: usize,
    /// The lines that clear an error sent before it, with it: lines of one epoch after an
    /// error get that error again.
    epoch: u64,
    sent: MonoTime,
    lines: Vec<String>,
    /// The empty line sent to clear an error, which no caller waits for.
    internal: bool,
}

/// A line's answer, or why it won't come.
type Finished = std::result::Result<Answer, (ErrorKind, String)>;

/// What a [`Controller`] knows of grblHAL, under one lock.
#[derive(Debug)]
struct Book {
    pending: VecDeque<Pending>,
    /// The bytes of the lines pending.
    in_flight: usize,
    /// The most bytes in flight: the controller's receive buffer, less one.
    limit: usize,
    next_id: u64,
    epoch: u64,
    /// The epoch of the last line refused, and its error.
    error: Option<(u64, u16)>,
    /// Answers waiting to be taken, oldest first.
    answers: VecDeque<(u64, Finished)>,
    latest: Option<(MonoTime, Report)>,
    reports: u64,
    /// The last report that named the firmware, as only a full report does, and its count
    /// among the reports: a report asked for with `?` may come after it.
    full: Option<(u64, Report)>,
    /// The last work offset a report gave.
    wco: Option<Vec<f64>>,
    /// When the oldest `?` still unanswered was sent.
    asked: Option<MonoTime>,
    last_ask: Option<MonoTime>,
    answered_since_ask: bool,
    /// The `$H` pending, if one is.
    homing: Option<u64>,
    homing_ended: Option<MonoTime>,
    /// Whether the last report's `Home`, if it says so, is from a homing since ended.
    home_stale: bool,
    alarm: Option<u16>,
    /// How many `ALARM:N` lines have come, and the last one's number.
    alarms: u64,
    alarmed: Option<u16>,
    welcomes: u64,
    welcome: Option<Welcome>,
    /// When 0x18 was sent, until the welcome after it.
    resetting: Option<MonoTime>,
    lost: Option<Lost>,
    /// The axes, once `$I` gives them.
    axes: Option<usize>,
    heard: VecDeque<(MonoTime, String)>,
    received: u64,
    strays: u64,
}

impl Book {
    fn new() -> Self {
        Self {
            pending: VecDeque::new(),
            in_flight: 0,
            limit: GRBL_BUFFER,
            next_id: 0,
            epoch: 0,
            error: None,
            answers: VecDeque::new(),
            latest: None,
            reports: 0,
            full: None,
            wco: None,
            asked: None,
            last_ask: None,
            answered_since_ask: false,
            homing: None,
            homing_ended: None,
            home_stale: false,
            alarm: None,
            alarms: 0,
            alarmed: None,
            welcomes: 0,
            welcome: None,
            resetting: None,
            lost: None,
            axes: None,
            heard: VecDeque::new(),
            received: 0,
            strays: 0,
        }
    }

    /// Whether it homes: a `$H` waits for its answer, or the last report says `Home` and
    /// came since homing last ended.
    fn homing(&self) -> bool {
        let reported = |r: &Report| r.state == State::Home;
        let fresh = !self.home_stale && self.latest.as_ref().is_some_and(|(_, r)| reported(r));
        self.homing.is_some() || fresh
    }

    /// The last full report, if one came after the first `count` reports.
    fn full_since(&self, count: u64) -> Option<Report> {
        let (n, r) = self.full.as_ref()?;
        (*n > count).then(|| r.clone())
    }

    /// Homing has ended, at `at`: by its answer, an alarm, a reset or the link's loss. A
    /// report that said `Home` before it is stale.
    fn end_homing(&mut self, at: MonoTime) {
        if self.homing() {
            self.homing_ended = Some(at);
        }
        self.homing = None;
        self.home_stale = true;
    }

    /// Whether it may be moving: a line waits for its answer, one was answered since the
    /// last `?`, or the last report says so.
    fn moving(&self) -> bool {
        let reported = self.latest.as_ref().is_some_and(|(_, r)| r.moving());
        reported || !self.pending.is_empty() || self.answered_since_ask
    }

    /// Whether `text` needs an empty line before it to be tried: an error came in the epoch
    /// it would be sent in, and it clears none itself.
    fn needs_clearing(&self, text: &str) -> bool {
        !clears(text) && self.error.is_some_and(|(epoch, _)| epoch == self.epoch)
    }

    fn finish(&mut self, id: u64, done: Finished) {
        if self.answers.len() == KEPT {
            self.answers.pop_front();
        }
        self.answers.push_back((id, done));
    }

    /// Fails every line pending, as `kind`, saying why with `why` of its text.
    fn fail_pending(&mut self, at: MonoTime, kind: ErrorKind, why: impl Fn(&str) -> String) {
        for p in std::mem::take(&mut self.pending) {
            if !p.internal {
                self.finish(p.id, Err((kind, why(&p.text))));
            }
        }
        self.in_flight = 0;
        self.end_homing(at);
    }

    fn hear(&mut self, at: MonoTime, text: &str) {
        if self.heard.len() == HEARD {
            self.heard.pop_front();
        }
        self.heard.push_back((at, text.into()));
    }

    /// `text`, heard, and given to the line waiting for its answer.
    fn attach(&mut self, at: MonoTime, text: &str) {
        self.hear(at, text);
        if let Some(p) = self.pending.front_mut() {
            p.lines.push(text.into());
        }
    }

    /// A `?` sent at `at`.
    fn asked(&mut self, at: MonoTime) {
        self.asked = self.asked.or(Some(at));
        self.last_ask = Some(at);
        self.answered_since_ask = false;
    }
}

/// Whether a line clears an error before it: an empty line, or a `$` command.
fn clears(text: &str) -> bool {
    text.is_empty() || text.starts_with('$')
}

/// Whether a line homes: `$H`, or grblHAL's `$H` and axes, such as `$HZ`; not `$HELP`.
pub(crate) fn is_homing(text: &str) -> bool {
    let axes = |rest: &str| rest.chars().all(|c| "XYZABCUVW".contains(c));
    text.strip_prefix("$H").is_some_and(axes)
}

/// How many axes a report gives, by its position, before `$I` has said: 3 if it gives none.
fn axes_in(text: &str) -> usize {
    let found = text
        .split('|')
        .find_map(|f| f.strip_prefix("MPos:").or_else(|| f.strip_prefix("WPos:")));
    found.map_or(3, |v| v.split(',').count())
}

/// A duration as a person reads it: `500 ms`, `5 s`.
fn shown(d: Duration) -> String {
    if d >= Duration::from_secs(1) && d.subsec_millis() == 0 {
        format!("{} s", d.as_secs())
    } else {
        format!("{} ms", d.as_millis())
    }
}

/// What the link's reader and the callers share.
struct Core {
    clock: Arc<dyn Clock>,
    recorder: Arc<Recorder>,
    letter: char,
    name: String,
    options: Options,
    /// When it started, on its clock.
    started: MonoTime,
    book: Mutex<Book>,
    wakes: Wakes,
    events: Events<Event>,
}

impl Core {
    fn note(&self, text: &str) {
        self.recorder.note(self.letter, text);
    }

    fn lost(&self, lost: &Lost) -> Error {
        link::lost_error(&self.name, lost)
    }

    /// What the reader hands on: each line, then the loss. Its events go out, and the waits
    /// are woken, under the book's lock, so a caller that sees what a line changed finds its
    /// event sent and the waits it woke counted.
    fn got(&self, got: Got) {
        let mut events = Vec::new();
        {
            let mut b = lock(&self.book);
            match got {
                Got::Line { at, text } => self.line(&mut b, at, &text, &mut events),
                Got::Lost(lost) => {
                    let name = &self.name;
                    let why = &lost.why;
                    b.fail_pending(lost.at, ErrorKind::Hardware, |text| {
                        format!("the link to {name} was lost before '{text}' was answered: {why}")
                    });
                    b.resetting = None;
                    b.lost = Some(lost.clone());
                    events.push(Event::Lost(lost));
                }
            }
            for event in events {
                self.events.emit(event);
            }
            self.wakes.wake();
        }
    }

    fn line(&self, b: &mut Book, at: MonoTime, text: &str, events: &mut Vec<Event>) {
        b.received += 1;
        let axes = b.axes.unwrap_or_else(|| axes_in(text));
        let line = match parse::line(text, axes) {
            Ok(line) => line,
            Err(refused) => {
                let why = refused.to_string();
                self.note(&format!("couldn't read '{text}': {why}"));
                if text.starts_with('<') {
                    // The controller answered, if not so it can be read.
                    b.asked = None;
                } else {
                    b.attach(at, text);
                }
                let text = text.into();
                events.push(Event::Refused { at, text, why });
                return;
            }
        };
        match line {
            Line::Ok => self.answered(b, at, text, None),
            Line::Error(n) => self.answered(b, at, text, Some(n)),
            Line::Report(report) => {
                if let Some(wco) = &report.wco {
                    b.wco = Some(wco.clone());
                }
                match (report.state, report.sub) {
                    (State::Alarm, Some(code)) => b.alarm = Some(code),
                    (State::Alarm, None) => {}
                    _ => b.alarm = None,
                }
                b.reports += 1;
                b.asked = None;
                b.home_stale = false;
                if report.get("FW").is_some() {
                    b.full = Some((b.reports, report.clone()));
                }
                b.latest = Some((at, report.clone()));
                events.push(Event::Report { at, report });
            }
            Line::Alarm(code) => {
                b.attach(at, text);
                b.alarm = Some(code);
                b.alarms += 1;
                b.alarmed = Some(code);
                if b.homing() {
                    b.end_homing(at);
                    b.asked = None;
                }
                events.push(Event::Alarm { at, code });
            }
            Line::Welcome(welcome) => {
                b.hear(at, text);
                let (kind, why) = if b.resetting.is_some() {
                    (ErrorKind::Cancelled, "the controller was reset")
                } else {
                    (ErrorKind::Hardware, "the controller restarted")
                };
                b.fail_pending(at, kind, |text| {
                    format!("{why} before it answered '{text}'")
                });
                b.epoch += 1;
                b.error = None;
                b.asked = None;
                b.resetting = None;
                b.welcomes += 1;
                b.welcome = Some(welcome.clone());
                events.push(Event::Reset { at, welcome });
            }
            Line::Message { key, value } => {
                b.attach(at, text);
                events.push(Event::Message { at, key, value });
            }
            Line::Setting { .. } | Line::Other(_) => b.attach(at, text),
        }
    }

    /// An answer, `ok` or `error:code`, to the oldest line pending.
    fn answered(&self, b: &mut Book, at: MonoTime, text: &str, code: Option<u16>) {
        let Some(p) = b.pending.pop_front() else {
            b.strays += 1;
            self.note(&format!("'{text}' answers no line"));
            return;
        };
        b.in_flight = b.in_flight.saturating_sub(p.bytes);
        b.answered_since_ask = true;
        if b.homing == Some(p.id) {
            // The `?` asked while it homed may go unanswered: ask afresh.
            b.end_homing(at);
            b.asked = None;
        }
        let reply = match code {
            None => Reply::Ok,
            Some(n) if b.error == Some((p.epoch, n)) => Reply::Repeated(n),
            Some(n) => {
                b.error = Some((p.epoch, n));
                Reply::Error(n)
            }
        };
        if !p.internal {
            let answer = Answer {
                command: p.text,
                reply,
                lines: p.lines,
                sent: p.sent,
                at,
            };
            b.finish(p.id, Ok(answer));
        }
    }
}

/// A grblHAL controller over a [`Port`]: its lines and their answers, its real-time bytes, and
/// its reports, asked for at a pace by a thread of its own, which loses the link if the
/// controller falls silent. Any thread may use it.
pub struct Controller {
    core: Arc<Core>,
    link: Arc<Link>,
    stop: Cancel,
    poller: Mutex<Option<JoinHandle<()>>>,
}

impl fmt::Debug for Controller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Controller")
            .field("name", &self.core.name)
            .field("letter", &self.core.letter)
            .finish_non_exhaustive()
    }
}

impl Controller {
    /// Starts on `port`, recorded on `recorder` as link `letter`, on the recorder's clock. It
    /// asks nothing before `options.hello` has passed: [`Controller::greet`] listens first.
    pub fn start(
        port: Arc<dyn Port>,
        recorder: Arc<Recorder>,
        letter: char,
        options: Options,
    ) -> Result<Controller> {
        let clock = recorder.clock().clone();
        let started = clock.now();
        let core = Arc::new(Core {
            clock,
            recorder: recorder.clone(),
            letter,
            name: port.name(),
            options,
            started,
            book: Mutex::new(Book::new()),
            wakes: Wakes::default(),
            events: Events::default(),
        });
        let on = core.clone();
        let link = Arc::new(Link::start(port, recorder, letter, move |got| on.got(got))?);
        let stop = Cancel::new();
        let poller = match options.pace {
            None => None,
            Some(pace) => {
                let (core, link, stop) = (core.clone(), link.clone(), stop.clone());
                let name = format!("grbl poller {}", core.name);
                let thread = std::thread::Builder::new()
                    .name(name)
                    .spawn(move || poll(&core, &link, pace, &stop))
                    .map_err(|e| {
                        Error::internal(format!("couldn't start the controller's poller: {e}"))
                    })?;
                Some(thread)
            }
        };
        Ok(Controller {
            core,
            link,
            stop,
            poller: Mutex::new(poller),
        })
    }

    /// Opens `address`, starts on it, and greets the controller.
    pub fn connect(
        address: &Address,
        recorder: Arc<Recorder>,
        letter: char,
        options: Options,
        cancel: &Cancel,
    ) -> Result<(Controller, Greeting)> {
        let port = address.open(options.answer)?;
        let controller = Controller::start(port, recorder, letter, options)?;
        let greeting = controller.greet(cancel)?;
        Ok((controller, greeting))
    }

    /// Its port's name: `COM3`, `127.0.0.1:5006`.
    pub fn name(&self) -> &str {
        &self.core.name
    }

    /// Its link.
    pub fn link(&self) -> &Link {
        &self.link
    }

    /// Its options.
    pub fn options(&self) -> Options {
        self.core.options
    }

    /// A new subscriber's channel of its events.
    pub fn subscribe(&self) -> Receiver<Event> {
        self.core.events.subscribe()
    }

    /// Greets the controller, as grblHAL advises a sender to: listens until `hello` has
    /// passed since the start, as a board may or may not reset as its port opens; asks for a
    /// full report with 0x87, which grblHAL answers within `hello` and grbl doesn't, and else
    /// with `?`; reads the build with `$I+`, or `$I` where that is refused, taking the axes
    /// and the receive buffer from it; and reads the settings, `$$`. In alarm 1, 2 or 10
    /// grblHAL answers only reports until it is reset, and the error says so.
    pub fn greet(&self, cancel: &Cancel) -> Result<Greeting> {
        let core = &self.core;
        let o = core.options;
        core.clock
            .wait_until(core.started.saturating_add(o.hello), cancel)
            .map_err(|_| Error::cancelled("greeting the controller was cancelled"))?;
        let (heard, welcome) = {
            let b = lock(&core.book);
            let heard: Vec<String> = b.heard.iter().map(|(_, text)| text.clone()).collect();
            (heard, b.welcome.clone())
        };
        let (report, extended) = match self.ask_full(o.hello, cancel) {
            Ok(r) => (r, true),
            Err(e) if e.kind() == ErrorKind::Timeout => {
                let r = self.ask(o.answer, cancel).map_err(|e| {
                    if e.kind() == ErrorKind::Timeout {
                        Error::timeout(format!(
                            "{} answered neither 0x87 within {} nor ? within {}",
                            core.name,
                            shown(o.hello),
                            shown(o.answer)
                        ))
                    } else {
                        e
                    }
                })?;
                (r, false)
            }
            Err(e) => return Err(e),
        };
        let build = self.build(&report, cancel)?;
        {
            let mut b = lock(&core.book);
            b.axes = Some(build.axes());
            let buffer = usize::try_from(build.buffer()).unwrap_or(usize::MAX);
            if buffer > 1 {
                b.limit = buffer - 1;
            }
        }
        let answer = self.command("$$", o.answer, cancel)?.check()?;
        let settings = Settings::parse(answer.lines.iter().map(String::as_str))?;
        Ok(Greeting {
            heard,
            welcome,
            report,
            extended,
            build,
            settings,
        })
    }

    /// The build, by `$I+`, or `$I` where that is refused.
    fn build(&self, report: &Report, cancel: &Cancel) -> Result<BuildInfo> {
        let within = self.core.options.answer;
        let answer = match self.command("$I+", within, cancel) {
            Ok(a) if a.reply == Reply::Ok => a,
            Ok(_) => self.command("$I", within, cancel)?.check()?,
            Err(e) if e.kind() == ErrorKind::Timeout => {
                let alarm = lock(&self.core.book).alarm;
                if report.state != State::Alarm && alarm.is_none() {
                    return Err(e);
                }
                let which = alarm.map_or_else(|| "an alarm".to_string(), codes::describe_alarm);
                return Err(Error::hardware(format!(
                    "{} is in {which}, and answers only reports until it is reset",
                    self.core.name
                )));
            }
            Err(e) => return Err(e),
        };
        Ok(BuildInfo::parse(answer.lines.iter().map(String::as_str))?)
    }

    /// Sends `text` as a line once it fits in the controller's buffer, waiting `within` at
    /// most for room, and gives its ticket. After an error, it sends an empty line first, so
    /// the line is tried. A line may hold printable ASCII alone, and none of `?`, `!` and `~`.
    pub fn send(&self, text: &str, within: Duration, cancel: &Cancel) -> Result<Ticket> {
        link::check_line(text)?;
        let core = &self.core;
        let deadline = core.clock.now().saturating_add(within);
        let need = text.len() + 1;
        let got = watch::wait(core.clock.as_ref(), &core.wakes, cancel, |now| {
            let mut b = lock(&core.book);
            if let Some(lost) = &b.lost {
                return Look::Done(Err(core.lost(lost)));
            }
            if need > b.limit {
                return Look::Done(Err(Error::invalid_argument(format!(
                    "'{text}' is longer than the controller's buffer, {} bytes",
                    b.limit
                ))));
            }
            if b.resetting.is_none() {
                // The empty line that clears an error goes first, as soon as it fits; the
                // line after it once it fits too.
                if b.needs_clearing(text)
                    && b.in_flight < b.limit
                    && let Err(e) = self.write_line(&mut b, "", true)
                {
                    return Look::Done(Err(e));
                }
                if !b.needs_clearing(text) && b.in_flight + need <= b.limit {
                    return Look::Done(self.write_line(&mut b, text, false).map(Ticket));
                }
            }
            if now >= deadline {
                let why = if b.resetting.is_some() {
                    "the controller is resetting"
                } else {
                    "its buffer is full"
                };
                return Look::Done(Err(Error::timeout(format!(
                    "'{text}' couldn't be sent within {}: {why}",
                    shown(within)
                ))));
            }
            Look::Until(deadline)
        });
        got.unwrap_or_else(|_| Err(Error::cancelled(format!("sending '{text}' was cancelled"))))
    }

    /// Writes a line and books it pending, under the book's lock, so its answer, which the
    /// reader books under the same lock, finds it.
    fn write_line(&self, b: &mut Book, text: &str, internal: bool) -> Result<u64> {
        let sent = self.link.send_line(text)?;
        let id = b.next_id;
        b.next_id += 1;
        if clears(text) {
            b.epoch += 1;
        }
        let bytes = text.len() + 1;
        b.in_flight += bytes;
        if is_homing(text) {
            b.homing = Some(id);
        }
        b.pending.push_back(Pending {
            id,
            text: text.into(),
            bytes,
            epoch: b.epoch,
            sent,
            lines: Vec::new(),
            internal,
        });
        // The poller may be waiting for the controller to move.
        self.core.wakes.wake();
        Ok(id)
    }

    /// Waits `within` at most for `ticket`'s answer, and takes it. A line the controller
    /// won't answer, as it was reset or the link was lost, fails, saying why; an answer is
    /// taken once.
    pub fn answer(&self, ticket: Ticket, within: Duration, cancel: &Cancel) -> Result<Answer> {
        let core = &self.core;
        let deadline = core.clock.now().saturating_add(within);
        let got = watch::wait(core.clock.as_ref(), &core.wakes, cancel, |now| {
            let mut b = lock(&core.book);
            if let Some(i) = b.answers.iter().position(|(id, _)| *id == ticket.0)
                && let Some((_, done)) = b.answers.remove(i)
            {
                return Look::Done(done.map_err(|(kind, why)| Error::new(kind, why)));
            }
            let Some(p) = b.pending.iter().find(|p| p.id == ticket.0) else {
                return Look::Done(Err(Error::not_found(format!(
                    "no answer is kept for line {}",
                    ticket.0
                ))));
            };
            if now >= deadline {
                return Look::Done(Err(Error::timeout(format!(
                    "no answer to '{}' within {}",
                    p.text,
                    shown(within)
                ))));
            }
            Look::Until(deadline)
        });
        got.unwrap_or_else(|_| Err(Error::cancelled("waiting for an answer was cancelled")))
    }

    /// Sends `text` and waits for its answer, `within` at most for both.
    pub fn command(&self, text: &str, within: Duration, cancel: &Cancel) -> Result<Answer> {
        let clock = &self.core.clock;
        let deadline = clock.now().saturating_add(within);
        let ticket = self.send(text, within, cancel)?;
        self.answer(ticket, deadline.saturating_since(clock.now()), cancel)
    }

    /// Sends a real-time byte, and gives when. [`RealTime::Reset`] fails the lines pending
    /// once the welcome after it comes, as [`Controller::reset`] does without waiting for it.
    pub fn real_time(&self, rt: RealTime) -> Result<MonoTime> {
        self.real_time_counted(rt).map(|(at, _)| at)
    }

    /// Sends a real-time byte as [`Controller::real_time`] does, and gives when, and how many
    /// reports will have come before the first that answers a `?` sent after it: those come
    /// so far, and one more while a `?` sent before it is unanswered, as grblHAL may have
    /// made that answer before the byte came. A hold counts from there, so that a report
    /// made before it isn't taken for one that says it didn't hold.
    pub fn real_time_counted(&self, rt: RealTime) -> Result<(MonoTime, u64)> {
        let mut b = lock(&self.core.book);
        if let Some(lost) = &b.lost {
            return Err(self.core.lost(lost));
        }
        let owed = u64::from(b.asked.is_some());
        let at = self.link.send_byte(rt.byte())?;
        match rt {
            RealTime::Report => b.asked(at),
            RealTime::Reset => b.resetting = Some(at),
            _ => {}
        }
        Ok((at, b.reports + owed))
    }

    /// Resets the controller, 0x18, and waits `within` at most for its welcome, which fails
    /// the lines pending as [`Cancelled`](ErrorKind::Cancelled). A controller that sends no
    /// welcome can't be trusted to have reset: the link is closed.
    pub fn reset(&self, within: Duration, cancel: &Cancel) -> Result<Welcome> {
        let core = &self.core;
        let (welcomes, sent) = {
            let mut b = lock(&core.book);
            if let Some(lost) = &b.lost {
                return Err(core.lost(lost));
            }
            let at = self.link.send_byte(RealTime::Reset.byte())?;
            b.resetting = Some(at);
            (b.welcomes, at)
        };
        let deadline = sent.saturating_add(within);
        let got = watch::wait(core.clock.as_ref(), &core.wakes, cancel, |now| {
            let b = lock(&core.book);
            if b.welcomes > welcomes
                && let Some(welcome) = &b.welcome
            {
                return Look::Done(Ok(welcome.clone()));
            }
            if let Some(lost) = &b.lost {
                return Look::Done(Err(core.lost(lost)));
            }
            if now >= deadline {
                let why = format!("it sent no welcome within {} of a reset", shown(within));
                core.note(&format!("closing the link: {why}"));
                self.link.close(&why);
                let what = format!("{}: {why}", core.name);
                return Look::Done(Err(Error::hardware(what)));
            }
            Look::Until(deadline)
        });
        got.unwrap_or_else(|_| Err(Error::cancelled("waiting for the reset was cancelled")))
    }

    /// Asks for a report with `?`, unless one is asked for already, and waits for the next
    /// that comes, `within` at most, or while it homes, as long as it homes: grblHAL answers
    /// no `?` until then.
    pub fn ask(&self, within: Duration, cancel: &Cancel) -> Result<Report> {
        let core = &self.core;
        let count = {
            let mut b = lock(&core.book);
            if let Some(lost) = &b.lost {
                return Err(core.lost(lost));
            }
            if b.asked.is_none() {
                let at = self.link.send_byte(b'?')?;
                b.asked(at);
            }
            b.reports
        };
        let start = core.clock.now();
        let got = watch::wait(core.clock.as_ref(), &core.wakes, cancel, |now| {
            let mut b = lock(&core.book);
            if b.reports > count
                && let Some((_, r)) = &b.latest
            {
                return Look::Done(Ok(r.clone()));
            }
            if let Some(lost) = &b.lost {
                return Look::Done(Err(core.lost(lost)));
            }
            if b.homing() {
                return Look::Until(MonoTime::MAX);
            }
            if b.asked.is_none() {
                // Homing or a reset ended, and the `?` before it may go unanswered.
                match self.link.send_byte(b'?') {
                    Ok(at) => b.asked(at),
                    Err(e) => return Look::Done(Err(e)),
                }
            }
            let from = b.homing_ended.map_or(start, |ended| ended.max(start));
            let deadline = from.saturating_add(within);
            if now >= deadline {
                return Look::Done(Err(Error::timeout(format!(
                    "{} gave no report within {}",
                    core.name,
                    shown(within)
                ))));
            }
            Look::Until(deadline)
        });
        got.unwrap_or_else(|_| Err(Error::cancelled("waiting for a report was cancelled")))
    }

    /// Asks for a full report with 0x87, grblHAL's, and waits `within` at most for one that
    /// names the firmware, as only a full report does.
    pub fn ask_full(&self, within: Duration, cancel: &Cancel) -> Result<Report> {
        let core = &self.core;
        let (count, sent) = {
            let b = lock(&core.book);
            if let Some(lost) = &b.lost {
                return Err(core.lost(lost));
            }
            let at = self.link.send_byte(RealTime::FullReport.byte())?;
            (b.reports, at)
        };
        let deadline = sent.saturating_add(within);
        let got = watch::wait(core.clock.as_ref(), &core.wakes, cancel, |now| {
            let b = lock(&core.book);
            if let Some(r) = b.full_since(count) {
                return Look::Done(Ok(r));
            }
            if let Some(lost) = &b.lost {
                return Look::Done(Err(core.lost(lost)));
            }
            if b.homing() {
                return Look::Until(MonoTime::MAX);
            }
            if now >= deadline {
                return Look::Done(Err(Error::timeout(format!(
                    "{} gave no full report within {}",
                    core.name,
                    shown(within)
                ))));
            }
            Look::Until(deadline)
        });
        got.unwrap_or_else(|_| Err(Error::cancelled("waiting for a report was cancelled")))
    }

    /// Asks for a report every `pace` until one satisfies `done`, and gives it, as P0.06's
    /// probe waits: `within` at most, homing aside.
    pub fn until(
        &self,
        within: Duration,
        pace: Duration,
        cancel: &Cancel,
        mut done: impl FnMut(&Report) -> bool,
    ) -> Result<Report> {
        let clock = &self.core.clock;
        let deadline = clock.now().saturating_add(within);
        let mut last: Option<Report> = None;
        let none = |last: &Option<Report>| {
            let said = last.as_ref().map_or(String::new(), |r| {
                format!("; the last said {}", r.state_text())
            });
            let name = &self.core.name;
            Error::timeout(format!(
                "no report from {name} said so within {}{said}",
                shown(within)
            ))
        };
        loop {
            let now = clock.now();
            if last.is_some() && now >= deadline {
                return Err(none(&last));
            }
            let r = match self.ask(deadline.saturating_since(now), cancel) {
                Ok(r) => r,
                Err(e) if e.kind() == ErrorKind::Timeout => return Err(none(&last)),
                Err(e) => return Err(e),
            };
            if done(&r) {
                return Ok(r);
            }
            let next = clock.now().saturating_add(pace).min(deadline);
            clock
                .wait_until(next, cancel)
                .map_err(|_| Error::cancelled("waiting for a report was cancelled"))?;
            last = Some(r);
        }
    }

    /// The last report, and when it came.
    pub fn report(&self) -> Option<(MonoTime, Report)> {
        lock(&self.core.book).latest.clone()
    }

    /// How many reports have come.
    pub fn reports(&self) -> u64 {
        lock(&self.core.book).reports
    }

    /// The machine's position by the last report, with the last work offset seen.
    pub fn machine_pos(&self) -> Option<Vec<f64>> {
        let b = lock(&self.core.book);
        let (_, r) = b.latest.as_ref()?;
        r.machine_pos(b.wco.as_deref())
    }

    /// The alarm it is in, by its last `ALARM:N` or a report, until a report says otherwise.
    pub fn alarm(&self) -> Option<u16> {
        lock(&self.core.book).alarm
    }

    /// Whether it homes: a `$H` waits for its answer, or the last report says `Home`.
    pub fn homing(&self) -> bool {
        lock(&self.core.book).homing()
    }

    /// The last welcome, and how many have come.
    pub fn welcome(&self) -> (Option<Welcome>, u64) {
        let b = lock(&self.core.book);
        (b.welcome.clone(), b.welcomes)
    }

    /// When the link was lost, and why, once it has been.
    pub fn lost(&self) -> Option<Lost> {
        lock(&self.core.book).lost.clone()
    }

    /// Its axes: from `$I` once greeted, else 3.
    pub fn axes(&self) -> usize {
        lock(&self.core.book).axes.unwrap_or(3)
    }

    /// The most bytes of lines it keeps in the controller's buffer: the buffer, less one.
    pub fn buffer(&self) -> usize {
        lock(&self.core.book).limit
    }

    /// The bytes of the lines waiting for their answers.
    pub fn in_flight(&self) -> usize {
        lock(&self.core.book).in_flight
    }

    /// How many lines it has received, of every kind.
    pub fn received(&self) -> u64 {
        lock(&self.core.book).received
    }

    /// How many answers came for no line.
    pub fn strays(&self) -> u64 {
        lock(&self.core.book).strays
    }

    /// How many of its waits a line or a write woke that haven't looked again: with
    /// [`Controller::received`], how a test on a manual clock knows the controller has seen
    /// what came before it moves the clock on.
    pub fn woken(&self) -> usize {
        self.core.wakes.woken()
    }

    /// What it knows, in one look.
    pub(crate) fn snapshot(&self) -> Snapshot {
        let b = lock(&self.core.book);
        Snapshot {
            reports: b.reports,
            latest: b.latest.clone(),
            wco: b.wco.clone(),
            alarms: b.alarms,
            alarmed: b.alarmed,
            welcomes: b.welcomes,
            lost: b.lost.clone(),
        }
    }

    /// What its waits wake for: each line received, each written, and the link's loss.
    pub(crate) fn wakes(&self) -> &Wakes {
        &self.core.wakes
    }

    /// `ticket`'s answer, taken, if it has come or won't: None while it is awaited.
    pub(crate) fn try_answer(&self, ticket: Ticket) -> Option<Result<Answer>> {
        let mut b = lock(&self.core.book);
        if let Some(i) = b.answers.iter().position(|(id, _)| *id == ticket.0)
            && let Some((_, done)) = b.answers.remove(i)
        {
            return Some(done.map_err(|(kind, why)| Error::new(kind, why)));
        }
        if b.pending.iter().any(|p| p.id == ticket.0) {
            return None;
        }
        let why = format!("no answer is kept for line {}", ticket.0);
        Some(Err(Error::not_found(why)))
    }

    /// Asks for a report with `?`, unless one is asked for already, without waiting for it.
    pub(crate) fn poke(&self) -> Result<()> {
        let mut b = lock(&self.core.book);
        if let Some(lost) = &b.lost {
            return Err(self.core.lost(lost));
        }
        if b.asked.is_none() {
            let at = self.link.send_byte(b'?')?;
            b.asked(at);
        }
        Ok(())
    }

    /// Closes its link, saying `why`: every wait ends, and what is pending fails.
    pub fn close(&self, why: &str) {
        self.link.close(why);
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(poller) = lock(&self.poller).take() {
            let _ = poller.join();
        }
        self.link.close("closed");
    }
}

/// The poller: asks for a report at `pace` once the hello has passed, and closes the link if
/// a `?` goes unanswered for `pace.silence`, but while it homes or resets.
fn poll(core: &Core, link: &Link, pace: Pace, stop: &Cancel) {
    let first = core.started.saturating_add(core.options.hello);
    let _ = watch::wait(core.clock.as_ref(), &core.wakes, stop, |now| {
        let mut b = lock(&core.book);
        if b.lost.is_some() {
            return Look::Done(());
        }
        if now < first {
            return Look::Until(first);
        }
        let homing = b.homing();
        if let Some(asked) = b.asked
            && !homing
            && b.resetting.is_none()
        {
            let silent = asked.saturating_add(pace.silence);
            if now < silent {
                return Look::Until(silent);
            }
            let why = format!("it answered no ? for {}", shown(pace.silence));
            core.note(&format!("closing the link: {why}"));
            link.close(&why);
            return Look::Done(());
        }
        let every = if homing {
            pace.still.unwrap_or(pace.moving)
        } else if b.moving() {
            pace.moving
        } else if let Some(still) = pace.still {
            still
        } else {
            return Look::Until(MonoTime::MAX);
        };
        let next = b.last_ask.map_or(now, |t| t.saturating_add(every));
        if now < next {
            return Look::Until(next);
        }
        match link.send_byte(b'?') {
            Ok(at) => {
                b.asked(at);
                Look::Until(at.saturating_add(every.min(pace.silence)))
            }
            Err(_) => Look::Done(()),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A controller's core, with no link, on a manual clock.
    fn core() -> Core {
        let clock: Arc<dyn Clock> = Arc::new(tetera_core::ManualClock::default());
        Core {
            clock: clock.clone(),
            recorder: Recorder::new(clock),
            letter: 'a',
            name: "a test's controller".into(),
            options: Options::default(),
            started: MonoTime::ZERO,
            book: Mutex::new(Book::new()),
            wakes: Wakes::default(),
            events: Events::default(),
        }
    }

    fn got(core: &Core, text: &str) {
        let at = core.clock.now();
        core.got(Got::Line {
            at,
            text: text.into(),
        });
    }

    #[test]
    fn a_full_report_is_kept_though_a_report_asked_for_with_a_question_mark_comes_after_it() {
        let core = core();
        got(&core, "<Idle|MPos:0,0,0>");
        got(&core, "<Idle|MPos:0,0,0|WCS:G54|FW:grblHAL>");
        got(&core, "<Idle|MPos:0,0,0>");
        let b = lock(&core.book);
        let full = b.full_since(1).expect("the full report");
        assert_eq!(full.get("FW"), Some("grblHAL"));
        assert_eq!(b.full_since(2), None, "none came after the second");
        assert_eq!(b.latest.as_ref().map(|(_, r)| r.get("FW")), Some(None));
    }

    #[test]
    fn a_report_that_said_home_is_stale_once_homing_ends() {
        let core = core();
        got(&core, "<Home|MPos:0,0,0>");
        assert!(lock(&core.book).homing(), "a report that says Home");
        got(&core, "ALARM:9");
        assert!(!lock(&core.book).homing(), "the alarm ended it");
        got(&core, "<Home|MPos:0,0,0>");
        assert!(lock(&core.book).homing(), "a report since");
        got(&core, "GrblHAL 1.1f ['$' or '$HELP' for help]");
        assert!(!lock(&core.book).homing(), "the welcome ended it");
    }

    #[test]
    fn which_lines_clear_an_error_and_which_home() {
        for clearing in ["", "$X", "$$", "$J=G91 X1 F600", "$H"] {
            assert!(clears(clearing), "{clearing}");
        }
        for not in ["G0 X1", " $X", "(note)"] {
            assert!(!clears(not), "{not}");
        }
        for homing in ["$H", "$HZ", "$HXY"] {
            assert!(is_homing(homing), "{homing}");
        }
        for not in ["$HELP", "$h", "$X", "$H ", "G28"] {
            assert!(!is_homing(not), "{not}");
        }
    }

    #[test]
    fn a_reports_axes_are_counted_before_the_build_says() {
        assert_eq!(axes_in("<Idle|MPos:0.000,0.000,0.000|FS:0,0>"), 3);
        assert_eq!(axes_in("<Idle|WPos:1,2,3,4>"), 4);
        assert_eq!(axes_in("<Idle|FS:0,0>"), 3);
    }

    #[test]
    fn durations_read_as_a_person_says_them() {
        assert_eq!(shown(Duration::from_millis(500)), "500 ms");
        assert_eq!(shown(Duration::from_secs(5)), "5 s");
        assert_eq!(shown(Duration::from_millis(1500)), "1500 ms");
    }

    #[test]
    fn a_refusal_says_whether_the_line_was_tried() {
        let answer = |reply| Answer {
            command: "G1 X5".into(),
            reply,
            lines: Vec::new(),
            sent: MonoTime::ZERO,
            at: MonoTime::ZERO,
        };
        assert!(answer(Reply::Ok).check().is_ok());
        let err = answer(Reply::Error(22)).check().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Hardware);
        assert!(
            err.to_string().starts_with("'G1 X5' was refused: error 22"),
            "{err}"
        );
        let err = answer(Reply::Repeated(22)).check().unwrap_err();
        assert!(
            err.to_string()
                .starts_with("'G1 X5' was refused, as a line before it was"),
            "{err}"
        );
    }
}
