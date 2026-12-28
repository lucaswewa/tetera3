//! The probe's steps, run in order on one simulator. Each notes what it found in the session,
//! and waits for what it waits for: a line, or a report that says so, never a set time. Its
//! deadlines are safety nets, and the times it records are measurements, never asserted.

use crate::link::Link;
use crate::parse::{AxisSettings, BuildInfo, Line, Report, Settings};
use crate::record::Recorder;
use crate::sim::{self, Sim};
use std::error::Error;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// What a step gives: an error says why it couldn't go on.
pub type Step<T = ()> = Result<T, Box<dyn Error>>;

/// A step of [`Probe::run`], by its name.
type Named = (&'static str, fn(&mut Probe) -> Step);

/// Reports seen while waiting, each with when it came.
pub type Seen = Vec<(Duration, Report)>;

/// How long a command's answer may take: a safety net.
pub const ANSWER: Duration = Duration::from_secs(5);
/// How long a simulator may take to listen once started.
const LISTEN: Duration = Duration::from_secs(10);
/// How long to listen on connecting: grblHAL advises a sender to wait half a second.
const HELLO: Duration = Duration::from_secs(1);
/// How long a simulator just started may take to send its welcome: a safety net. It took
/// about a second.
const BOOT: Duration = Duration::from_secs(5);
/// How often to ask for a report while waiting. grbl 1.1 advises 5 a second at most on a
/// serial port; this is TCP, to a simulator.
const PACE: Duration = Duration::from_millis(50);
/// How often while a stop is measured.
const FINE: Duration = Duration::from_millis(10);
/// How often while it homes, with `$10` as built: grblHAL answers no `?` then.
const SLOW: Duration = Duration::from_millis(250);
/// `$10`'s bit 12, which `$ES` names "Enable when homing": reports while it homes.
const HOMING_REPORTS: u32 = 1 << 12;

/// The loopback address of `port`.
pub fn local(port: u16) -> SocketAddr {
    (Ipv4Addr::LOCALHOST, port).into()
}

fn ms(d: Duration) -> String {
    format!("{:.0} ms", d.as_secs_f64() * 1000.0)
}

/// A line as it came, near enough.
fn show(line: &Line) -> String {
    match line {
        Line::Ok => "ok".into(),
        Line::Error(n) => format!("error:{n}"),
        Line::Alarm(n) => format!("ALARM:{n}"),
        Line::Welcome(w) => format!("{} {} {}", w.firmware, w.version, w.rest),
        Line::Report(r) => format!("<{}|...>", r.state_text()),
        Line::Message { key, value } => format!("[{key}:{value}]"),
        Line::Setting { number, value } => format!("${number}={value}"),
        Line::Other(text) => text.clone(),
    }
}

fn join<'a>(lines: impl IntoIterator<Item = &'a Line>) -> String {
    lines.into_iter().map(show).collect::<Vec<_>>().join(" | ")
}

/// The states `seen` passes through, each run of one named once: `Run, Hold:1, Hold:0`.
pub fn states(seen: &[(Duration, Report)]) -> String {
    let mut names: Vec<String> = Vec::new();
    for (_, r) in seen {
        let name = r.state_text();
        if names.last() != Some(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

/// When the last report in `seen` came.
fn last(seen: &[(Duration, Report)]) -> Duration {
    seen.last().map_or(Duration::ZERO, |(at, _)| *at)
}

/// The feed a report gives, from `FS` or `F`, in mm/min; 0 if it gives none.
fn feed_of(r: &Report) -> f64 {
    let value = r.get("FS").or_else(|| r.get("F")).unwrap_or_default();
    value
        .split(',')
        .next()
        .and_then(|f| f.parse().ok())
        .unwrap_or(0.0)
}

/// Whether the stage is still again, once a motion's line is answered: a report says Idle
/// or Alarm, after one has shown it moving. A report asked for just after the answer can
/// come before the motion starts; five, Idle and unmoved, say it ended unseen or never began.
#[derive(Default)]
struct Arrival {
    moved: bool,
    seen: usize,
    from: Option<f64>,
}

impl Arrival {
    fn still(&mut self, r: &Report) -> bool {
        let x = r.pos[0];
        self.moved |= !r.is("Idle", None) || *self.from.get_or_insert(x) != x;
        self.seen += 1;
        r.is("Alarm", None) || (r.is("Idle", None) && (self.moved || self.seen >= 5))
    }
}

/// Whether homing is under way and 1 mm along: a report says Home, with a feed, and an axis
/// 1 mm from where the first such report put it; or says it isn't homing any more. A report
/// pushed as homing starts says Home with no feed, before the cycle moves anything.
#[derive(Default)]
struct Homing {
    first: Option<Vec<f64>>,
}

impl Homing {
    fn along(&mut self, r: &Report) -> bool {
        if !r.is("Home", None) {
            return true;
        }
        if feed_of(r) == 0.0 {
            return false;
        }
        let first = self.first.get_or_insert_with(|| r.pos.clone());
        r.pos
            .iter()
            .zip(first.iter())
            .any(|(a, b)| (a - b).abs() >= 1.0)
    }
}

/// A probe of one simulator, over link `a`.
pub struct Probe {
    /// What it found, a line each, each also noted in the session.
    pub found: Vec<String>,
    /// The link to the simulator.
    pub a: Link,
    /// The simulator's settings, once read.
    pub settings: Settings,
    /// Which way X moves away from its home switch, by `$23`: -1 or 1. Motions go that way
    /// first from where the simulator starts, so soft limits, if on, don't refuse them.
    pub away: f64,
    rec: Arc<Recorder>,
    exe: PathBuf,
    work: PathBuf,
    /// The simulator, if the probe started it.
    sim: Option<Sim>,
    /// When it was started, on the session's clock.
    started: Duration,
    /// X's settings, grbl's defaults until `$$` is read.
    x: AxisSettings,
}

/// Starts `exe` on `port` in `dir`, noting it on `link`, and gives it with when it started:
/// once Windows has made its process, which can take a while.
fn launch(rec: &Recorder, link: char, exe: &Path, port: u16, dir: &Path) -> Step<(Sim, Duration)> {
    let asked = rec.now();
    let sim = Sim::start(exe, port, dir)?;
    let started = rec.now();
    let (exe, id, took) = (exe.display(), sim.id(), ms(started - asked));
    rec.note(
        link,
        &format!("started {exe} -p {port}, process {id}, {took} after asking"),
    );
    Ok((sim, started))
}

impl Probe {
    /// Starts `exe` on `port` in `work`'s folder `a`, and connects to it.
    pub fn start(rec: Arc<Recorder>, exe: &Path, work: &Path, port: u16) -> Step<Probe> {
        let (sim, started) = launch(&rec, 'a', exe, port, &work.join("a"))?;
        let a = Link::connect('a', local(port), &rec, LISTEN)?;
        a.note(&format!(
            "connected {} after the start",
            ms(a.now() - started)
        ));
        let mut probe = Probe::over(rec, a);
        (probe.exe, probe.work, probe.started) = (exe.into(), work.into(), started);
        probe.sim = Some(sim);
        Ok(probe)
    }

    /// A probe over `a`, with no simulator of its own to restart: [`Probe::start`] gives it
    /// one, and the tests give it a fake.
    pub fn over(rec: Arc<Recorder>, a: Link) -> Probe {
        let x = AxisSettings {
            steps_per_mm: 250.0,
            max_rate: 500.0,
            acceleration: 10.0,
            travel: 200.0,
        };
        Probe {
            found: Vec::new(),
            a,
            settings: Settings::default(),
            away: -1.0,
            rec,
            exe: PathBuf::new(),
            work: PathBuf::new(),
            sim: None,
            started: Duration::ZERO,
            x,
        }
    }

    /// Runs every step in order, noting any that stops, and why.
    pub fn run(&mut self) {
        let steps: [Named; 14] = [
            ("the welcome", Probe::greet),
            ("the build", Probe::build),
            ("the settings", Probe::read_settings),
            ("the reports", Probe::reports),
            ("errors", Probe::errors),
            ("a move", Probe::move_and_back),
            ("jogs", Probe::jogs),
            ("feed holds", Probe::holds),
            ("an alarm", Probe::alarm),
            ("homing", Probe::homing),
            ("a reset while homing", Probe::reset_homing),
            ("soft limits", Probe::soft_limits),
            ("reconnecting", Probe::reconnect),
            ("sharing", Probe::sharing),
        ];
        for (name, step) in steps {
            self.a.note(&format!("step: {name}"));
            if let Err(why) = step(self) {
                self.found(format!("{name}: stopped: {why}"));
            }
        }
    }

    fn found(&mut self, text: String) {
        self.a.note(&format!("found: {text}"));
        self.found.push(text);
    }

    /// Sends `cmd`, and gives its answer, the `ok` or `error:N` it ends with.
    fn answer(&mut self, cmd: &str) -> Step<String> {
        Ok(self
            .a
            .command(cmd, ANSWER)?
            .last()
            .map(show)
            .unwrap_or_default())
    }

    /// A report now.
    pub fn here(&mut self) -> Step<Report> {
        Ok(self.a.report_by(b'?', ANSWER)?.ok_or("no report")?)
    }

    /// The state a report gives now, asked for with `byte`, or None.
    fn state_by(link: &mut Link, byte: u8) -> Step<Option<String>> {
        Ok(link.report_by(byte, HELLO)?.map(|r| r.state_text()))
    }

    /// Waits for the answer to the line sent at `sent`, `ok` or `error:N`, and shows it with
    /// how long it took.
    pub fn answered(&mut self, sent: Duration) -> Step<String> {
        let done = |l: &Line| matches!(l, Line::Ok | Line::Error(_));
        let line = self.a.take_until(sent + ANSWER, done).ok_or("no answer")?;
        let at = self.a.log.last().map_or(sent, |(at, _)| *at);
        Ok(format!("{} after {}", show(&line), ms(at - sent)))
    }

    /// Once a motion's line is answered, waits until a report says the stage is still
    /// again ([`Arrival`]), within `within`.
    pub fn arrived(&mut self, within: Duration, seen: &mut Seen) -> Step<Report> {
        let mut arrival = Arrival::default();
        let r = self.a.until(within, PACE, seen, |r| arrival.still(r))?;
        Ok(r.ok_or("never still")?)
    }

    /// If a report says the stage is in alarm, as grblHAL starts with homing needed at
    /// start, sends `$X`, and gives the state and what came; otherwise None.
    pub fn unlock(&mut self) -> Step<Option<String>> {
        let r = self.here()?;
        if !r.is("Alarm", None) {
            return Ok(None);
        }
        let from = self.a.now();
        let ok = self.answer("$X")?;
        let said = self.said(from);
        Ok(Some(format!("{}: $X {ok}; said {said:?}", r.state_text())))
    }

    /// Sends 0x18, a soft reset, and waits for the welcome every reset ends with: a `?` sent
    /// before it may go unanswered. Gives when the reset went, and how long the welcome took,
    /// if it came.
    pub fn reset(&mut self) -> Step<(Duration, Option<Duration>)> {
        let sent = self.a.real_time(0x18)?;
        let welcome = |l: &Line| matches!(l, Line::Welcome(_));
        let heard = self.a.take_until(sent + ANSWER, welcome).is_some();
        let at = self.a.log.last().map_or(sent, |(at, _)| *at);
        Ok((sent, heard.then(|| at - sent)))
    }

    /// Waits until a report says the stage is still, Idle or in alarm, within `within`. Only
    /// from a state that isn't, such as a hold: after a line, [`Probe::arrived`].
    pub fn settle(&mut self, within: Duration, seen: &mut Seen) -> Step<Report> {
        let still = |r: &Report| r.is("Idle", None) || r.is("Alarm", None);
        Ok(self
            .a
            .until(within, PACE, seen, still)?
            .ok_or("never still")?)
    }

    /// Waits, a report every `pace`, until one says `state`, with `sub` if given.
    fn wait_for(
        &mut self,
        state: &str,
        sub: Option<u16>,
        within: Duration,
        seen: &mut Seen,
    ) -> Step<Report> {
        let r = self.a.until(within, FINE, seen, |r| r.is(state, sub))?;
        Ok(r.ok_or_else(|| format!("never {state}"))?)
    }

    /// Waits until a report puts X at least 1 mm from `from`.
    fn moved(&mut self, from: f64, within: Duration) -> Step<Report> {
        let far = |r: &Report| (r.pos[0] - from).abs() >= 1.0;
        Ok(self
            .a
            .until(within, PACE, &mut Vec::new(), far)?
            .ok_or("never moved")?)
    }

    /// The lines other than reports received since `from`.
    fn said(&self, from: Duration) -> String {
        join(self.a.since(from).filter(|l| !matches!(l, Line::Report(_))))
    }

    /// The first alarm received since `from`, as it came, or `no alarm`.
    fn alarm_since(&self, from: Duration) -> String {
        let alarm = self.a.since(from).find_map(|l| match l {
            Line::Alarm(n) => Some(format!("ALARM:{n}")),
            _ => None,
        });
        alarm.unwrap_or_else(|| "no alarm".into())
    }

    /// The feed for moves and jogs, in mm/min: half X's fastest, up to 600.
    fn feed(&self) -> f64 {
        (self.x.max_rate / 2.0).min(600.0)
    }

    /// A long move's length, in mm: a quarter of X's travel, up to 20.
    fn long(&self) -> f64 {
        if self.x.travel > 0.0 {
            (self.x.travel / 4.0).min(20.0)
        } else {
            20.0
        }
    }

    /// A safety net for a move of `mm` at `feed` mm/min on X: thrice its time, and 5 s.
    fn time_for(&self, mm: f64, feed: f64) -> Duration {
        let v = feed / 60.0;
        Duration::from_secs_f64((mm.abs() / v + 2.0 * v / self.x.acceleration) * 3.0 + 5.0)
    }

    /// A safety net for a homing cycle: twice its search, 1.5 times each axis's travel at
    /// `$25`'s seek rate, and 10 s.
    fn search(&self) -> Duration {
        let seek = self.settings.number(25).unwrap_or(500.0);
        let axes = (0..self.a.axes as u16).filter_map(|i| self.settings.axis(i).ok());
        let search: f64 = axes.map(|a| 1.5 * a.travel.max(1.0) / seek * 60.0).sum();
        Duration::from_secs_f64(search * 2.0 + 10.0)
    }

    /// What comes on connecting: until the welcome, or a second, or for a simulator just
    /// started, until its welcome, which comes once it has started.
    fn listen(&mut self, link: char) -> Step {
        let from = self.a.now();
        let welcome = |l: &Line| matches!(l, Line::Welcome(_));
        let until = (from + HELLO).max(self.started + BOOT);
        let heard = self.a.take_until(until, welcome).is_some();
        let at = self.a.log.last().map_or(from, |(at, _)| *at);
        let text = if heard {
            let (after, start) = (ms(at - from), ms(at - self.started));
            format!("the welcome {after} after connecting, {start} after the start")
        } else {
            format!("no welcome within {}", ms(self.a.now() - from))
        };
        let said = self.said(from);
        self.found(format!("{link}, on connecting: {text}; said {said:?}"));
        Ok(())
    }

    /// The welcome: whether it comes on connecting, and after a soft reset while idle.
    pub fn greet(&mut self) -> Step {
        self.listen('a')?;
        let (reset, heard) = self.reset()?;
        let text = heard.map_or("no welcome".into(), |t| {
            format!("the welcome after {}", ms(t))
        });
        let said = self.said(reset);
        self.found(format!("0x18 while idle: {text}; said {said:?}"));
        Ok(())
    }

    /// `$I` and `$I+`: the build.
    pub fn build(&mut self) -> Step {
        let mut before: Option<Vec<String>> = None;
        for cmd in ["$I", "$I+"] {
            let lines: Vec<String> = self.a.command(cmd, ANSWER)?.iter().map(show).collect();
            let text = match BuildInfo::parse(lines.iter().map(String::as_str)) {
                Ok(b) => {
                    self.a.axes = b.axes();
                    let more: Vec<String> =
                        b.more.iter().map(|(k, v)| format!("{k}:{v}")).collect();
                    let (v, d, o, s) = (&b.version, &b.date, &b.options, &b.sizes);
                    format!(
                        "{cmd}: {v} of {d}, options {o}, sizes {s:?}; {}",
                        more.join(" | ")
                    )
                }
                Err(why) => format!("{cmd}: refused: {why}: {}", lines.join(" | ")),
            };
            let same = before.as_ref() == Some(&lines);
            self.found(if same {
                format!("{cmd}: the same {} lines as $I", lines.len())
            } else {
                text
            });
            before = Some(lines);
        }
        Ok(())
    }

    /// `$$`: the settings, and what they say of the axes, reports and homing; `$ES`'s names
    /// for any backlash settings; and that `$EA` and `$EE` list the alarms and errors.
    pub fn read_settings(&mut self) -> Step {
        let lines: Vec<String> = self.a.command("$$", ANSWER)?.iter().map(show).collect();
        self.settings = Settings::parse(lines.iter().map(String::as_str))?;
        self.found(format!("$$: {} settings", self.settings.0.len()));
        for (i, name) in (0..self.a.axes as u16).zip("XYZABCUVW".chars()) {
            let text = match self.settings.axis(i) {
                Ok(a) => {
                    let (s, r, c, t) = (a.steps_per_mm, a.max_rate, a.acceleration, a.travel);
                    format!("{name}: {s} steps/mm, {r} mm/min, {c} mm/s^2, travel {t} mm")
                }
                Err(why) => format!("{name}: refused: {why}"),
            };
            self.found(text);
        }
        self.x = self.settings.axis(0)?;
        self.away = if self.settings.mask(23)? & 1 == 0 {
            -1.0
        } else {
            1.0
        };
        // Backlash's, $160 to $162, are a community reference's, not the wiki's.
        let named = [
            10, 13, 20, 21, 22, 23, 24, 25, 26, 27, 40, 43, 44, 45, 46, 160, 161, 162, 481,
        ];
        let get = |n: &u16| Some(format!("${n}={}", self.settings.0.get(n)?));
        let named: Vec<String> = named.iter().filter_map(get).collect();
        self.found(format!(
            "for reports, limits, homing and backlash: {}",
            named.join(" ")
        ));
        let names = self.a.command("$ES", ANSWER)?;
        let backlash = |l: &&Line| matches!(l, Line::Message { value, .. } if value.to_lowercase().contains("backlash"));
        let backlash = join(names.iter().filter(backlash));
        let last = names.last().map(show).unwrap_or_default();
        self.found(format!(
            "$ES: {} lines, ending {last}; backlash: {backlash:?}",
            names.len()
        ));
        for cmd in ["$EA", "$EE"] {
            let lines = self.a.command(cmd, ANSWER)?;
            let last = lines.last().map(show).unwrap_or_default();
            self.found(format!("{cmd}: {} lines, ending {last}", lines.len()));
        }
        Ok(())
    }

    /// `?` and grblHAL's 0x87, the full report; then `$G` and `$#`.
    pub fn reports(&mut self) -> Step {
        for (byte, name) in [(b'?', "?"), (0x87, "0x87")] {
            let text = match self.a.report_by(byte, ANSWER)? {
                Some(r) => {
                    let fields: Vec<&str> = r.fields.iter().map(|(k, _)| k.as_str()).collect();
                    format!("{name}: {}, with {}", r.state_text(), fields.join(", "))
                }
                None => format!("{name}: no report within 5 s"),
            };
            self.found(text);
        }
        for cmd in ["$G", "$#"] {
            let lines = join(&self.a.command(cmd, ANSWER)?);
            self.found(format!("{cmd}: {lines}"));
        }
        Ok(())
    }

    /// An error, and whether grblHAL repeats it for the lines after until a `$` command or
    /// an empty line, as its wiki says it does at compatibility level 0.
    pub fn errors(&mut self) -> Step {
        let mut answers = Vec::new();
        for cmd in ["X", "G4 P0", "", "G4 P0"] {
            answers.push(format!("'{cmd}' {}", self.answer(cmd)?));
        }
        self.found(format!("in turn: {}", answers.join(", ")));
        Ok(())
    }

    /// A 1 mm move, `G53 G1`, until a report says Idle; then `G53 G0` back. If the simulator
    /// is in alarm, `$X` first.
    pub fn move_and_back(&mut self) -> Step {
        if let Some(text) = self.unlock()? {
            self.found(format!("before moving, in {text}"));
        }
        let (feed, x0) = (self.feed(), self.here()?.pos[0]);
        let there = format!("G53 G1 X{:.3} F{feed:.0}", x0 + self.away);
        for (cmd, rate) in [(there, feed), (format!("G53 G0 X{x0:.3}"), self.x.max_rate)] {
            let (mut seen, sent) = (Vec::new(), self.a.send(&cmd)?);
            let ok = self.answered(sent)?;
            let end = self.arrived(self.time_for(1.0, rate), &mut seen)?;
            let (took, x) = (ms(last(&seen) - sent), end.pos[0]);
            self.found(format!(
                "{cmd}: {ok}; {}; still after {took}, X {x:.3}",
                states(&seen)
            ));
        }
        Ok(())
    }

    /// Whether the five reports after `idle`, one that says the stage is still, say the same.
    fn unchanged(&mut self, idle: &Report) -> Step<String> {
        let (mut seen, mut n) = (Vec::new(), 0);
        self.a.until(ANSWER, PACE, &mut seen, |_| {
            n += 1;
            n >= 5
        })?;
        let moved = seen
            .iter()
            .any(|(_, r)| r.pos != idle.pos || r.state != idle.state);
        let what = if moved {
            format!("they change: {}", states(&seen))
        } else {
            "the same".into()
        };
        let n = seen.len();
        Ok(format!("{n} reports after {}: {what}", idle.state_text()))
    }

    /// [`Probe::unchanged`], noted as found `after` what.
    fn still(&mut self, idle: &Report, after: &str) -> Step {
        let text = self.unchanged(idle)?;
        self.found(format!("{after}: {text}"));
        Ok(())
    }

    /// The first line since `from` that ends what was sent: `ok`, `error:N` or `ALARM:N`,
    /// with when it came. Until one has come, it asks for a report every `pace`, up to
    /// `deadline`: then None. Gives too how many `?` it sent.
    fn over_by(
        &mut self,
        from: Duration,
        deadline: Duration,
        pace: Duration,
    ) -> Step<(Option<(Duration, Line)>, usize)> {
        let over = |l: &Line| matches!(l, Line::Ok | Line::Error(_) | Line::Alarm(_));
        let came = self.a.log.iter().find(|(at, l)| *at >= from && over(l));
        let (mut asked, mut end) = (0, came.cloned());
        while end.is_none() && self.a.now() < deadline && self.a.closed.is_none() {
            self.a.real_time(b'?')?;
            asked += 1;
            if self
                .a
                .take_until((self.a.now() + pace).min(deadline), over)
                .is_some()
            {
                end = self.a.log.last().cloned();
            }
        }
        Ok((end, asked))
    }

    /// After `$H`, sent at `sent`: a report pushed as homing starts, as grblHAL's wiki says,
    /// listened for without asking until one comes, or a line that ends the cycle, or a
    /// second has passed.
    fn pushed(&mut self, sent: Duration) -> String {
        let heard = |l: &Line| {
            matches!(
                l,
                Line::Report(_) | Line::Ok | Line::Error(_) | Line::Alarm(_)
            )
        };
        let line = self.a.take_until(sent + HELLO, heard);
        let at = self.a.log.last().map_or(sent, |(at, _)| *at);
        match line {
            Some(Line::Report(r)) => format!(
                "pushed <{}|...> at {:?}, {} after it",
                r.state_text(),
                r.pos,
                ms(at - sent)
            ),
            Some(line) => format!("none pushed before {}", show(&line)),
            None => "none pushed within 1 s".into(),
        }
    }

    /// The reports received since `from`, each with when it came.
    fn reports_since(&self, from: Duration) -> Seen {
        let lines = self.a.log.iter().filter(|(at, _)| *at >= from);
        let reports = lines.filter_map(|(at, l)| match l {
            Line::Report(r) => Some((*at, r.clone())),
            _ => None,
        });
        reports.collect()
    }

    /// A 1 mm move away from X's home switch, `G53 G1`: whether it was taken, and what came,
    /// to where the stage was still again.
    fn try_move(&mut self) -> Step<(bool, String)> {
        let (feed, x) = (self.feed(), self.here()?.pos[0] + self.away);
        let cmd = format!("G53 G1 X{x:.3} F{feed:.0}");
        let sent = self.a.send(&cmd)?;
        let ok = self.answered(sent)?;
        if !ok.starts_with("ok") {
            return Ok((false, format!("'{cmd}' {ok}")));
        }
        let end = self.arrived(self.time_for(1.0, feed), &mut Vec::new())?;
        let (state, x) = (end.state_text(), end.pos[0]);
        Ok((true, format!("'{cmd}' {ok}; then {state}, X {x:.3}")))
    }

    /// A 1 mm jog to its end; a long one cancelled by 0x85 once 1 mm along; and three long
    /// ones, each with 0x85 sent at once after it, as the walk-through's `stop_jog` expects
    /// grbl to ignore. Each goes away from X's home switch, to a target in machine
    /// coordinates, as the HAL's driver jogs.
    pub fn jogs(&mut self) -> Step {
        let (feed, long) = (self.feed(), self.long());
        let jog = |x: f64| format!("$J=G53 G21 X{x:.3} F{feed:.0}");
        let (x0, mut seen) = (self.here()?.pos[0], Vec::new());
        let sent = self.a.send(&jog(x0 + self.away))?;
        let ok = self.answered(sent)?;
        let end = self.arrived(self.time_for(1.0, feed), &mut seen)?;
        let (took, on) = (ms(last(&seen) - sent), (end.pos[0] - x0).abs());
        self.found(format!(
            "$J= 1 mm at {feed} mm/min: {ok}; {}; still after {took}, {on:.3} mm on",
            states(&seen)
        ));
        let within = self.time_for(long, feed);
        self.a.send(&jog(end.pos[0] + self.away * long))?;
        let along = self.moved(end.pos[0], within)?;
        let (cancel, mut stop) = (self.a.real_time(0x85)?, Vec::new());
        let end = self.wait_for("Idle", None, within, &mut stop)?;
        let (took, on) = (ms(last(&stop) - cancel), (end.pos[0] - along.pos[0]).abs());
        let (was, went) = (along.state_text(), states(&stop));
        self.found(format!(
            "$J= {long} mm, 0x85 in {was}: {went}; Idle {took} after, {on:.3} mm on"
        ));
        self.still(&end, "after 0x85")?;
        let mut tries = Vec::new();
        for _ in 0..3 {
            let x0 = self.here()?.pos[0];
            let sent = self.a.send(&jog(x0 + self.away * long))?;
            let (cancel, mut seen) = (self.a.real_time(0x85)?, Vec::new());
            let ok = self.answered(sent)?;
            let end = self.arrived(within, &mut seen)?;
            let (gap, on) = (ms(cancel - sent), (end.pos[0] - x0).abs());
            tries.push(format!(
                "0x85 {gap} after it: {ok}; {}; {on:.3} mm on",
                states(&seen)
            ));
        }
        self.found(format!("$J= {long} mm, three times: {}", tries.join("; ")));
        Ok(())
    }

    /// Starts a long `G53 G1` going `way`, and gives where it starts and its target.
    fn start_long(&mut self, way: f64) -> Step<(f64, f64)> {
        let x0 = self.here()?.pos[0];
        let target = x0 + way * self.long();
        self.a
            .send(&format!("G53 G1 X{target:.3} F{:.0}", self.feed()))?;
        Ok((x0, target))
    }

    /// A feed hold, `!`, during a long move, until a report says Hold:0, then `~` to its end;
    /// a hold again, then a soft reset, 0x18, once Hold:0; and a hold, then a reset while a
    /// report still says Hold:1, slowing, where grbl 1.1's documentation says a reset alarms.
    pub fn holds(&mut self) -> Step {
        let within = self.time_for(self.long(), self.feed());
        let cases = [
            (b'~', 0, self.away),
            (0x18, 0, -self.away),
            (0x18, 1, self.away),
        ];
        for (byte, sub, way) in cases {
            let (x0, target) = self.start_long(way)?;
            let along = self.moved(x0, within)?;
            let (hold, mut stop) = (self.a.real_time(b'!')?, Vec::new());
            let held = self.wait_for("Hold", Some(sub), within, &mut stop)?;
            let (took, on) = (ms(last(&stop) - hold), (held.pos[0] - along.pos[0]).abs());
            let (was, went, at) = (along.state_text(), states(&stop), held.state_text());
            self.found(format!(
                "! in {was}: {went}; {at} {took} after, {on:.3} mm on"
            ));
            let (name, sent, welcome) = if byte == 0x18 {
                let (sent, welcome) = self.reset()?;
                ("0x18", sent, welcome)
            } else {
                ("~", self.a.real_time(byte)?, None)
            };
            let mut after = Vec::new();
            let end = self.settle(within, &mut after)?;
            let (took, x, from) = (ms(last(&after) - sent), end.pos[0], held.pos[0]);
            let (went, said) = (states(&after), self.said(sent));
            let welcome =
                welcome.map_or(String::new(), |t| format!(", the welcome after {}", ms(t)));
            let alarm = self.alarm_since(sent);
            let to = format!("X {from:.3} to {x:.3}, for {target:.3}");
            self.found(format!(
                "{name} at {at}: {alarm}; {went}; still after {took}{welcome}, {to}; said {said:?}"
            ));
            self.still(&end, &format!("after {name} at {at}"))?;
            if end.is("Alarm", None) {
                self.answer("$X")?;
            }
        }
        Ok(())
    }

    /// Soft resets while moving, which grbl 1.1's documentation says alarm, `ALARM:3`: six
    /// during a move and four during a jog, each once a report shows it 1 mm along, and each
    /// back the way the one before came, with `$X` after each that alarms.
    pub fn alarm(&mut self) -> Step {
        let (feed, long) = (self.feed(), self.long());
        let within = self.time_for(long, feed);
        for (what, tries) in [("G53 G1", 6), ("$J=G53 G21", 4)] {
            let (mut outcomes, mut alarms) = (Vec::new(), 0);
            for i in 0..tries {
                let way = if i % 2 == 0 { self.away } else { -self.away };
                let x0 = self.here()?.pos[0];
                let cmd = format!("{what} X{:.3} F{feed:.0}", x0 + way * long);
                let sent = self.a.send(&cmd)?;
                self.answered(sent)?;
                let along = self.moved(x0, within)?;
                let (reset, _) = self.reset()?;
                let end = self.settle(ANSWER, &mut Vec::new())?;
                let alarm = self.alarm_since(reset);
                alarms += usize::from(alarm != "no alarm");
                let (was, x) = (along.state_text(), along.pos[0]);
                let mut text = format!(
                    "{alarm} in {was} at X {x:.3}, then {} at X {:.3}",
                    end.state_text(),
                    end.pos[0]
                );
                if end.is("Alarm", None) {
                    let unlock = self.a.now();
                    self.answer("$X")?;
                    text += &format!(", $X: {:?}", self.said(unlock));
                }
                outcomes.push(text);
            }
            self.found(format!(
                "0x18 during {what}, {tries} times, {alarms} alarmed: {}",
                outcomes.join("; ")
            ));
        }
        Ok(())
    }

    /// Homing: `$H` as the build's settings have it; if homing is off, again with `$22=1`.
    /// Whether a report is pushed as it starts, whether `?` is answered while it homes, how
    /// the cycle ends, and where.
    pub fn homing(&mut self) -> Step {
        let was = self.settings.mask(22)?;
        if was & 1 == 0 {
            let (h, set) = (self.answer("$H")?, self.answer("$22=1")?);
            self.found(format!("$H with $22={was}: {h}; $22=1: {set}"));
        }
        let sent = self.a.send("$H")?;
        let pushed = self.pushed(sent);
        let (end, asked) = self.over_by(sent, sent + self.search(), SLOW)?;
        // A cycle that fails resets the controller: the welcome comes after its alarm.
        if let Some((at, Line::Alarm(_))) = &end {
            let welcome = |l: &Line| matches!(l, Line::Welcome(_));
            self.a.take_until(*at + ANSWER, welcome);
        }
        let reports = self.reports_since(sent);
        let (ended, took) = match &end {
            Some((at, line)) => (show(line), ms(*at - sent)),
            None => ("nothing".into(), ms(self.a.now() - sent)),
        };
        let (n, said) = (reports.len(), self.said(sent));
        self.found(format!(
            "$H: {ended} after {took}; {pushed}; {n} reports to {asked} ?: {}; said {said:?}",
            states(&reports)
        ));
        let (r, pulloff) = (
            self.here()?,
            self.settings.0.get(&27).cloned().unwrap_or_default(),
        );
        let dir = self.settings.mask(23)?;
        self.found(format!(
            "after $H: {}, at {:?}, with $23={dir}, $27={pulloff}",
            r.state_text(),
            r.pos
        ));
        Ok(())
    }

    /// A soft reset partway through `$H`, which grblHAL's documentation says alarms,
    /// `ALARM:6`. With `$10`'s bit 12, which `$ES` names "Enable when homing", reports come
    /// while it homes, so the reset waits for one that shows it 1 mm along ([`Homing`]).
    /// Then the alarm, the state and position the reports give after it, and whether a move
    /// needs `$X` or a new `$H`. `$10` is put back after.
    pub fn reset_homing(&mut self) -> Step {
        let was = self.settings.mask(10)?;
        let reports = was | HOMING_REPORTS;
        let set = self.answer(&format!("$10={reports}"))?;
        let reset = self.reset_while_homing(&format!("$10={reports}: {set}"));
        let back = self.answer(&format!("$10={was}"));
        let reset = reset?;
        back?;
        if reset {
            self.move_after_alarm()?;
        }
        Ok(())
    }

    /// [`Probe::reset_homing`]'s reset, with `$10` set as `set` says: whether it reset, or
    /// the cycle ended first.
    fn reset_while_homing(&mut self, set: &str) -> Step<bool> {
        let from = self.here()?;
        let sent = self.a.send("$H")?;
        let pushed = self.pushed(sent);
        let (mut seen, mut homing, within) = (Vec::new(), Homing::default(), self.search());
        let r = self
            .a
            .until(within, PACE, &mut seen, |r| homing.along(r))?
            .ok_or("no report while homing")?;
        let home: Vec<&Report> = seen
            .iter()
            .map(|(_, r)| r)
            .filter(|r| r.is("Home", None))
            .collect();
        let first = home
            .iter()
            .find(|r| feed_of(r) > 0.0)
            .map(|r| r.pos.clone());
        let during = format!(
            "{set}; $H from MPos {:?}: {pushed}; then {} reports saying Home, the first moving \
             at {first:?}",
            from.pos,
            home.len()
        );
        if !r.is("Home", None) {
            let said = self.said(sent);
            self.found(format!(
                "{during}; the cycle ended before it was 1 mm along, {}: said {said:?}",
                r.state_text()
            ));
            return Ok(false);
        }
        let (reset, welcome) = self.reset()?;
        let mut after = Vec::new();
        let end = self.settle(ANSWER, &mut after)?;
        let unchanged = self.unchanged(&end)?;
        let (alarm, said) = (self.alarm_since(reset), self.said(reset));
        let which = if end.get("MPos").is_some() {
            "MPos"
        } else {
            "WPos"
        };
        let welcome = welcome.map_or("no welcome".into(), |t| {
            format!("the welcome after {}", ms(t))
        });
        self.found(format!(
            "{during}; 0x18 {} after $H, at {:?}: {alarm}, {welcome}; {}; at {which} {:?}; \
             {unchanged}; said {said:?}",
            ms(reset - sent),
            r.pos,
            states(&after),
            end.pos
        ));
        Ok(true)
    }

    /// Tries a move as the stage is, then after `$X`, then after a new `$H`, until one is
    /// taken, and notes what each said.
    fn move_after_alarm(&mut self) -> Step {
        let (mut taken, text) = self.try_move()?;
        let mut tried = vec![text];
        for unlock in ["$X", "$H"] {
            if taken {
                break;
            }
            let at = self.a.send(unlock)?;
            let within = if unlock == "$H" {
                self.search()
            } else {
                ANSWER
            };
            self.over_by(at, at + within, PACE)?;
            tried.push(format!("{unlock}: {:?}", self.said(at)));
            let (ok, text) = self.try_move()?;
            tried.push(text);
            taken = ok;
        }
        self.found(format!("a move after it: {}", tried.join("; ")));
        Ok(())
    }

    /// Soft limits, `$20=1`, which grbl takes only with homing on: a jog to just past each
    /// end of X's travel, were it to run from 0 away from the home switch, by `$23`; then a
    /// move to just past the end at 0, which grbl 1.1's documentation says alarms,
    /// `ALARM:2`. A jog taken is cancelled once 1 mm along, and `$20` is put back after.
    pub fn soft_limits(&mut self) -> Step {
        if let Some(text) = self.unlock()? {
            self.found(format!("before, in {text}"));
        }
        let was = self.settings.number(20)?;
        let set = self.answer("$20=1")?;
        let done = self.past_the_travel(&set);
        let back = self.answer(&format!("$20={was}"));
        done?;
        back?;
        Ok(())
    }

    fn past_the_travel(&mut self, set: &str) -> Step {
        let (feed, travel) = (self.feed(), self.x.travel);
        let (near, far) = (-self.away, self.away * (travel + 1.0));
        let mut jogs = Vec::new();
        for x in [near, far] {
            let from = self.here()?.pos[0];
            let cmd = format!("$J=G53 G21 X{x:.3} F{feed:.0}");
            let sent = self.a.send(&cmd)?;
            let ok = self.answered(sent)?;
            let mut text = format!("'{cmd}' from X {from:.3}: {ok}");
            if ok.starts_with("ok") {
                self.moved(from, self.time_for(1.0, feed))?;
                self.a.real_time(0x85)?;
                let end = self.wait_for("Idle", None, ANSWER, &mut Vec::new())?;
                text += &format!(", taken; cancelled 1 mm along, at X {:.3}", end.pos[0]);
            }
            jogs.push(text);
        }
        self.found(format!("$20=1: {set}; {}", jogs.join("; ")));
        let from = self.here()?;
        let cmd = format!("G53 G1 X{near:.3} F{feed:.0}");
        let within = self.time_for(near - from.pos[0], feed);
        let sent = self.a.send(&cmd)?;
        let (end, _) = self.over_by(sent, sent + within, PACE)?;
        let ended = end.map_or("nothing".into(), |(at, line)| {
            format!("{} after {}", show(&line), ms(at - sent))
        });
        let r = self.settle(within, &mut Vec::new())?;
        let (x0, x) = (from.pos[0], r.pos[0]);
        let mut text = format!(
            "'{cmd}' from X {x0:.3}: {ended}; then {} at X {x:.3}; said {:?}",
            r.state_text(),
            self.said(sent)
        );
        if r.is("Alarm", None) {
            let (reset, welcome) = self.reset()?;
            let welcome = welcome.map_or("no welcome".into(), |t| {
                format!("the welcome after {}", ms(t))
            });
            let after = self.settle(ANSWER, &mut Vec::new())?;
            let said = self.said(reset);
            text += &format!(
                "; 0x18: {welcome}, then {}; said {said:?}",
                after.state_text()
            );
            if let Some(unlock) = self.unlock()? {
                text += &format!("; {unlock}");
            }
        }
        self.found(text);
        Ok(())
    }

    /// Kills the simulator, sees the link close, starts it again on the same port and in the
    /// same folder, and connects: what comes, the state, and homing's setting.
    ///
    /// The simulator writes a setting to its file just after its `ok`. A kill before then
    /// loses it, or leaves the file broken, and the next start restores the defaults with
    /// `error:7`; a report answered first waits for the write.
    pub fn reconnect(&mut self) -> Step {
        let port = self.sim.as_ref().ok_or("no simulator to kill")?.port;
        self.here()?;
        let killed = self.a.now();
        if let Some(sim) = self.sim.as_mut() {
            sim.kill()?;
        }
        self.a.note("killed the simulator's process");
        self.a.take_until(killed + ANSWER, |_| false);
        let text = match &self.a.closed {
            Some((at, why)) => {
                format!("the link closed {} after the kill: {why}", ms(*at - killed))
            }
            None => "the link didn't close within 5 s of the kill".into(),
        };
        self.found(text);
        let axes = self.a.axes;
        let (sim, started) = launch(&self.rec, 'a', &self.exe, port, &self.work.join("a"))?;
        (self.sim, self.started) = (Some(sim), started);
        self.a = Link::connect('a', local(port), &self.rec, LISTEN)?;
        self.a.axes = axes;
        self.listen('a')?;
        let r = self.here()?;
        let all = self.a.command("$$", ANSWER)?;
        let homing = all
            .iter()
            .find(|l| matches!(l, Line::Setting { number: 22, .. }));
        let homing = homing.map(show).unwrap_or_default();
        self.found(format!(
            "connected again: {}, at {:?}; {homing}",
            r.state_text(),
            r.pos
        ));
        Ok(())
    }

    /// A second client, `b`, on the same simulator while `a` is served, and once `a` closes;
    /// `a` connecting again, with no restart, once `b` closes; and a second simulator, `c`,
    /// beside the first, on a port the system picks.
    pub fn sharing(&mut self) -> Step {
        let port = self.sim.as_ref().ok_or("no simulator to share")?.port;
        let axes = self.a.axes;
        let mut b = Link::connect('b', local(port), &self.rec, Duration::from_secs(2))?;
        b.axes = axes;
        let from = b.now();
        b.take_until(from + HELLO, |_| false);
        let heard = join(b.since(from));
        let report = |l: &Line| matches!(l, Line::Report(_));
        let asked = b.real_time(b'?')?;
        let early = b.take_until(asked + HELLO, report).is_some();
        let ra = Self::state_by(&mut self.a, b'?')?;
        self.found(format!(
            "a second client, b, while a is served: heard {heard:?}; its ? answered within \
             1 s: {early}; a's ? then got {ra:?}"
        ));
        // a connects again, behind b, and then its first connection closes: b is served
        // next, and a once b closes.
        let mut again = Link::connect('a', local(port), &self.rec, Duration::from_secs(2))?;
        again.axes = axes;
        let first = std::mem::replace(&mut self.a, again);
        let closed = self.a.now();
        drop(first);
        let late = if early {
            "already answered".to_string()
        } else {
            match b.take_until(closed + ANSWER, report) {
                Some(_) => {
                    let at = b.log.last().map_or(closed, |(at, _)| *at);
                    format!("answered {} after a closed", ms(at - closed))
                }
                None => "still unanswered 5 s after a closed".into(),
            }
        };
        let since = b.since(closed).filter(|l| !matches!(l, Line::Report(_)));
        let said = join(since);
        let rb = Self::state_by(&mut b, b'?')?;
        drop(b);
        self.found(format!(
            "once a's first connection closed, with a's second behind b: b's ? from before \
             {late}; b said {said:?}; b's ? then got {rb:?}"
        ));
        let from = self.a.now();
        self.a.take_until(from + HELLO, |_| false);
        let heard = join(self.a.since(from));
        let ra = Self::state_by(&mut self.a, b'?')?;
        self.found(format!(
            "once b closed: a's second connection heard {heard:?} in 1 s; its ? got {ra:?}"
        ));
        let second = sim::free_port()?;
        let (mut sim, started) = launch(&self.rec, 'c', &self.exe, second, &self.work.join("c"))?;
        let mut c = Link::connect('c', local(second), &self.rec, LISTEN)?;
        c.note(&format!(
            "connected {} after the start",
            ms(c.now() - started)
        ));
        c.axes = axes;
        let welcome = |l: &Line| matches!(l, Line::Welcome(_));
        let heard = c.take_until(started + BOOT, welcome).is_some();
        let at = c.log.last().map_or(started, |(at, _)| *at);
        let heard = if heard {
            format!("its welcome {} after its start", ms(at - started))
        } else {
            "no welcome".into()
        };
        let (rc, ra) = (
            Self::state_by(&mut c, b'?')?,
            Self::state_by(&mut self.a, b'?')?,
        );
        let ended = sim.ended();
        sim.kill()?;
        c.note("killed the second simulator's process");
        let text = format!(
            "{heard}; its ? got {rc:?}, and a's then {ra:?}; its process had ended: {ended:?}"
        );
        self.found(format!("a second simulator, on port {second}: {text}"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;
    use crate::record::SystemClock;

    /// A probe of the tests' fake, whose `$H`s end at once or home until a reset, as `ends`
    /// says for each in turn, with `$10` as grblHAL's simulator gave it.
    fn fake(ends: &[bool]) -> Probe {
        let rec = Recorder::new(Arc::new(SystemClock::default()));
        let a = crate::fake::start(&rec, ends).unwrap();
        let mut p = Probe::over(rec, a);
        p.settings = Settings::parse(["$10=511", "$22=1", "$23=0", "$27=1.000"]).unwrap();
        p
    }

    #[test]
    fn a_reset_while_homing_waits_for_a_report_and_notes_its_alarm_and_what_a_move_needs() {
        let mut p = fake(&[false]);
        p.reset_homing().unwrap();
        let [reset, moved] = &p.found[..] else {
            panic!("{:?}", p.found)
        };
        let during = "$10=4607: ok; $H from MPos [0.0, 0.0, 0.0]: ";
        assert!(reset.starts_with(during), "{reset}");
        // The pushed report, with no feed, isn't the first moving.
        assert!(
            reset.contains("the first moving at Some([0.0, 0.0, 0.5])"),
            "{reset}"
        );
        let alarmed = ": ALARM:6, the welcome after ";
        assert!(reset.contains(alarmed), "{reset}");
        let after = "; Alarm; at MPos [0.0, 0.0, 1.5]; 5 reports after Alarm: the same; said \
                     \"ALARM:6 | ";
        assert!(reset.contains(after), "{reset}");
        assert!(reset.ends_with("| [MSG:'$H'|'$X' to unlock]\""), "{reset}");
        let mv = "'G53 G1 X-1.000 F250'";
        let refused = format!("a move after it: {mv} error:9 after ");
        let unlocked = format!("; $X: \"[MSG:Caution: Unlocked] | ok\"; {mv} ok after ");
        assert!(
            moved.starts_with(&refused) && moved.contains(&unlocked),
            "{moved}"
        );
        assert!(moved.ends_with("; then Idle, X -1.000"), "{moved}");
        // $10 is put back.
        let sent: Vec<String> = p.rec.entries().iter().map(|e| e.text.clone()).collect();
        assert!(sent.iter().any(|t| t == "$10=511"), "{sent:?}");
    }

    #[test]
    fn a_cycle_that_ends_before_it_is_1_mm_along_is_noted_without_a_reset() {
        let mut p = fake(&[true]);
        p.reset_homing().unwrap();
        let [found] = &p.found[..] else {
            panic!("{:?}", p.found)
        };
        let ended = "none pushed before ok; then 0 reports saying Home, the first moving at \
                     None; the cycle ended before it was 1 mm along, Idle: said \"ok\"";
        assert!(found.ends_with(ended), "{found}");
        let sent = p.rec.entries();
        assert!(!sent.iter().any(|e| e.text == "\\x18"), "{sent:?}");
        assert!(sent.iter().any(|e| e.text == "$10=511"), "{sent:?}");
    }

    #[test]
    fn homing_is_1_mm_along_once_a_moving_report_puts_an_axis_1_mm_on() {
        let at = |texts: &[&str]| {
            let mut homing = Homing::default();
            let mut reports = texts.iter().map(|t| Report::parse(t, 3).unwrap());
            reports.position(|r| homing.along(&r))
        };
        let pushed = "<Home|MPos:0,0,300|FS:0,0>";
        let (start, on) = ("<Home|MPos:0,0,0|FS:78,0>", "<Home|MPos:0,0,1|FS:500,0>");
        // A report pushed at the old position, before the cycle moves, isn't where it began.
        assert_eq!(
            at(&[pushed, start, "<Home|MPos:0,0,0.5|FS:300,0>", on]),
            Some(3)
        );
        assert_eq!(at(&[pushed, pushed]), None);
        // A cycle that ends first.
        assert_eq!(at(&[pushed, "<Alarm|MPos:0,0,300>"]), Some(1));
        assert_eq!(at(&[start, "<Home|MPos:0,-1,0|FS:500,0>"]), Some(1));
    }

    #[test]
    fn a_reports_feed_comes_from_fs_or_f() {
        let feed = |t: &str| feed_of(&Report::parse(t, 3).unwrap());
        assert_eq!(feed("<Run|MPos:0,0,0|FS:250,0>"), 250.0);
        assert_eq!(feed("<Run|MPos:0,0,0|F:120>"), 120.0);
        assert_eq!(feed("<Idle|MPos:0,0,0>"), 0.0);
    }

    #[test]
    fn states_name_each_run_of_one_once() {
        let texts = ["Run", "Run", "Hold:1", "Hold:0", "Hold:0", "Run", "Idle"];
        let report = |(i, s): (usize, &&str)| {
            let r = Report::parse(&format!("<{s}|MPos:{i},0,0>"), 3).unwrap();
            (Duration::from_millis(i as u64), r)
        };
        let seen: Seen = texts.iter().enumerate().map(report).collect();
        assert_eq!(states(&seen), "Run, Hold:1, Hold:0, Run, Idle");
        assert_eq!(
            (last(&seen), states(&[])),
            (Duration::from_millis(6), String::new())
        );
    }

    #[test]
    fn a_motion_is_over_once_a_report_has_shown_it_and_one_says_still() {
        let still_at = |texts: &[&str]| {
            let mut arrival = Arrival::default();
            let mut reports = texts.iter().map(|t| Report::parse(t, 3).unwrap());
            reports.position(|r| arrival.still(&r))
        };
        let (idle, run) = ("<Idle|MPos:0,0,0>", "<Run|MPos:0.5,0,0>");
        // An Idle report from before the motion started isn't its end.
        assert_eq!(still_at(&[idle, run, run, "<Idle|MPos:1,0,0>"]), Some(3));
        // A motion that began and ended between two reports.
        assert_eq!(still_at(&[idle, "<Idle|MPos:1,0,0>"]), Some(1));
        // One a report showed under way before it had moved: a jog cancelled at once.
        assert_eq!(still_at(&[idle, "<Jog|MPos:0,0,0>", idle]), Some(2));
        // One that never began, or ended before the first report: five, unmoved.
        assert_eq!(still_at(&[idle; 6]), Some(4));
        assert_eq!(still_at(&[run, "<Alarm|MPos:0.5,0,0>"]), Some(1));
        assert_eq!(still_at(&[idle, idle, "<Hold:0|MPos:0.2,0,0>"]), None);
    }

    #[test]
    fn a_line_is_shown_as_it_came() {
        let lines = [
            "ok",
            "error:9",
            "ALARM:3",
            "[MSG:Caution: Unlocked]",
            "$110=500.000",
        ];
        for text in lines
            .into_iter()
            .chain([">G54:ok", "GrblHAL 1.1f ['$' or '$HELP' for help]"])
        {
            assert_eq!(show(&parse::line(text, 3).unwrap()), text);
        }
    }
}
