//! The HAL's [`Stage`] on a grblHAL controller (ADR-0026): moves and jogs in µm, in the
//! machine's coordinates; homing; halts; alarms, held until it is homed, or unlocked where it
//! stands if it doesn't home; and reconnecting once its link is lost, the position read
//! again.
//!
//! What it counts on, from P0.06's session on grblHAL's simulator
//! (`docs/hardware/grblhal.md`):
//!
//! - **A motion's `ok` means it is queued,** not done. A move or a jog is over at the first
//!   report after its `ok`s that says `Idle` with the planner empty, by `Bf`; without `Bf`,
//!   once a report has shown it moving, or at the fifth `Idle`, as P0.06's probe waited.
//! - **A halt is a feed hold, then a reset** once a report says `Hold:0`: the reset empties
//!   what was queued, and at `Hold:0` it keeps the position, with no alarm. A jog stops with
//!   0x85, and a homing with a reset alone, which alarms, `ALARM:6`.
//! - **No `?` is answered while it homes:** homing ends with `$H`'s answer, or an alarm, or
//!   at a deadline its settings give, past which the link is closed.
//! - **`MPos` is still once a report says `Idle`.**
//! - **An alarm is held until it is homed,** as are a restart no reset asked for and a
//!   reconnection: the stage can't vouch for where it is. On a stage that doesn't home,
//!   `$22`'s bit 0 off, `home` unlocks it where it stands instead (P2.28): a reset first
//!   where the controller's alarm needs one, as homing does; `$X` where the controller is in
//!   alarm, which a restart or a reconnection alone doesn't leave it in; and then the
//!   position read again.
//!
//! A thread of its own watches the controller: it reads each report, ends each motion, holds
//! each alarm, and, once the link is lost, says so and connects again, waiting longer after
//! each try. Every wait is on the clock, so a test on a `ManualClock` drives it.

use crate::codes;
use crate::controller::{Controller, Greeting, Options, RealTime, Reply, Snapshot, Ticket};
use crate::link::{Address, Lost, Port};
use crate::parse::{Report, State};
use crate::record::Recorder;
use crate::watch::{self, Look, Wakes, lock};
use std::any::Any;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, ErrorKind, MonoTime, Result, StagePos, Timestamp, Um};
use tetera_hal::Events;
use tetera_hal::span::Span;
use tetera_hal::stage::{
    Axis, AxisCapabilities, Backlash, Stage, StageCapabilities, StageEvent, StageReading,
    StageState, Velocity,
};

/// How a [`GrblStage`] keeps to its controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageOptions {
    /// The controller's: its greeting, how long an answer may take, and its pace.
    pub controller: Options,
    /// Once the link is lost, it tries to connect again at once, then after this pause,
    /// which doubles each try up to `backoff_most`.
    pub backoff: Duration,
    /// The longest pause between tries.
    pub backoff_most: Duration,
}

impl Default for StageOptions {
    /// The controller's defaults, and tries half a second apart at first, 10 s at most.
    fn default() -> Self {
        Self {
            controller: Options::default(),
            backoff: Duration::from_millis(500),
            backoff_most: Duration::from_secs(10),
        }
    }
}

/// The entries the recorder of a stage opened by [`GrblStage::connect`] keeps: about an hour
/// of reports at the pace a move asks for them.
pub const KEPT: usize = 20_000;

/// Why a homing halted leaves the stage in alarm.
const HALTED_HOMING: &str =
    "homing was halted before it ended, so where it is can't be vouched for";
/// Why a restart leaves it in alarm.
const RESTARTED: &str =
    "the controller restarted, with no reset asked for, so where it is can't be vouched for";
/// Why a reconnection leaves it in alarm.
const RECONNECTED: &str = "it reconnected, and can't vouch for where it is";

/// How long a homing may take beyond its search, and a halt beyond its slowing down.
const MARGIN: Duration = Duration::from_secs(10);

/// The HAL's stage on a grblHAL controller, over a serial port, TCP or any [`Port`].
pub struct GrblStage {
    inner: Arc<Inner>,
    supervisor: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for GrblStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrblStage")
            .field("model", &self.inner.caps.model)
            .finish_non_exhaustive()
    }
}

/// What the callers and the supervisor share.
struct Inner {
    clock: Arc<dyn Clock>,
    caps: StageCapabilities,
    /// grblHAL's own backlash compensation, `$160` and on, in mm, where it has it.
    own: [f64; 3],
    /// The planner's blocks, by `$I`: as many free, it is empty.
    blocks: u32,
    /// How long a homing may take: twice its search along every axis, and a margin.
    homing: Duration,
    /// How long a halt may take: twice the longest an axis takes to slow from its fastest,
    /// and a margin.
    halting: Duration,
    connect: Box<dyn Fn() -> Result<Arc<dyn Port>> + Send + Sync>,
    recorder: Arc<Recorder>,
    options: StageOptions,
    book: Mutex<Book>,
    /// The callers' waits: each change of what it is doing.
    wakes: Wakes,
    events: Events<StageEvent>,
    stop: Cancel,
    /// Held by a call while it starts a motion, so that two can't.
    calls: Mutex<()>,
}

/// What a [`GrblStage`] knows, under one lock.
struct Book {
    /// The controller, while it is connected.
    controller: Option<Arc<Controller>>,
    /// The links it has started: the next one's letter.
    links: u64,
    /// Why it is gone, while it is.
    gone: Option<String>,
    state: StageState,
    doing: Doing,
    position: StagePos,
    /// When the report that gave the position came.
    at: MonoTime,
    backlash: Backlash,
    /// Why it is in alarm, while it is.
    alarm: Option<String>,
    /// What the supervisor has seen of the controller.
    seen: Seen,
    /// The most free blocks a report has given: with `$I`'s, the planner empty.
    most_blocks: u32,
    /// The motions started, so a call knows the one it sent is still its own.
    motions: u64,
}

/// What the supervisor has seen of the controller, by its counts.
#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    reports: u64,
    alarms: u64,
    welcomes: u64,
}

impl Seen {
    fn of(snap: &Snapshot) -> Seen {
        Seen {
            reports: snap.reports,
            alarms: snap.alarms,
            welcomes: snap.welcomes,
        }
    }
}

/// What it is doing.
#[derive(Debug)]
enum Doing {
    /// Nothing.
    Still,
    /// A call sends a motion's lines and waits for their answers; a halt asked for
    /// meanwhile comes once they are taken.
    Sending { motion: u64, jog: bool, halt: bool },
    /// A move: over at the first report after `since` that says it has arrived.
    Moving { since: u64, arrival: Arrival },
    /// A jog, stopping once 0x85 is sent: over as a move is.
    Jogging {
        since: u64,
        arrival: Arrival,
        stopping: bool,
    },
    /// A move halted, by `by` at the latest.
    Halting { step: Halt, by: MonoTime },
    /// `$H` sent: homing until its answer, an alarm or a restart, by `by` at the latest.
    Homing {
        ticket: Ticket,
        before: StageState,
        by: MonoTime,
    },
    /// Homing failed with an alarm: still homing until the controller is done with it, by
    /// the welcome of the restart that follows, as grblHAL's simulator restarted, or by
    /// `$H`'s answer, or by `by`; then in alarm.
    Failing { ticket: Ticket, by: MonoTime },
    /// Homed, by `$H`'s `ok`: the first report after `since` gives where.
    Homed { since: u64 },
    /// A homing halted with a reset: its welcome, by `by`, leaves it in alarm.
    Unhoming { welcomes: u64, by: MonoTime },
}

/// A halt's steps.
#[derive(Debug)]
enum Halt {
    /// `!` sent: until a report after `since` says `Hold:0`, or `Idle`. A report that says
    /// it runs, after `nudged`, gets `!` again, as one sent before its line came is lost.
    /// Each counts from the report after the answer to a `?` the `!` overtook, which
    /// grblHAL may have made before the hold.
    Holding { since: u64, nudged: u64 },
    /// 0x18 sent: until the welcome after `welcomes`.
    Resetting { welcomes: u64 },
    /// The welcome came: the first report after `since` gives where it stopped.
    Asking { since: u64 },
}

/// When a motion has arrived, without the planner's count: once a report has shown it
/// moving, or away from where it started, or at the fifth that says `Idle`, as P0.06's probe
/// waited.
#[derive(Debug)]
struct Arrival {
    from: StagePos,
    moved: bool,
    seen: usize,
}

impl Arrival {
    /// A motion's, from `from`.
    fn from(from: StagePos) -> Arrival {
        Arrival {
            from,
            moved: false,
            seen: 0,
        }
    }

    /// Whether `r`, a report after the motion's `ok`s that puts it at `here`, says it is
    /// over: `Idle`, the planner empty, `empty` blocks free, by `Bf`; or without `Bf`, as
    /// the probe waited.
    fn arrived(&mut self, r: &Report, here: StagePos, empty: u32) -> bool {
        if r.state != State::Idle {
            self.moved = true;
            return false;
        }
        if let Some(bf) = r.buffer {
            return bf.blocks >= empty;
        }
        self.moved |= here != self.from;
        self.seen += 1;
        self.moved || self.seen >= 5
    }
}

impl Book {
    /// Sets the state, saying so if it changed.
    fn set(&mut self, state: StageState, said: &mut Vec<StageEvent>) {
        if self.state != state {
            self.state = state;
            said.push(StageEvent::State {
                state,
                position: self.position,
            });
        }
    }

    /// In alarm, for `why`, held until it is homed: an error event first, if `error`.
    fn alarm_for(&mut self, why: String, error: bool, said: &mut Vec<StageEvent>) {
        if error {
            said.push(StageEvent::Error {
                kind: ErrorKind::Hardware,
                message: why.clone(),
            });
        }
        self.alarm = Some(why);
        self.doing = Doing::Still;
        self.set(StageState::Alarm, said);
    }

    /// A failed homing is over: in alarm, for the alarm it gave, said already.
    fn failed(&mut self, said: &mut Vec<StageEvent>) {
        let why = self.alarm.take().unwrap_or_else(|| "homing failed".into());
        self.alarm_for(why, false, said);
    }

    /// The controller, connected: a `Hardware` error, if it is gone.
    fn controller(&self) -> Result<Arc<Controller>> {
        match (&self.gone, &self.controller) {
            (None, Some(c)) => Ok(c.clone()),
            (Some(why), _) => Err(Error::hardware(format!("the stage is disconnected: {why}"))),
            (None, None) => Err(Error::hardware("the stage is disconnected")),
        }
    }

    /// Whether a motion may start: connected, nothing under way, and out of alarm unless it
    /// homes. A motion while one is under way is `Busy`; one in alarm, `Hardware`, saying how
    /// to leave it, by homing the stage if it `homes`, or else by unlocking it.
    fn ready(&self, homing: bool, homes: bool) -> Result<Arc<Controller>> {
        let c = self.controller()?;
        if !matches!(self.doing, Doing::Still) || !self.state.is_still() {
            let what = if self.state.is_still() {
                "starting a motion"
            } else {
                doing(self.state)
            };
            return Err(Error::busy(format!("the stage is {what}")));
        }
        if self.state == StageState::Alarm && !homing {
            let why = self
                .alarm
                .as_deref()
                .unwrap_or("the controller is in alarm");
            let then = if homes {
                "; home it first"
            } else {
                "; unlock it first"
            };
            return Err(Error::hardware(format!(
                "the stage is in alarm: {why}{then}"
            )));
        }
        Ok(c)
    }
}

/// What a stage in `state` is doing, as a person says it.
fn doing(state: StageState) -> &'static str {
    match state {
        StageState::Idle => "idle",
        StageState::Moving => "moving",
        StageState::Jogging => "jogging",
        StageState::Homing => "homing",
        StageState::Alarm => "in alarm",
    }
}

/// `pos`, in mm, to the µm, as a stage's position: the first three axes.
fn position(mm: &[f64]) -> Option<StagePos> {
    let um = |i: usize| mm.get(i).map(|v| Um((v * 1e6).round() / 1e3));
    Some(StagePos::new(um(0)?, um(1)?, um(2)?))
}

/// The axes' words to `p`, in mm.
fn words(p: &StagePos) -> String {
    let mm = |v: Um| v.um() / 1000.0;
    format!("X{:.4} Y{:.4} Z{:.4}", mm(p.x), mm(p.y), mm(p.z))
}

/// A speed in µm/s as a feed in mm/min.
fn feed(speed: f64) -> f64 {
    speed * 0.06
}

/// What a greeting says of the stage.
struct Made {
    caps: StageCapabilities,
    own: [f64; 3],
    blocks: u32,
    homing: Duration,
    halting: Duration,
}

/// The stage `greeting` describes: each axis from `$$`, its travel a span from 0 towards
/// minus, or plus where its bit in `$23` is set (ADR-0026's guess 2); it homes, to 0, if
/// `$22`'s bit 0 says so (guess 1); its resolution an axis's step, at least the µm a report
/// gives; its model from `$I`.
fn made(greeting: &Greeting) -> Result<Made> {
    let (s, build) = (&greeting.settings, &greeting.build);
    let axes = build.axes();
    if axes < 3 {
        return Err(Error::hardware(format!(
            "the controller has {axes} axes, and a stage has x, y and z"
        )));
    }
    let ways = s.mask(23).unwrap_or(0);
    let homes = s.mask(22).unwrap_or(0) & 1 != 0;
    let seek = s.number(25).ok().filter(|v| *v > 0.0);
    let (mut list, mut own) = (Vec::new(), [0.0; 3]);
    let (mut resolution, mut search, mut slowing) = (1.0_f64, 0.0, 0.0_f64);
    for (i, axis) in (0u16..).zip(Axis::ALL) {
        let a = s.axis(i)?;
        let travel = a.travel * 1000.0;
        let span = if ways & (1 << i) != 0 {
            Span {
                min: 0.0,
                max: travel,
            }
        } else {
            Span {
                min: -travel,
                max: 0.0,
            }
        };
        let max_speed = a.max_rate * 1000.0 / 60.0;
        let acceleration = a.acceleration * 1000.0;
        resolution = resolution.max(1000.0 / a.steps_per_mm);
        // An axis that finds no switch within 1.5 times its travel fails the cycle.
        search += 1.5 * a.travel / seek.unwrap_or(a.max_rate) * 60.0;
        slowing = slowing.max(max_speed / acceleration);
        own[usize::from(i)] = s.number(160 + i).unwrap_or(0.0);
        list.push(AxisCapabilities {
            axis,
            travel: span,
            max_speed,
            acceleration,
        });
    }
    let secs = |s: f64| Duration::try_from_secs_f64(s).unwrap_or(Duration::MAX);
    Ok(Made {
        caps: StageCapabilities {
            model: model(greeting),
            axes: list,
            resolution: Um(resolution),
            home: homes.then(StagePos::default),
        },
        own,
        blocks: build.blocks(),
        homing: MARGIN.saturating_add(secs(2.0 * search)),
        halting: MARGIN.saturating_add(secs(2.0 * slowing)),
    })
}

/// The controller's model, as `$I` gives it: `grblHAL 1.1f.20261215, Simulator`.
fn model(greeting: &Greeting) -> String {
    let b = &greeting.build;
    let firmware = b.get("FIRMWARE").map(str::to_string);
    let firmware = firmware
        .or_else(|| greeting.welcome.as_ref().map(|w| w.firmware.clone()))
        .unwrap_or_else(|| "grbl".into());
    let mut model = format!("{firmware} {}", b.version);
    if !b.date.is_empty() {
        model.push_str(&format!(".{}", b.date));
    }
    if let Some(driver) = b.get("DRIVER") {
        model.push_str(&format!(", {driver}"));
    }
    if let Some(board) = b.get("BOARD") {
        model.push_str(&format!(", on {board}"));
    }
    model
}

/// A link's letter in the session: `a` for the first, wrapping after `z`.
fn letter(link: u64) -> char {
    char::from(b'a' + u8::try_from(link % 26).unwrap_or(0))
}

impl GrblStage {
    /// The stage on the controller `connect` opens a port to, recorded on `recorder`, on the
    /// recorder's clock: connected and greeted, its capabilities read from `$$` and `$I`, in
    /// the state its controller is in. `connect` is called again each time the link is
    /// lost.
    pub fn open(
        connect: impl Fn() -> Result<Arc<dyn Port>> + Send + Sync + 'static,
        recorder: Arc<Recorder>,
        options: StageOptions,
    ) -> Result<GrblStage> {
        let clock = recorder.clock().clone();
        let stop = Cancel::new();
        let c = Arc::new(Controller::start(
            connect()?,
            recorder.clone(),
            letter(0),
            options.controller,
        )?);
        let greeting = c.greet(&stop)?;
        let made = made(&greeting)?;
        let snap = c.snapshot();
        let (at, report) = snap
            .latest
            .clone()
            .unwrap_or((clock.now(), greeting.report.clone()));
        let pos = report.machine_pos(snap.wco.as_deref());
        let position = pos.as_deref().and_then(position).unwrap_or_default();
        let mut book = Book {
            controller: Some(c.clone()),
            links: 1,
            gone: None,
            state: StageState::Idle,
            doing: Doing::Still,
            position,
            at,
            backlash: Backlash::default(),
            alarm: None,
            seen: Seen::of(&snap),
            most_blocks: report.buffer.map_or(0, |bf| bf.blocks),
            motions: 0,
        };
        // It trusts the controller's state as it finds it.
        match report.state {
            State::Idle => {}
            State::Alarm => {
                let code = c.alarm();
                book.state = StageState::Alarm;
                book.alarm = Some(code.map_or_else(
                    || "the controller is in alarm".to_string(),
                    codes::describe_alarm,
                ));
            }
            State::Run | State::Jog | State::Hold => {
                book.state = StageState::Moving;
                book.doing = Doing::Moving {
                    since: snap.reports,
                    arrival: Arrival::from(position),
                };
            }
            State::Home => {
                book.state = StageState::Homing;
                book.doing = Doing::Homed {
                    since: snap.reports,
                };
            }
            _ => {
                book.state = StageState::Alarm;
                book.alarm = Some(format!("the controller is in {}", report.state_text()));
            }
        }
        let inner = Arc::new(Inner {
            clock,
            caps: made.caps,
            own: made.own,
            blocks: made.blocks,
            homing: made.homing,
            halting: made.halting,
            connect: Box::new(connect),
            recorder,
            options,
            book: Mutex::new(book),
            wakes: Wakes::default(),
            events: Events::default(),
            stop,
            calls: Mutex::new(()),
        });
        let watching = inner.clone();
        let thread = std::thread::Builder::new()
            .name(format!("grbl stage {}", c.name()))
            .spawn(move || watching.supervise())
            .map_err(|e| Error::internal(format!("couldn't start the stage's supervisor: {e}")))?;
        Ok(GrblStage {
            inner,
            supervisor: Mutex::new(Some(thread)),
        })
    }

    /// The stage at `address`, on `clock`, its session kept in memory, the last [`KEPT`]
    /// entries: a serial port's, or TCP's, each connection tried for the time an answer may
    /// take.
    pub fn connect(
        address: Address,
        clock: Arc<dyn Clock>,
        options: StageOptions,
    ) -> Result<GrblStage> {
        let within = options.controller.answer;
        let recorder = Recorder::keeping(clock, KEPT);
        GrblStage::open(move || address.open(within), recorder, options)
    }

    /// The controller, while it is connected.
    pub fn controller(&self) -> Option<Arc<Controller>> {
        let b = self.inner.lock();
        b.gone.is_none().then(|| b.controller.clone()).flatten()
    }

    /// Its session: every byte sent and line received, on every link it has had.
    pub fn recorder(&self) -> &Arc<Recorder> {
        &self.inner.recorder
    }

    /// How many links it has started: one, and one more for each try to connect again that
    /// opened a port.
    pub fn links(&self) -> u64 {
        self.inner.lock().links
    }

    /// How many of its waits, and of its controller's, a change woke that haven't looked
    /// again: with the controller's, how a test on a manual clock knows the stage has seen
    /// what came before it moves the clock on.
    pub fn woken(&self) -> usize {
        let c = self.controller();
        self.inner.wakes.woken() + c.map_or(0, |c| c.woken())
    }
}

impl Drop for GrblStage {
    fn drop(&mut self) {
        self.inner.stop.cancel();
        if let Some(thread) = lock(&self.supervisor).take() {
            let _ = thread.join();
        }
        let controller = self.inner.lock().controller.take();
        drop(controller);
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Book> {
        lock(&self.book)
    }

    /// A time on the clock, with its UTC.
    fn stamp(&self, t: MonoTime) -> Timestamp {
        Timestamp {
            mono: t,
            utc: self.clock.stamp().utc_at(t),
        }
    }

    /// Sends what was said, then wakes the waits, under the book's lock, so that a wait that
    /// sees a change finds its events sent.
    fn say(&self, said: Vec<StageEvent>) {
        for event in said {
            self.events.emit(event);
        }
        self.wakes.wake();
    }

    /// Notes `text` in the session, on the current link.
    fn note(&self, b: &Book, text: &str) {
        self.recorder.note(letter(b.links.saturating_sub(1)), text);
    }

    /// The calls' lock, if no other call holds it: `Busy` if one does.
    fn call(&self) -> Result<MutexGuard<'_, ()>> {
        match self.calls.try_lock() {
            Ok(guard) => Ok(guard),
            Err(TryLockError::Poisoned(e)) => Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => Err(Error::busy(
                "another call is starting a motion of the stage",
            )),
        }
    }

    /// The free blocks of an empty planner.
    fn empty(&self, b: &Book) -> u32 {
        if b.most_blocks == 0 {
            self.blocks
        } else {
            self.blocks.min(b.most_blocks)
        }
    }

    /// Starts a motion: ready, and its lines' answers awaited by the call. Its number.
    fn start(&self, jog: bool) -> Result<(Arc<Controller>, StagePos, u64)> {
        let mut b = self.lock();
        let c = b.ready(false, self.caps.home.is_some())?;
        b.motions += 1;
        let motion = b.motions;
        b.doing = Doing::Sending {
            motion,
            jog,
            halt: false,
        };
        Ok((c, b.position, motion))
    }

    /// Sends a motion's `lines` and waits for their answers. Once any is taken, it sets off:
    /// it says so, and the supervisor ends it; else nothing has changed, and the error says
    /// why.
    fn send(&self, c: &Controller, lines: &[String], motion: u64, jog: bool) -> Result<()> {
        let within = self.options.controller.answer;
        let never = Cancel::new();
        let mut failed: Option<Error> = None;
        let mut tickets = Vec::new();
        for line in lines {
            match c.send(line, within, &never) {
                Ok(t) => tickets.push(t),
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        let mut taken = 0;
        for t in tickets {
            match c.answer(t, within, &never) {
                Ok(a) if a.reply == Reply::Ok => taken += 1,
                Ok(a) => {
                    let e = a.check().err();
                    failed = failed.or(e);
                }
                Err(e) => failed = failed.or(Some(e)),
            }
        }
        let since = c.snapshot().reports;
        let mut b = self.lock();
        let halt = match b.doing {
            Doing::Sending {
                motion: m, halt, ..
            } if m == motion => halt,
            // An alarm or the link's loss came first, and said so.
            _ => return failed.map_or(Ok(()), Err),
        };
        let mut said = Vec::new();
        if taken == 0 {
            b.doing = Doing::Still;
            self.say(said);
            return Err(
                failed.unwrap_or_else(|| Error::hardware("no line of the motion was taken"))
            );
        }
        let arrival = Arrival::from(b.position);
        b.doing = if jog {
            Doing::Jogging {
                since,
                arrival,
                stopping: false,
            }
        } else {
            Doing::Moving { since, arrival }
        };
        b.set(
            if jog {
                StageState::Jogging
            } else {
                StageState::Moving
            },
            &mut said,
        );
        if halt && let Err(e) = self.halt_now(&mut b, c, since) {
            failed = failed.or(Some(e));
        }
        self.say(said);
        c.wakes().wake();
        failed.map_or(Ok(()), Err)
    }

    /// Halts what is under way, with the book held: 0x85 for a jog; `!` for a move, and the
    /// supervisor's reset at `Hold:0`; a reset alone for homing. Nothing, if it is still.
    fn halt_now(&self, b: &mut Book, c: &Controller, reports: u64) -> Result<()> {
        let by = self.clock.now().saturating_add(self.halting);
        match &mut b.doing {
            Doing::Sending { halt, .. } => *halt = true,
            Doing::Jogging { stopping, .. } => {
                if !*stopping {
                    c.real_time(RealTime::JogCancel)?;
                    *stopping = true;
                }
            }
            Doing::Moving { .. } => {
                let (_, after) = c.real_time_counted(RealTime::Hold)?;
                let since = after.max(reports);
                let step = Halt::Holding {
                    since,
                    nudged: since,
                };
                b.doing = Doing::Halting { step, by };
            }
            Doing::Homing { .. } => {
                let welcomes = c.snapshot().welcomes;
                c.real_time(RealTime::Reset)?;
                b.doing = Doing::Unhoming { welcomes, by };
            }
            Doing::Still
            | Doing::Halting { .. }
            | Doing::Failing { .. }
            | Doing::Homed { .. }
            | Doing::Unhoming { .. } => {}
        }
        Ok(())
    }

    /// Out of alarm where it stands, for a stage that doesn't home, before it returns: a
    /// reset first where the controller's alarm answers only reports until one, as homing
    /// does; `$X` where the controller is in alarm, as the stage's alarm may be its own, for a
    /// restart or a reconnection; then idle, at the position a report asked for after them
    /// gives. Out of alarm, whatever it is doing, it refuses, as the stage has no home.
    fn unlock(&self) -> Result<()> {
        let in_alarm = |b: &Book| -> Result<Arc<Controller>> {
            let c = b.controller()?;
            if b.state != StageState::Alarm {
                return Err(Error::invalid_argument(
                    "the stage doesn't home: home takes it out of alarm, and it isn't in alarm",
                ));
            }
            Ok(c)
        };
        // Refused before the calls' lock, so a refusal is never Busy.
        in_alarm(&self.lock())?;
        let _call = self.call()?;
        let (c, reset) = {
            let b = self.lock();
            let c = in_alarm(&b)?;
            let reset = c.alarm().is_some_and(codes::needs_reset);
            (c, reset)
        };
        let (within, never) = (self.options.controller.answer, Cancel::new());
        if reset {
            c.reset(within, &never)?;
            // The reset's welcome, asked for: no restart.
            self.lock().seen.welcomes = c.snapshot().welcomes;
        }
        let mut report = c.ask(within, &never)?;
        if report.state == State::Alarm {
            c.command("$X", within, &never)?.check()?;
            report = c.ask(within, &never)?;
        }
        let mut b = self.lock();
        if !Arc::ptr_eq(&b.controller()?, &c) {
            return Err(Error::hardware(
                "the stage reconnected as it left alarm, and is in alarm again",
            ));
        }
        // Under the book's lock, as the supervisor looks: the report asked for, or a newer.
        let snap = c.snapshot();
        let (at, latest) = snap.latest.unwrap_or((self.clock.now(), report));
        if latest.state != State::Idle {
            return Err(Error::hardware(format!(
                "the stage can't leave alarm: the controller is in {}",
                latest.state_text()
            )));
        }
        if let Some(pos) = latest
            .machine_pos(snap.wco.as_deref())
            .as_deref()
            .and_then(position)
        {
            b.position = pos;
            b.at = at;
        }
        b.alarm = None;
        b.doing = Doing::Still;
        let mut said = Vec::new();
        b.set(StageState::Idle, &mut said);
        self.say(said);
        Ok(())
    }

    /// The supervisor: watches the controller until its link is lost, says so, and connects
    /// again; until the stage is dropped.
    fn supervise(self: Arc<Self>) {
        loop {
            let Some(c) = self.lock().controller.clone() else {
                return;
            };
            let watched = watch::wait(self.clock.as_ref(), c.wakes(), &self.stop, |now| {
                self.look(&c, now)
            });
            let Ok(lost) = watched else {
                return;
            };
            self.gone(&c, &lost);
            drop(c);
            if !self.reconnect() {
                return;
            }
        }
    }

    /// One look at the controller: the position from its last report; each alarm and each
    /// welcome since the last look; and what is under way, moved on.
    fn look(&self, c: &Controller, now: MonoTime) -> Look<Lost> {
        let mut b = self.lock();
        // The homing's answer before the snapshot, so that what ended it, a welcome or an
        // alarm, is in the snapshot too: the controller fails its lines and counts the
        // welcome under one lock.
        let answer = match b.doing {
            Doing::Homing { ticket, .. } | Doing::Failing { ticket, .. } => c.try_answer(ticket),
            _ => None,
        };
        let snap = c.snapshot();
        if let Some(lost) = &snap.lost {
            return Look::Done(lost.clone());
        }
        let mut said = Vec::new();
        let fresh = snap.reports > b.seen.reports;
        let report = snap.latest.as_ref().map(|(_, r)| r).filter(|_| fresh);
        if let (Some((at, r)), true) = (&snap.latest, fresh) {
            if let Some(pos) = r
                .machine_pos(snap.wco.as_deref())
                .as_deref()
                .and_then(position)
            {
                b.position = pos;
                b.at = *at;
            }
            b.most_blocks = b.most_blocks.max(r.buffer.map_or(0, |bf| bf.blocks));
        }
        let mut poke = false;
        if snap.alarms > b.seen.alarms {
            let why = codes::describe_alarm(snap.alarmed.unwrap_or_default());
            match b.doing {
                // The reset that halted homing alarms, as it should: its welcome ends it.
                Doing::Unhoming { .. } => {}
                Doing::Homing { ticket, .. } => {
                    said.push(StageEvent::Error {
                        kind: ErrorKind::Hardware,
                        message: why.clone(),
                    });
                    b.alarm = Some(why);
                    let by = now.saturating_add(self.halting);
                    b.doing = Doing::Failing { ticket, by };
                }
                _ => b.alarm_for(why, true, &mut said),
            }
        }
        if snap.welcomes > b.seen.welcomes {
            let in_alarm = b.state == StageState::Alarm;
            match &mut b.doing {
                Doing::Halting { step, .. } if matches!(*step, Halt::Resetting { welcomes } if snap.welcomes > welcomes) =>
                {
                    *step = Halt::Asking {
                        since: snap.reports,
                    };
                    poke = true;
                }
                Doing::Unhoming { welcomes, .. } if snap.welcomes > *welcomes => {
                    b.alarm_for(HALTED_HOMING.into(), false, &mut said);
                }
                Doing::Failing { .. } => b.failed(&mut said),
                _ if in_alarm => {}
                _ => b.alarm_for(RESTARTED.into(), true, &mut said),
            }
        }
        if let Doing::Failing { .. } = b.doing
            && answer.is_some()
        {
            b.failed(&mut said);
        }
        if let Doing::Homing { before, .. } = b.doing {
            match answer {
                None => {}
                Some(Ok(a)) if a.reply == Reply::Ok => {
                    b.doing = Doing::Homed {
                        since: snap.reports,
                    };
                    poke = true;
                }
                Some(Ok(a)) => {
                    let why = a.check().err().map_or_else(String::new, |e| e.to_string());
                    said.push(StageEvent::Error {
                        kind: ErrorKind::Hardware,
                        message: format!("homing was refused: {why}"),
                    });
                    b.doing = Doing::Still;
                    b.set(before, &mut said);
                }
                Some(Err(e)) => b.alarm_for(format!("homing failed: {e}"), true, &mut said),
            }
        }
        if let Some(r) = report {
            self.report(&mut b, c, &snap, r, &mut said, &mut poke);
        }
        if let Doing::Failing { by, .. } = b.doing
            && now >= by
        {
            // No welcome, and no answer: it is done with it, as far as anyone can tell.
            b.failed(&mut said);
        }
        let by = match b.doing {
            Doing::Halting { by, .. } | Doing::Homing { by, .. } | Doing::Unhoming { by, .. } => {
                Some(by)
            }
            _ => None,
        };
        if let Some(by) = by
            && now >= by
        {
            let why = match b.doing {
                Doing::Homing { .. } => format!("homing didn't end within {:?}", self.homing),
                Doing::Unhoming { .. } => {
                    format!(
                        "no welcome came within {:?} of the reset that halted homing",
                        self.halting
                    )
                }
                _ => format!("it didn't stop within {:?} of a halt", self.halting),
            };
            self.note(&b, &format!("closing the link: {why}"));
            c.close(&why);
            // The loss comes next, and says so.
            b.doing = Doing::Still;
        }
        b.seen = Seen::of(&snap);
        if poke && let Err(e) = c.poke() {
            self.note(&b, &format!("couldn't ask for a report: {e}"));
        }
        self.say(said);
        let due = match b.doing {
            Doing::Halting { by, .. }
            | Doing::Homing { by, .. }
            | Doing::Unhoming { by, .. }
            | Doing::Failing { by, .. } => by,
            _ => MonoTime::MAX,
        };
        Look::Until(due)
    }

    /// A report since the last look, `r`: an alarm, the door or a state the stage has no
    /// name for; or the end of what is under way.
    fn report(
        &self,
        b: &mut Book,
        c: &Controller,
        snap: &Snapshot,
        r: &Report,
        said: &mut Vec<StageEvent>,
        poke: &mut bool,
    ) {
        let expected = matches!(
            b.doing,
            Doing::Unhoming { .. }
                | Doing::Halting { .. }
                | Doing::Homing { .. }
                | Doing::Failing { .. }
                | Doing::Homed { .. }
        );
        let odd = match r.state {
            State::Alarm if !expected && b.state != StageState::Alarm => Some(r.sub.map_or_else(
                || "the controller is in alarm".to_string(),
                codes::describe_alarm,
            )),
            State::Door if b.state != StageState::Alarm => {
                Some(format!("the controller's door is open, {}", r.state_text()))
            }
            State::Sleep | State::Check | State::Tool if b.state != StageState::Alarm => {
                Some(format!("the controller is in {}", r.state_text()))
            }
            _ => None,
        };
        if let Some(why) = odd {
            b.alarm_for(why, true, said);
            return;
        }
        let (empty, here) = (self.empty(b), b.position);
        match &mut b.doing {
            Doing::Moving { since, arrival } | Doing::Jogging { since, arrival, .. } => {
                if snap.reports > *since && arrival.arrived(r, here, empty) {
                    b.doing = Doing::Still;
                    b.set(StageState::Idle, said);
                }
            }
            Doing::Halting { step, .. } => match step {
                Halt::Holding { since, nudged } if snap.reports > *since => {
                    let held = r.is(State::Hold, Some(0));
                    let idle = r.state == State::Idle;
                    let done = idle && r.buffer.is_none_or(|bf| bf.blocks >= empty);
                    if done {
                        b.doing = Doing::Still;
                        b.set(StageState::Idle, said);
                    } else if held || idle {
                        // Stopped: a reset empties what is queued, and keeps the position.
                        match c.real_time(RealTime::Reset) {
                            Ok(_) => {
                                *step = Halt::Resetting {
                                    welcomes: snap.welcomes,
                                }
                            }
                            Err(e) => self.note(b, &format!("couldn't reset after a hold: {e}")),
                        }
                    } else if matches!(r.state, State::Run | State::Jog) && snap.reports > *nudged {
                        *nudged = match c.real_time_counted(RealTime::Hold) {
                            Ok((_, after)) => after.max(snap.reports),
                            Err(_) => snap.reports,
                        };
                    }
                }
                Halt::Asking { since } if snap.reports > *since => match r.state {
                    State::Idle => {
                        b.doing = Doing::Still;
                        b.set(StageState::Idle, said);
                    }
                    State::Alarm => {
                        let why = r.sub.map_or_else(
                            || "the reset after a hold alarmed".to_string(),
                            codes::describe_alarm,
                        );
                        b.alarm_for(why, true, said);
                    }
                    _ => *poke = true,
                },
                _ => {}
            },
            Doing::Homed { since } if snap.reports > *since => match r.state {
                State::Idle => {
                    b.alarm = None;
                    b.doing = Doing::Still;
                    b.set(StageState::Idle, said);
                }
                State::Alarm => {
                    let why = r.sub.map_or_else(
                        || "the controller is in alarm after homing".to_string(),
                        codes::describe_alarm,
                    );
                    b.alarm_for(why, true, said);
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// The link is lost: the stage is gone, in alarm, until it connects again.
    fn gone(&self, c: &Controller, lost: &Lost) {
        let mut b = self.lock();
        b.controller = None;
        b.gone = Some(lost.why.clone());
        b.doing = Doing::Still;
        b.state = StageState::Alarm;
        b.alarm = Some(RECONNECTED.into());
        let said = vec![StageEvent::Disconnected {
            at: self.stamp(lost.at),
            message: format!("the link to {} was lost: {}", c.name(), lost.why),
        }];
        self.say(said);
    }

    /// Connects again, waiting longer between tries, until it is back or the stage is
    /// dropped: whether it is back.
    fn reconnect(&self) -> bool {
        let mut pause = self.options.backoff;
        loop {
            if self.stop.is_cancelled() {
                return false;
            }
            match self.connect_once() {
                Ok((c, greeting)) => {
                    self.back(c, &greeting);
                    return true;
                }
                Err(e) => {
                    let b = self.lock();
                    self.note(&b, &format!("couldn't connect again: {e}"));
                }
            }
            let next = self.clock.now().saturating_add(pause);
            if self.clock.wait_until(next, &self.stop).is_err() {
                return false;
            }
            pause = pause.saturating_mul(2).min(self.options.backoff_most);
        }
    }

    /// One try: a port, a controller on it, and its greeting.
    fn connect_once(&self) -> Result<(Arc<Controller>, Greeting)> {
        let port = (self.connect)()?;
        let link = {
            let mut b = self.lock();
            b.links += 1;
            letter(b.links - 1)
        };
        let c = Controller::start(port, self.recorder.clone(), link, self.options.controller)?;
        let c = Arc::new(c);
        let greeting = c.greet(&self.stop)?;
        Ok((c, greeting))
    }

    /// Back, on `c`: in alarm, as it can't vouch for where it is, at the position its
    /// controller reads now.
    fn back(&self, c: Arc<Controller>, greeting: &Greeting) {
        let snap = c.snapshot();
        let mut b = self.lock();
        let now = self.clock.now();
        let (at, report) = snap
            .latest
            .clone()
            .unwrap_or((now, greeting.report.clone()));
        if let Some(pos) = report
            .machine_pos(snap.wco.as_deref())
            .as_deref()
            .and_then(position)
        {
            b.position = pos;
            b.at = at;
        }
        b.most_blocks = b.most_blocks.max(report.buffer.map_or(0, |bf| bf.blocks));
        b.seen = Seen::of(&snap);
        b.controller = Some(c);
        b.gone = None;
        b.doing = Doing::Still;
        b.state = StageState::Alarm;
        b.alarm = Some(RECONNECTED.into());
        let mut said = vec![
            StageEvent::Reconnected {
                at: self.stamp(now),
            },
            StageEvent::State {
                state: StageState::Alarm,
                position: b.position,
            },
        ];
        if let Ok(made) = made(greeting)
            && made.caps != self.caps
        {
            said.push(StageEvent::Error {
                kind: ErrorKind::Hardware,
                message: "the controller's settings changed while it was gone: the stage \
                          keeps those it read first, until it is opened again"
                    .into(),
            });
        }
        self.say(said);
    }
}

impl Stage for GrblStage {
    fn capabilities(&self) -> StageCapabilities {
        self.inner.caps.clone()
    }

    fn reading(&self) -> Result<StageReading> {
        let b = self.inner.lock();
        b.controller()?;
        Ok(StageReading {
            position: b.position,
            state: b.state,
            at: self.inner.stamp(b.at),
        })
    }

    /// `G53 G1` to the target at the speed asked, or `G53 G0`, in mm and mm/min, through a
    /// point past it first where the backlash asks for one: both lines queued at once.
    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        let inner = &self.inner;
        inner.caps.check_target(&target)?;
        if let Some(speed) = speed {
            StageCapabilities::check_speed(speed)?;
        }
        let _call = inner.call()?;
        let (c, from, motion) = inner.start(false)?;
        let backlash = inner.lock().backlash;
        let path = backlash.path(&inner.caps, &from, &target);
        let lines: Vec<String> = path
            .iter()
            .map(|p| match speed {
                Some(v) => format!("G21 G90 G53 G1 {} F{:.3}", words(p), feed(v)),
                None => format!("G21 G90 G53 G0 {}", words(p)),
            })
            .collect();
        inner.send(&c, &lines, motion, false)
    }

    /// `$J=` to where the jog reaches the end of its travel, at its speed, each axis kept to
    /// its fastest.
    fn jog(&self, velocity: Velocity) -> Result<()> {
        let inner = &self.inner;
        StageCapabilities::check_velocity(&velocity)?;
        let _call = inner.call()?;
        let (c, from, motion) = inner.start(true)?;
        let v = inner.caps.limit(&velocity);
        let end = inner.caps.jog_end(&from, &v);
        let line = format!("$J=G53 G21 G90 {} F{:.3}", words(&end), feed(v.speed()));
        inner.send(&c, &[line], motion, true)
    }

    /// 0x85, once.
    fn stop_jog(&self) -> Result<()> {
        let inner = &self.inner;
        let mut b = inner.lock();
        let c = b.controller()?;
        match &mut b.doing {
            Doing::Sending {
                jog: true, halt, ..
            } => *halt = true,
            Doing::Jogging { stopping, .. } if !*stopping => {
                c.real_time(RealTime::JogCancel)?;
                *stopping = true;
            }
            _ => {}
        }
        Ok(())
    }

    fn halt(&self) -> Result<()> {
        let inner = &self.inner;
        let mut b = inner.lock();
        let c = b.controller()?;
        let reports = c.snapshot().reports;
        inner.halt_now(&mut b, &c, reports)?;
        c.wakes().wake();
        Ok(())
    }

    /// `$H`, from idle or alarm; its answer, an alarm or a restart ends it. In an alarm that
    /// answers only reports until a reset, a limit's or the emergency stop's, it resets the
    /// controller first, as the controller asks: it is still, so the reset keeps the
    /// position. On a stage that doesn't home, it unlocks it instead, in alarm, where it
    /// stands, before it returns, and refuses out of alarm.
    fn home(&self) -> Result<()> {
        let inner = &self.inner;
        if inner.caps.home.is_none() {
            return inner.unlock();
        }
        let _call = inner.call()?;
        let locked = {
            let b = inner.lock();
            let c = b.ready(true, true)?;
            let locked = b.state == StageState::Alarm && c.alarm().is_some_and(codes::needs_reset);
            locked.then_some(c)
        };
        if let Some(c) = &locked {
            c.reset(inner.options.controller.answer, &Cancel::new())?;
        }
        let mut b = inner.lock();
        let c = b.ready(true, true)?;
        if locked.is_some() {
            // The reset's welcome, asked for: no restart.
            b.seen.welcomes = c.snapshot().welcomes;
        }
        let ticket = c.send("$H", inner.options.controller.answer, &Cancel::new())?;
        let before = b.state;
        let by = inner.clock.now().saturating_add(inner.homing);
        b.doing = Doing::Homing { ticket, before, by };
        let mut said = Vec::new();
        b.set(StageState::Homing, &mut said);
        inner.say(said);
        c.wakes().wake();
        Ok(())
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        let inner = &self.inner;
        let deadline = inner.clock.now().saturating_add(timeout);
        let homes = inner.caps.home.is_some();
        let got = watch::wait(inner.clock.as_ref(), &inner.wakes, cancel, |now| {
            let b = inner.lock();
            if let Err(e) = b.controller() {
                return Look::Done(Err(e));
            }
            if matches!(b.doing, Doing::Still) {
                match b.state {
                    StageState::Alarm => {
                        let why = b.alarm.as_deref().unwrap_or("the controller is in alarm");
                        let then = if homes { "; home it" } else { "; unlock it" };
                        let what = format!("the stage is in alarm: {why}{then}");
                        return Look::Done(Err(Error::hardware(what)));
                    }
                    StageState::Idle => {
                        return Look::Done(Ok(StageReading {
                            position: b.position,
                            state: b.state,
                            at: inner.stamp(b.at),
                        }));
                    }
                    _ => {}
                }
            }
            if now >= deadline {
                let what = format!("the stage was still {} after {timeout:?}", doing(b.state));
                return Look::Done(Err(Error::timeout(what)));
            }
            Look::Until(deadline)
        });
        got.unwrap_or_else(|_| Err(Error::cancelled("waiting for the stage was cancelled")))
    }

    fn backlash(&self) -> Backlash {
        self.inner.lock().backlash
    }

    /// Refused on an axis where grblHAL compensates itself, by `$160` and on, so the two
    /// never add up.
    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        let inner = &self.inner;
        inner.caps.check(&backlash)?;
        for (i, axis) in Axis::ALL.into_iter().enumerate() {
            let own = inner.own[i];
            if backlash.of(axis).um() != 0.0 && own != 0.0 {
                return Err(Error::invalid_argument(format!(
                    "{axis:?}'s backlash would add to grblHAL's own, ${}={own} mm",
                    160 + i
                )));
            }
        }
        let mut b = inner.lock();
        b.controller()?;
        b.backlash = backlash;
        inner.say(vec![StageEvent::Backlash { backlash }]);
        Ok(())
    }

    fn subscribe(&self) -> Receiver<StageEvent> {
        self.inner.events.subscribe()
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}
