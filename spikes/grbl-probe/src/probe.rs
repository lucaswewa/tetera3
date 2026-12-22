//! The probe's steps, run in order on one simulator. Each notes what it found in the session,
//! and waits for what it waits for: a line, or a report that says so, never a set time, but
//! once: a reset partway through homing comes half a measured cycle in, as grblHAL answers no
//! `?` while it homes. Its deadlines are safety nets, and the times it records are
//! measurements, never asserted.

use crate::link::Link;
use crate::parse::{AxisSettings, BuildInfo, Line, Report, Settings};
use crate::record::Recorder;
use crate::sim::Sim;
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
/// How often to ask for a report while waiting. grbl 1.1 advises 5 a second at most on a
/// serial port; this is TCP, to a simulator.
const PACE: Duration = Duration::from_millis(50);
/// How often while a stop is measured.
const FINE: Duration = Duration::from_millis(10);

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
        Line::Report(r) => format!("<{}|…>", r.state_text()),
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

/// A probe of one simulator, over link `a`.
pub struct Probe {
    /// What it found, a line each, each also noted in the session.
    pub found: Vec<String>,
    /// The link to the simulator.
    pub a: Link,
    /// The simulator's settings, once read.
    pub settings: Settings,
    /// The port for a second simulator, beside the first.
    pub second_port: u16,
    /// Which way X moves away from its home switch, by `$23`: -1 or 1. Motions go that way
    /// first from where the simulator starts, so soft limits, if on, don't refuse them.
    pub away: f64,
    /// How long the homing step's cycle took, from `$H` to the `ok` or `ALARM:N` ending it.
    pub cycle: Option<Duration>,
    rec: Arc<Recorder>,
    exe: PathBuf,
    work: PathBuf,
    /// The simulator, if the probe started it.
    sim: Option<Sim>,
    /// X's settings, grbl's defaults until `$$` is read.
    x: AxisSettings,
}

impl Probe {
    /// Starts `exe` on `port` in `work`'s folder `a`, and connects to it.
    pub fn start(rec: Arc<Recorder>, exe: &Path, work: &Path, port: u16) -> Step<Probe> {
        let sim = Sim::start(exe, port, &work.join("a"))?;
        rec.note(
            'a',
            &format!("started {} -p {port}, process {}", exe.display(), sim.id()),
        );
        let a = Link::connect('a', local(port), &rec, LISTEN)?;
        a.note(&format!("listening {} after the start", ms(a.now())));
        let mut probe = Probe::over(rec, a);
        (probe.exe, probe.work, probe.second_port) = (exe.into(), work.into(), port + 1);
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
            second_port: 0,
            away: -1.0,
            cycle: None,
            rec,
            exe: PathBuf::new(),
            work: PathBuf::new(),
            sim: None,
            x,
        }
    }

    /// Runs every step in order, noting any that stops, and why.
    pub fn run(&mut self) {
        let steps: [Named; 13] = [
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

    /// What comes in the first second after connecting.
    fn listen(&mut self, link: char) -> Step {
        let from = self.a.now();
        let welcome = |l: &Line| matches!(l, Line::Welcome(_));
        let heard = self.a.take_until(from + HELLO, welcome).is_some();
        let (said, took) = (self.said(from), ms(self.a.now() - from));
        let text = if heard {
            format!("the welcome {took} after connecting")
        } else {
            "no welcome".into()
        };
        self.found(format!("{link}, on connecting: {text}; said {said:?}"));
        Ok(())
    }

    /// The welcome: whether it comes on connecting, and after a soft reset while idle.
    pub fn greet(&mut self) -> Step {
        self.listen('a')?;
        let reset = self.a.real_time(0x18)?;
        let heard = self
            .a
            .take_until(reset + ANSWER, |l| matches!(l, Line::Welcome(_)));
        let took = ms(self.a.now() - reset);
        let text = if heard.is_some() {
            format!("the welcome after {took}")
        } else {
            "no welcome".into()
        };
        self.found(format!(
            "0x18 while idle: {text}; said {:?}",
            self.said(reset)
        ));
        Ok(())
    }

    /// `$I` and `$I+`: the build.
    pub fn build(&mut self) -> Step {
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
            self.found(text);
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
                    format!("{name}: {s} steps/mm, {r} mm/min, {c} mm/s², travel {t} mm")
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

    /// Asks for a report every `PACE` until a line ends what was sent, `ok`, `error:N` or
    /// `ALARM:N`, which it gives with when it came, or until `deadline`: then None. Gives
    /// too how many `?` it sent.
    fn over_by(&mut self, deadline: Duration) -> Step<(Option<(Duration, Line)>, usize)> {
        let over = |l: &Line| matches!(l, Line::Ok | Line::Error(_) | Line::Alarm(_));
        let (mut asked, mut end) = (0, None);
        while end.is_none() && self.a.now() < deadline && self.a.closed.is_none() {
            self.a.real_time(b'?')?;
            asked += 1;
            end = self.a.take_until((self.a.now() + PACE).min(deadline), over);
        }
        let at = self.a.log.last().map(|(at, _)| *at);
        Ok((end.zip(at).map(|(line, at)| (at, line)), asked))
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

    /// A 1 mm jog to its end; a long one cancelled by 0x85 once 1 mm along; and a long one
    /// with 0x85 sent at once after it. Each goes away from X's home switch, to a target in
    /// machine coordinates, as the HAL's driver jogs.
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
        let x0 = end.pos[0];
        let sent = self.a.send(&jog(x0 + self.away * long))?;
        let (cancel, mut seen) = (self.a.real_time(0x85)?, Vec::new());
        let ok = self.answered(sent)?;
        let end = self.arrived(within, &mut seen)?;
        let (gap, on) = (ms(cancel - sent), (end.pos[0] - x0).abs());
        self.found(format!(
            "$J= {long} mm, 0x85 {gap} after it: {ok}; {}; {on:.3} mm on",
            states(&seen)
        ));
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
    /// and a hold again, then a soft reset, 0x18, once Hold:0.
    pub fn holds(&mut self) -> Step {
        let within = self.time_for(self.long(), self.feed());
        for (byte, name, way) in [(b'~', "~", self.away), (0x18, "0x18", -self.away)] {
            let (x0, target) = self.start_long(way)?;
            let along = self.moved(x0, within)?;
            let (hold, mut stop) = (self.a.real_time(b'!')?, Vec::new());
            let held = self.wait_for("Hold", Some(0), within, &mut stop)?;
            let (took, on) = (ms(last(&stop) - hold), (held.pos[0] - along.pos[0]).abs());
            let (was, went) = (along.state_text(), states(&stop));
            self.found(format!(
                "! in {was}: {went}; Hold:0 {took} after, {on:.3} mm on"
            ));
            let (sent, mut after) = (self.a.real_time(byte)?, Vec::new());
            let end = self.settle(within, &mut after)?;
            let (took, x, from) = (ms(last(&after) - sent), end.pos[0], held.pos[0]);
            let (went, said) = (states(&after), self.said(sent));
            let to = format!("X {from:.3} to {x:.3}, for {target:.3}");
            self.found(format!(
                "{name} at Hold:0: {went}; still after {took}, {to}; said {said:?}"
            ));
            self.still(&end, &format!("after {name}"))?;
            if end.is("Alarm", None) {
                self.answer("$X")?;
            }
        }
        Ok(())
    }

    /// A soft reset while moving, which grbl 1.1's documentation says alarms; then `$X`.
    pub fn alarm(&mut self) -> Step {
        let within = self.time_for(self.long(), self.feed());
        let (x0, _) = self.start_long(self.away)?;
        let along = self.moved(x0, within)?;
        let (reset, mut after) = (self.a.real_time(0x18)?, Vec::new());
        let end = self.settle(ANSWER, &mut after)?;
        let (was, x, went) = (along.state_text(), along.pos[0], states(&after));
        let said = self.said(reset);
        self.found(format!(
            "0x18 in {was}, X {x:.3}: {went}, X {:.3}; said {said:?}",
            end.pos[0]
        ));
        let unlock = self.a.now();
        self.answer("$X")?;
        let r = self.here()?;
        let said = self.said(unlock);
        self.found(format!(
            "$X: said {said:?}; then {}, X {:.3}",
            r.state_text(),
            r.pos[0]
        ));
        Ok(())
    }

    /// Homing: `$H` as the build's settings have it; if homing is off, again with `$22=1`.
    /// Whether `?` is answered while it homes, and where it ends.
    pub fn homing(&mut self) -> Step {
        let was = self.settings.mask(22)?;
        if was & 1 == 0 {
            let (h, set) = (self.answer("$H")?, self.answer("$22=1")?);
            self.found(format!("$H with $22={was}: {h}; $22=1: {set}"));
        }
        let seek = self.settings.number(25).unwrap_or(500.0);
        let axes = (0..self.a.axes as u16).filter_map(|i| self.settings.axis(i).ok());
        let search: f64 = axes.map(|a| 1.5 * a.travel.max(1.0) / seek * 60.0).sum();
        let sent = self.a.send("$H")?;
        let deadline = sent + Duration::from_secs_f64(search * 2.0 + 10.0);
        let (end, asked) = self.over_by(deadline)?;
        if let Some((at, Line::Ok | Line::Alarm(_))) = &end {
            self.cycle = Some(*at - sent);
        }
        let reports = self.reports_since(sent);
        let (end, took, n) = (
            end.as_ref().map_or("nothing".into(), |(_, l)| show(l)),
            ms(self.a.now() - sent),
            reports.len(),
        );
        self.found(format!(
            "$H: {end} after {took}; {n} reports to {asked} ?: {}",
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
    /// `ALARM:6`: the alarm, the state and position the reports give after it, and whether a
    /// move then needs `$X` or a new `$H`. grblHAL answers no `?` while it homes, so how far
    /// along a cycle is can't be seen: the reset comes once half the homing step's cycle has
    /// passed. If this cycle ends first, it is timed, and tried once more by its time.
    pub fn reset_homing(&mut self) -> Step {
        let mut cycle = self
            .cycle
            .ok_or("no whole homing cycle to time a reset by")?;
        for _ in 0..2 {
            let from = self.here()?;
            let sent = self.a.send("$H")?;
            let Some((at, end)) = self.over_by(sent + cycle / 2)?.0 else {
                return self.after_reset(sent, cycle, &from);
            };
            cycle = at - sent;
            let text = format!(
                "$H ended before the reset: {} after {}",
                show(&end),
                ms(cycle)
            );
            self.found(text);
            if matches!(end, Line::Error(_)) {
                break;
            }
        }
        Ok(())
    }

    /// Resets the homing that `$H`, sent at `sent`, started, and notes what follows; then
    /// tries a move as the stage is, after `$X`, and after a new `$H`, until one is taken.
    fn after_reset(&mut self, sent: Duration, cycle: Duration, from: &Report) -> Step {
        let reset = self.a.real_time(0x18)?;
        // Every reset ends with the welcome, and lines come in order: reports after it were
        // made after the reset, not left over from the `?` sent while it homed.
        let welcome = |l: &Line| matches!(l, Line::Welcome(_));
        self.a.take_until(reset + ANSWER, welcome);
        let mut after = Vec::new();
        let end = self.settle(ANSWER, &mut after)?;
        let unchanged = self.unchanged(&end)?;
        let alarm = self.a.since(reset).find_map(|l| match l {
            Line::Alarm(n) => Some(format!("ALARM:{n}")),
            _ => None,
        });
        let alarm = alarm.unwrap_or_else(|| "no alarm".into());
        let which = if end.get("MPos").is_some() {
            "MPos"
        } else {
            "WPos"
        };
        let (into, said) = (ms(reset - sent), self.said(reset));
        self.found(format!(
            "0x18 {into} into $H, half a cycle of {}: {alarm}; {}; at {which} {:?}, from {:?}; \
             {unchanged}; said {said:?}",
            ms(cycle),
            states(&after),
            end.pos,
            from.pos
        ));
        let (mut taken, text) = self.try_move()?;
        let mut tried = vec![text];
        for unlock in ["$X", "$H"] {
            if taken {
                break;
            }
            let at = self.a.send(unlock)?;
            let within = if unlock == "$H" {
                cycle * 3
            } else {
                Duration::ZERO
            };
            self.over_by(at + within + ANSWER)?;
            tried.push(format!("{unlock}: {:?}", self.said(at)));
            let (ok, text) = self.try_move()?;
            tried.push(text);
            taken = ok;
        }
        self.found(format!("a move after it: {}", tried.join("; ")));
        Ok(())
    }

    /// Kills the simulator, sees the link close, starts it again on the same port and in the
    /// same folder, and connects: what comes, the state, and homing's setting.
    pub fn reconnect(&mut self) -> Step {
        let port = self.sim.as_ref().ok_or("no simulator to kill")?.port;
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
        self.sim = Some(Sim::start(&self.exe, port, &self.work.join("a"))?);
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

    /// A second client on the same simulator, and a second simulator beside the first.
    pub fn sharing(&mut self) -> Step {
        let port = self.sim.as_ref().ok_or("no simulator to share")?.port;
        match Link::connect('b', local(port), &self.rec, Duration::from_secs(2)) {
            Ok(mut b) => {
                let from = b.now();
                b.take_until(from + HELLO, |_| false);
                let heard = join(b.since(from));
                let (rb, ra) = (
                    Self::state_by(&mut b, b'?')?,
                    Self::state_by(&mut self.a, b'?')?,
                );
                drop(b);
                let after = Self::state_by(&mut self.a, b'?')?;
                let text = format!("heard {heard:?}; its ? got {rb:?}, and a's then {ra:?}");
                self.found(format!(
                    "a second client: {text}; once it closed, a's ? got {after:?}"
                ));
            }
            Err(why) => self.found(format!("a second client couldn't connect: {why}")),
        }
        let second = self.second_port;
        let mut sim = Sim::start(&self.exe, second, &self.work.join("c"))?;
        let mut c = Link::connect('c', local(second), &self.rec, LISTEN)?;
        let (rc, ra) = (
            Self::state_by(&mut c, b'?')?,
            Self::state_by(&mut self.a, b'?')?,
        );
        let ended = sim.ended();
        sim.kill()?;
        let text = format!("its ? got {rc:?}, and a's then {ra:?}; its process ended: {ended:?}");
        self.found(format!("a second simulator, on {second}: {text}"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;
    use crate::record::SystemClock;

    /// A probe of the tests' fake, whose `$H`s end at once or home until a reset, as `ends`
    /// says for each in turn.
    fn fake(ends: &[bool]) -> Probe {
        let rec = Recorder::new(Arc::new(SystemClock::default()));
        let a = crate::fake::start(&rec, ends).unwrap();
        Probe::over(rec, a)
    }

    #[test]
    fn a_reset_while_homing_is_noted_with_its_alarm_and_what_a_move_then_needs() {
        let mut p = fake(&[false]);
        p.cycle = Some(Duration::from_millis(20));
        p.reset_homing().unwrap();
        let [reset, moved] = &p.found[..] else {
            panic!("{:?}", p.found)
        };
        let alarmed = "into $H, half a cycle of 20 ms: ALARM:6; Alarm; at MPos [0.0, 0.0, 0.0], \
                       from [0.0, 0.0, 0.0]; 5 reports after Alarm: the same; said \"ALARM:6 | ";
        assert!(
            reset.starts_with("0x18 ") && reset.contains(alarmed),
            "{reset}"
        );
        assert!(reset.ends_with("| [MSG:'$H'|'$X' to unlock]\""), "{reset}");
        let mv = "'G53 G1 X-1.000 F250'";
        let refused = format!("a move after it: {mv} error:9 after ");
        let unlocked = format!("; $X: \"[MSG:Caution: Unlocked] | ok\"; {mv} ok after ");
        assert!(
            moved.starts_with(&refused) && moved.contains(&unlocked),
            "{moved}"
        );
        assert!(moved.ends_with("; then Idle, X -1.000"), "{moved}");
    }

    #[test]
    fn a_cycle_that_ends_before_its_reset_times_the_next() {
        let mut p = fake(&[true, false]);
        p.cycle = Some(Duration::from_secs(60));
        p.reset_homing().unwrap();
        let found = p.found.join("\n");
        assert!(
            found.starts_with("$H ended before the reset: ok after "),
            "{found}"
        );
        assert!(p.found[1].contains(": ALARM:6; Alarm; at MPos "), "{found}");
        // The second try is timed by the first, not by the 60 s it was given.
        assert!(!p.found[1].contains("half a cycle of 60000 ms"), "{found}");
        assert_eq!(p.found.len(), 3, "{found}");
        p.cycle = None;
        assert!(p.reset_homing().is_err());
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
