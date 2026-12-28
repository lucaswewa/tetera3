//! A fake grblHAL controller, for the tests here and P2.07's: it answers what it is sent as
//! grbl 1.1's and grblHAL's documentation says a controller would (`docs/hardware/grblhal.md`,
//! ADR-0026), on a [`Clock`], so a test on a [`ManualClock`](tetera_core::ManualClock)
//! drives it, and no simulator is started.
//!
//! It is no simulator. Each motion sets off from rest and comes to rest at its end, speeding
//! up and slowing at the slowest axis's acceleration, as P0.06 found grblHAL's simulator move
//! a block alone; the planner joins no blocks. A hold or a jog cancel slows it at the same
//! acceleration. Every axis has its own soft limits, from `$130`, once homed; there are no
//! work offsets, no spindle and no probe. What the documentation doesn't say, it guesses:
//! ADR-0026 lists each guess, and what P0.06's session on the simulator settled.
//!
//! Ported from P0.06's spike, `spikes/grbl-probe/src/fake.rs`, which answered over pipes and
//! moved at once.

use crate::link::Port;
use crate::watch::{self, Look, Wakes, lock};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Cancel, Clock, MonoTime};

/// What the fake is, and how it behaves.
#[derive(Debug, Clone, PartialEq)]
pub struct FakeOptions {
    /// Its axes, X first: up to 6.
    pub axes: usize,
    /// The motions its planner holds.
    pub blocks: usize,
    /// The bytes its receive buffer holds.
    pub rx: usize,
    /// What `$I` says the receive buffer holds, if not `rx`: a test breaks a sender's count
    /// with it.
    pub says_rx: Option<usize>,
    /// How long a homing cycle takes.
    pub homing: Duration,
    /// Where homing leaves each axis.
    pub home: Vec<f64>,
    /// Whether it welcomes each connection, as a board reset as its port opens does.
    pub welcome_on_connect: bool,
    /// grblHAL, at compatibility level 0, rather than grbl 1.1: its welcome, `$I+`, 0x87 and
    /// full reports.
    pub extended: bool,
    /// Whether the lines after an error get it too, until an empty line or a `$` command, as
    /// grblHAL does at compatibility level 0.
    pub repeat_errors: bool,
    /// How long a motion planned while it is idle waits before it starts. Meanwhile its
    /// reports say `Idle`, with the motion counted in `Bf`, as P0.06 found that a report
    /// asked for just after a motion's `ok` can come before the motion starts. A `!` holds
    /// it there, and 0x85 cancels a jog there, as the simulator cancelled one sent with its
    /// line. None by default.
    pub start_after: Duration,
}

impl Default for FakeOptions {
    /// grblHAL at level 0, with 3 axes, 35 blocks and 1,024 bytes, homing in 2 s to zero.
    fn default() -> Self {
        Self {
            axes: 3,
            blocks: 35,
            rx: 1024,
            says_rx: None,
            homing: Duration::from_secs(2),
            home: vec![0.0; 3],
            welcome_on_connect: false,
            extended: true,
            repeat_errors: true,
            start_after: Duration::ZERO,
        }
    }
}

impl FakeOptions {
    /// grbl 1.1 rather than grblHAL: its 128-byte buffer and 15 blocks, no `$I+`, no 0x87, and
    /// no repeated errors.
    pub fn grbl() -> Self {
        Self {
            blocks: 15,
            rx: 128,
            extended: false,
            repeat_errors: false,
            ..Self::default()
        }
    }
}

/// How a homing cycle ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Homing {
    /// At the home position, after the cycle's time: `ok`.
    Succeeds,
    /// After the cycle's time, in this alarm, `ALARM:N`, followed by a reset, as grbl's
    /// homing failures are: its welcome, and no answer to `$H`.
    Fails(u16),
    /// Never: it homes until reset.
    Endless,
}

/// The settings it starts with, but each axis's: grbl 1.1's defaults near enough, with
/// homing on and reports giving `MPos` and `Bf`.
const SETTINGS: [(u16, &str); 22] = [
    (0, "10"),
    (1, "25"),
    (2, "0"),
    (3, "0"),
    (4, "0"),
    (5, "0"),
    (6, "0"),
    (10, "3"),
    (11, "0.010"),
    (12, "0.002"),
    (13, "0"),
    (20, "0"),
    (21, "0"),
    (22, "1"),
    (23, "0"),
    (24, "25.000"),
    (25, "500.000"),
    (26, "250"),
    (27, "1.000"),
    (30, "1000"),
    (31, "0"),
    (32, "0"),
];

/// Each axis's settings, from X's: steps a mm, fastest rate in mm/min, acceleration in
/// mm/s², and travel in mm.
const AXIS_SETTINGS: [(u16, &str); 4] = [
    (100, "250.000"),
    (110, "500.000"),
    (120, "10.000"),
    (130, "200.000"),
];

/// The axes' letters, in order.
const AXES: &str = "XYZABC";

/// A fake grblHAL controller on a clock: [`FakeController::connect`] gives a [`Port`] to it.
/// It keeps running across connections, as a controller does; one connection is open at a
/// time.
pub struct FakeController {
    shared: Arc<Shared>,
    stop: Cancel,
    timer: Option<JoinHandle<()>>,
}

struct Shared {
    clock: Arc<dyn Clock>,
    machine: Mutex<Machine>,
    /// A connection's bytes to read, or its end.
    readable: Condvar,
    /// The timer's wake: what it waits for may have changed.
    wakes: Wakes,
}

impl Shared {
    /// The machine, caught up with the clock.
    fn machine(&self) -> MutexGuard<'_, Machine> {
        let mut m = lock(&self.machine);
        let now = self.clock.now();
        m.catch_up(now);
        m
    }

    /// After a change: a reader may have bytes, and the timer a new time.
    fn changed(&self) {
        self.readable.notify_all();
        self.wakes.wake();
    }
}

impl fmt::Debug for FakeController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FakeController").finish_non_exhaustive()
    }
}

impl FakeController {
    /// A fake on `clock`, as `options` describe it, just powered up: in alarm 11 if `$22`
    /// asks for homing at start, as grblHAL's is.
    pub fn new(clock: Arc<dyn Clock>, options: FakeOptions) -> FakeController {
        let machine = Machine::new(options);
        let shared = Arc::new(Shared {
            clock,
            machine: Mutex::new(machine),
            readable: Condvar::new(),
            wakes: Wakes::default(),
        });
        let stop = Cancel::new();
        let timer = {
            let (shared, stop) = (shared.clone(), stop.clone());
            std::thread::Builder::new()
                .name("grbl fake".into())
                .spawn(move || run(&shared, &stop))
                .ok()
        };
        FakeController {
            shared,
            stop,
            timer,
        }
    }

    /// A new connection to it: the one before, if any, is closed, as its reads end.
    pub fn connect(&self) -> Arc<dyn Port> {
        let id = {
            let mut m = self.shared.machine();
            m.connect()
        };
        self.shared.changed();
        Arc::new(FakePort {
            shared: self.shared.clone(),
            id,
        })
    }

    fn with<T>(&self, f: impl FnOnce(&mut Machine) -> T) -> T {
        let value = {
            let mut m = self.shared.machine();
            f(&mut m)
        };
        self.shared.changed();
        value
    }

    /// Closes the connection open, from its end: the reader sees it closed.
    pub fn close(&self) {
        self.with(|m| m.closed = true);
    }

    /// Fails the connection's reads, saying `why`.
    pub fn fail_reads(&self, why: &str) {
        self.with(|m| m.read_fails = Some(why.into()));
    }

    /// Fails its writes, saying `why`, or lets them through again.
    pub fn fail_writes(&self, why: Option<&str>) {
        self.with(|m| m.write_fails = why.map(String::from));
    }

    /// Makes it hang, taking in bytes and acting on none, saying nothing; or lets it go on.
    pub fn silent(&self, silent: bool) {
        self.with(|m| m.silent = silent);
    }

    /// Pushes `text` as a line, as the controller would.
    pub fn push(&self, text: &str) {
        self.with(|m| m.say(text));
    }

    /// Raises alarm `code` now, as a limit switch or the emergency stop would: motion stops
    /// where it is, `ALARM:N`; after alarm 1, 2 or 10, `[MSG:Reset to continue]`, and it
    /// answers only reports until reset.
    pub fn alarm(&self, code: u16) {
        let now = self.shared.clock.now();
        self.with(|m| m.raise(code, now));
    }

    /// Restarts it, as a power cycle would, its connection kept: what it was doing is lost,
    /// and its welcome comes.
    pub fn reboot(&self) {
        let now = self.shared.clock.now();
        self.with(|m| m.reboot(now));
    }

    /// How the next homing cycles end, in order; past them, they succeed.
    pub fn homing(&self, outcomes: &[Homing]) {
        self.with(|m| m.outcomes.extend(outcomes.iter().copied()));
    }

    /// Sets setting `n` to `value`, as `$N=value` would.
    pub fn set(&self, n: u16, value: &str) {
        self.with(|m| m.settings.insert(n, value.into()));
    }

    /// Setting `n`, as `$$` gives it.
    pub fn setting(&self, n: u16) -> Option<String> {
        self.with(|m| m.settings.get(&n).cloned())
    }

    /// Every line it has received, in order, as it came.
    pub fn lines(&self) -> Vec<String> {
        self.with(|m| m.lines.clone())
    }

    /// Every real-time byte it has received, in order.
    pub fn real_time(&self) -> Vec<u8> {
        self.with(|m| m.real_time.clone())
    }

    /// The most bytes its receive buffer has held.
    pub fn most_buffered(&self) -> usize {
        self.with(|m| m.most_buffered)
    }

    /// How many bytes came with its receive buffer full, and were lost.
    pub fn overflowed(&self) -> usize {
        self.with(|m| m.overflowed)
    }

    /// Where it is now, in mm, X first.
    pub fn position(&self) -> Vec<f64> {
        let now = self.shared.clock.now();
        self.with(|m| m.position(now))
    }

    /// Its state as a full report would give it: `Idle`, `Run`, `Hold:1`, `Alarm:2`, ...
    pub fn state(&self) -> String {
        self.with(|m| m.state_text(true))
    }

    /// How many lines it has pushed to the connections it had.
    pub fn pushed(&self) -> u64 {
        self.with(|m| m.pushed)
    }

    /// Whether whoever reads the connection open has read all it was sent and come back for
    /// more, or it is closed: with a reader that hands each line on before it reads again, as
    /// a link's does, that every line has been handled, whatever reads it.
    pub fn all_read(&self) -> bool {
        let m = lock(&self.shared.machine);
        m.out.is_empty() && (m.closed || m.reading.get(&m.conn).is_some_and(|n| *n > 0))
    }

    /// Whether a connection is open.
    pub fn connected(&self) -> bool {
        let m = lock(&self.shared.machine);
        m.conn > 0 && !m.closed
    }

    /// Whether something is due that its timer hasn't done yet: a test lets it settle before
    /// it moves the clock again.
    pub fn due(&self) -> bool {
        let now = self.shared.clock.now();
        let m = lock(&self.shared.machine);
        m.next_event().is_some_and(|t| t <= now)
    }

    /// Whether the connection open has bytes not yet read.
    pub fn unread(&self) -> bool {
        !lock(&self.shared.machine).out.is_empty()
    }

    /// How many connections it has had.
    pub fn connections(&self) -> u64 {
        lock(&self.shared.machine).conn
    }
}

impl Drop for FakeController {
    fn drop(&mut self) {
        self.stop.cancel();
        lock(&self.shared.machine).closed = true;
        self.shared.changed();
        if let Some(timer) = self.timer.take() {
            let _ = timer.join();
        }
    }
}

/// The timer: does what is due at its time, as the clock passes it.
fn run(shared: &Shared, stop: &Cancel) {
    let _ = watch::wait(shared.clock.as_ref(), &shared.wakes, stop, |now| {
        let next = {
            let mut m = lock(&shared.machine);
            m.catch_up(now);
            m.next_event()
        };
        shared.readable.notify_all();
        Look::<()>::Until(next.unwrap_or(MonoTime::MAX))
    });
}

/// A connection to the fake.
struct FakePort {
    shared: Arc<Shared>,
    id: u64,
}

impl Port for FakePort {
    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let mut m = lock(&self.shared.machine);
        loop {
            if m.conn != self.id || m.closed {
                return Ok(0);
            }
            if let Some(why) = &m.read_fails {
                return Err(io::Error::other(why.clone()));
            }
            if !m.out.is_empty() {
                let n = buf.len().min(m.out.len());
                for (b, byte) in buf.iter_mut().zip(m.out.drain(..n)) {
                    *b = byte;
                }
                return Ok(n);
            }
            *m.reading.entry(self.id).or_default() += 1;
            m = self
                .shared
                .readable
                .wait(m)
                .unwrap_or_else(|e| e.into_inner());
            if let Some(n) = m.reading.get_mut(&self.id) {
                *n -= 1;
                if *n == 0 {
                    m.reading.remove(&self.id);
                }
            }
        }
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        {
            let mut m = self.shared.machine();
            if m.conn != self.id || m.closed {
                return Err(io::Error::from(io::ErrorKind::BrokenPipe));
            }
            if let Some(why) = &m.write_fails {
                return Err(io::Error::other(why.clone()));
            }
            let now = self.shared.clock.now();
            m.input(bytes, now);
        }
        self.shared.changed();
        Ok(())
    }

    fn close(&self) {
        {
            let mut m = lock(&self.shared.machine);
            if m.conn == self.id {
                m.closed = true;
            }
        }
        self.shared.changed();
    }

    fn name(&self) -> String {
        "the fake controller".into()
    }
}

/// A motion queued.
#[derive(Debug, Clone)]
struct Block {
    to: Vec<f64>,
    /// In mm/s.
    speed: f64,
    jog: bool,
}

/// The motion running.
#[derive(Debug, Clone)]
struct Motion {
    from: Vec<f64>,
    to: Vec<f64>,
    speed: f64,
    jog: bool,
    /// When it set off from `from`; None while a hold keeps it there.
    started: Option<MonoTime>,
    /// When it began to slow to a stop, and whether for a jog cancel rather than a hold.
    slowing: Option<(MonoTime, bool)>,
}

fn secs(d: Duration) -> f64 {
    d.as_secs_f64()
}

/// `seconds` after `t`; never, if that is past any time a clock gives.
fn after(t: MonoTime, seconds: f64) -> MonoTime {
    Duration::try_from_secs_f64(seconds.max(0.0)).map_or(MonoTime::MAX, |d| t.saturating_add(d))
}

/// A block's run from rest to rest: speeding up at `a` mm/s² to its speed, or as near it as
/// its length lets it, keeping to it, and slowing to a stop at its end.
#[derive(Debug, Clone, Copy)]
struct Profile {
    /// In mm.
    len: f64,
    /// The fastest it goes, in mm/s.
    peak: f64,
    a: f64,
}

impl Profile {
    fn new(len: f64, speed: f64, a: f64) -> Self {
        Self {
            len,
            peak: speed.min((a * len).sqrt()),
            a,
        }
    }

    /// The seconds it takes to speed up, and to slow down.
    fn ramp(&self) -> f64 {
        self.peak / self.a
    }

    /// Its seconds, from rest to rest.
    fn time(&self) -> f64 {
        if self.len <= 0.0 {
            return 0.0;
        }
        let ramp = self.ramp();
        let cruise = (self.len - self.peak * ramp) / self.peak;
        2.0 * ramp + cruise.max(0.0)
    }

    /// How far along it is, `tau` seconds after it set off.
    fn along(&self, tau: f64) -> f64 {
        let (a, v, ramp, total) = (self.a, self.peak, self.ramp(), self.time());
        if tau <= 0.0 {
            0.0
        } else if tau >= total {
            self.len
        } else if tau < ramp {
            a * tau * tau / 2.0
        } else if tau < total - ramp {
            v * ramp / 2.0 + v * (tau - ramp)
        } else {
            let rest = total - tau;
            self.len - a * rest * rest / 2.0
        }
    }

    /// Its speed, `tau` seconds after it set off.
    fn speed(&self, tau: f64) -> f64 {
        let (a, v, ramp, total) = (self.a, self.peak, self.ramp(), self.time());
        if tau <= 0.0 || tau >= total {
            0.0
        } else if tau < ramp {
            a * tau
        } else if tau < total - ramp {
            v
        } else {
            a * (total - tau)
        }
    }
}

fn distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y) * (x - y))
        .sum::<f64>()
        .sqrt()
}

impl Motion {
    fn length(&self) -> f64 {
        distance(&self.from, &self.to)
    }

    fn profile(&self, a: f64) -> Profile {
        Profile::new(self.length(), self.speed, a)
    }

    /// How far along, and how fast, it was when it began to slow, if it has.
    fn slowed_from(&self, a: f64) -> Option<(MonoTime, f64, f64)> {
        let (started, (at, _)) = (self.started?, self.slowing?);
        let (p, tau) = (self.profile(a), secs(at.saturating_since(started)));
        Some((at, p.along(tau), p.speed(tau)))
    }

    /// How far along it is at `t`, at `a` mm/s².
    fn along(&self, t: MonoTime, a: f64) -> f64 {
        let Some(started) = self.started else {
            return 0.0;
        };
        let p = self.profile(a);
        match self.slowed_from(a) {
            None => p.along(secs(t.saturating_since(started))),
            Some((at, s0, v0)) => {
                let tau = secs(t.saturating_since(at)).min(v0 / a);
                (s0 + v0 * tau - a * tau * tau / 2.0).min(p.len)
            }
        }
    }

    /// When it ends, or stops slowing; None while a hold keeps it.
    fn end(&self, a: f64) -> Option<MonoTime> {
        let started = self.started?;
        let p = self.profile(a);
        match self.slowed_from(a) {
            None => Some(after(started, p.time())),
            Some((at, s0, v0)) => {
                // It stops within the distance it takes to slow, or reaches its end first,
                // as it does when it was slowing to its end already.
                let rest = p.len - s0;
                let tau = if rest < v0 * v0 / (2.0 * a) {
                    (v0 - (v0 * v0 - 2.0 * a * rest).max(0.0).sqrt()) / a
                } else {
                    v0 / a
                };
                Some(after(at, tau))
            }
        }
    }

    fn at(&self, t: MonoTime, a: f64) -> Vec<f64> {
        let len = self.length();
        if len == 0.0 {
            return self.to.clone();
        }
        let k = self.along(t, a) / len;
        self.from
            .iter()
            .zip(&self.to)
            .map(|(f, to)| f + (to - f) * k)
            .collect()
    }

    /// Its speed at `t`, in mm/s.
    fn speed_at(&self, t: MonoTime, a: f64) -> f64 {
        let Some(started) = self.started else {
            return 0.0;
        };
        match self.slowed_from(a) {
            None => self.profile(a).speed(secs(t.saturating_since(started))),
            Some((at, _, v0)) => (v0 - a * secs(t.saturating_since(at))).max(0.0),
        }
    }
}

/// What the fake is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Idle,
    /// Running motions: `Run`, or `Jog`.
    Cycle,
    /// A feed hold: `Hold:1` while the motion slows, `Hold:0` once stopped.
    Hold,
    Alarm(u16),
    /// Homing, until a time, or until reset.
    Home(Option<MonoTime>, Homing),
}

/// What a line comes to.
enum Step {
    /// Taken from the buffer, with what it answers now: nothing, if its answer comes later.
    Taken(Vec<String>),
    /// Left in the buffer, until the planner has room.
    Wait,
}

fn answer(text: &str) -> Step {
    Step::Taken(vec![text.into()])
}

/// The modal state of G-code that the fake keeps.
#[derive(Debug, Clone, Copy)]
struct Modal {
    rapid: bool,
    absolute: bool,
    inches: bool,
    /// In mm/min.
    feed: Option<f64>,
}

impl Default for Modal {
    fn default() -> Self {
        Self {
            rapid: true,
            absolute: true,
            inches: false,
            feed: None,
        }
    }
}

struct Machine {
    options: FakeOptions,
    settings: BTreeMap<u16, String>,
    conn: u64,
    out: VecDeque<u8>,
    closed: bool,
    read_fails: Option<String>,
    write_fails: Option<String>,
    silent: bool,
    pushed: u64,
    /// The reads waiting for bytes, by their connection.
    reading: BTreeMap<u64, usize>,
    /// When the motion planned while it was idle starts, if one waits to.
    starting: Option<MonoTime>,
    /// Whole lines waiting to be acted on, and the line coming in.
    waiting: VecDeque<String>,
    partial: Vec<u8>,
    /// Whether the last byte was a carriage return, so a newline after it ends nothing.
    after_cr: bool,
    buffered: usize,
    most_buffered: usize,
    overflowed: usize,
    lines: Vec<String>,
    real_time: Vec<u8>,
    mode: Mode,
    /// Where it is, while no motion runs; where the motion running set off from.
    pos: Vec<f64>,
    motion: Option<Motion>,
    queue: VecDeque<Block>,
    modal: Modal,
    /// The error the lines after it get, at compatibility level 0.
    error: Option<u16>,
    /// A dwell's seconds, and when it ends once the motions before it have.
    dwell: Option<(f64, Option<MonoTime>)>,
    /// After alarm 1, 2 or 10: only reports are answered until reset.
    critical: bool,
    reports: u64,
    homed: bool,
    outcomes: VecDeque<Homing>,
}

impl Machine {
    fn new(options: FakeOptions) -> Self {
        let mut settings: BTreeMap<u16, String> = SETTINGS
            .iter()
            .map(|(n, v)| (*n, (*v).to_string()))
            .collect();
        for i in 0..options.axes {
            let i = u16::try_from(i).unwrap_or(0);
            for (base, value) in AXIS_SETTINGS {
                settings.insert(base + i, value.into());
            }
        }
        let axes = options.axes;
        let mut m = Self {
            options,
            settings,
            conn: 0,
            out: VecDeque::new(),
            closed: true,
            read_fails: None,
            write_fails: None,
            silent: false,
            pushed: 0,
            reading: BTreeMap::new(),
            starting: None,
            waiting: VecDeque::new(),
            partial: Vec::new(),
            after_cr: false,
            buffered: 0,
            most_buffered: 0,
            overflowed: 0,
            lines: Vec::new(),
            real_time: Vec::new(),
            mode: Mode::Idle,
            pos: vec![0.0; axes],
            motion: None,
            queue: VecDeque::new(),
            modal: Modal::default(),
            error: None,
            dwell: None,
            critical: false,
            reports: 0,
            homed: false,
            outcomes: VecDeque::new(),
        };
        if m.homing_at_start() {
            m.mode = Mode::Alarm(11);
        }
        m
    }

    fn number(&self, n: u16) -> f64 {
        let value = self.settings.get(&n).and_then(|v| v.parse().ok());
        value.unwrap_or(0.0)
    }

    fn mask(&self, n: u16) -> u32 {
        self.number(n) as u32
    }

    fn homing_enabled(&self) -> bool {
        self.mask(22) & 1 != 0
    }

    /// grblHAL's `$22` bit 2: homing must come first after a start.
    fn homing_at_start(&self) -> bool {
        self.mask(22) & 0b101 == 0b101
    }

    /// The slowest axis's acceleration, in mm/s².
    fn acceleration(&self) -> f64 {
        let each = (0..self.options.axes).map(|i| self.number(120 + i as u16));
        each.fold(f64::INFINITY, f64::min).max(1e-6)
    }

    fn welcome(&self) -> &'static str {
        if self.options.extended {
            "GrblHAL 1.1f ['$' or '$HELP' for help]"
        } else {
            "Grbl 1.1h ['$' for help]"
        }
    }

    fn connect(&mut self) -> u64 {
        self.conn += 1;
        self.out.clear();
        self.closed = false;
        self.read_fails = None;
        self.partial.clear();
        self.after_cr = false;
        if self.options.welcome_on_connect {
            let welcome = self.welcome();
            self.say(welcome);
        }
        self.conn
    }

    /// A line to the connection open.
    fn say(&mut self, text: &str) {
        if self.closed || self.silent {
            return;
        }
        self.out.extend(text.as_bytes());
        self.out.extend(b"\r\n");
        self.pushed += 1;
    }

    fn position(&self, now: MonoTime) -> Vec<f64> {
        match &self.motion {
            Some(m) => m.at(now, self.acceleration()),
            None => self.pos.clone(),
        }
    }

    fn jogging(&self) -> bool {
        self.mode == Mode::Cycle && self.motion.as_ref().is_some_and(|m| m.jog)
    }

    /// Whether a jog waits to start, planned while it was idle.
    fn jog_waiting(&self) -> bool {
        self.starting.is_some() && self.queue.front().is_some_and(|b| b.jog)
    }

    fn state_text(&self, full: bool) -> String {
        match self.mode {
            Mode::Idle => "Idle".into(),
            Mode::Cycle if self.jogging() => "Jog".into(),
            Mode::Cycle => "Run".into(),
            Mode::Hold => {
                let slowing = self.motion.as_ref().is_some_and(|m| m.slowing.is_some());
                if slowing { "Hold:1" } else { "Hold:0" }.into()
            }
            Mode::Alarm(code) if full => format!("Alarm:{code}"),
            Mode::Alarm(_) => "Alarm".into(),
            Mode::Home(..) => "Home".into(),
        }
    }

    fn report(&mut self, now: MonoTime, full: bool) -> String {
        self.reports += 1;
        let show = |p: &[f64]| {
            let each: Vec<String> = p.iter().map(|x| format!("{x:.3}")).collect();
            each.join(",")
        };
        let mask = self.mask(10);
        let pos = show(&self.position(now));
        let which = if mask & 1 != 0 { "MPos" } else { "WPos" };
        let mut fields = vec![self.state_text(full), format!("{which}:{pos}")];
        if mask & 2 != 0 {
            let used = self.queue.len() + usize::from(self.motion.is_some());
            let blocks = self.options.blocks.saturating_sub(used);
            let bytes = self.options.rx.saturating_sub(self.buffered);
            fields.push(format!("Bf:{blocks},{bytes}"));
        }
        let speed = self
            .motion
            .as_ref()
            .filter(|_| matches!(self.mode, Mode::Cycle | Mode::Hold))
            .map_or(0.0, |m| m.speed_at(now, self.acceleration()));
        fields.push(format!("FS:{:.0},0", speed * 60.0));
        if full || self.reports % 10 == 1 {
            fields.push(format!("WCO:{}", show(&vec![0.0; self.options.axes])));
            fields.push("Ov:100,100,100".into());
        }
        if full {
            if self.homing_enabled() {
                fields.push(format!("H:{}", u8::from(self.homed)));
            }
            fields.push("WCS:G54".into());
            fields.push("FW:grblHAL".into());
        }
        format!("<{}>", fields.join("|"))
    }

    /// The next thing due on the clock: a motion's end, homing's, or a dwell's.
    fn next_event(&self) -> Option<MonoTime> {
        let motion = self
            .motion
            .as_ref()
            .and_then(|m| m.end(self.acceleration()));
        let home = match self.mode {
            Mode::Home(until, _) => until,
            _ => None,
        };
        let dwell = self.dwell.and_then(|(_, until)| until);
        [motion, home, dwell, self.starting]
            .into_iter()
            .flatten()
            .min()
    }

    /// Does what is due by `now`, in order, acting on the lines each lets through.
    fn catch_up(&mut self, now: MonoTime) {
        if self.silent {
            return;
        }
        while let Some(t) = self.next_event()
            && t <= now
        {
            self.happen(t);
            self.act(t);
        }
        self.act(now);
    }

    /// The first thing due at `t`.
    fn happen(&mut self, t: MonoTime) {
        if self.starting == Some(t) {
            self.starting = None;
            if self.mode == Mode::Idle {
                self.start_next(t);
            }
            return;
        }
        let a = self.acceleration();
        let ends = self.motion.as_ref().and_then(|m| m.end(a));
        if ends == Some(t)
            && let Some(m) = self.motion.take()
        {
            match m.slowing {
                None => {
                    self.pos = m.to.clone();
                    self.start_next(t);
                }
                Some((_, true)) => {
                    self.pos = m.at(t, a);
                    self.queue.clear();
                    self.mode = Mode::Idle;
                }
                Some((_, false)) => {
                    let stop = m.at(t, a);
                    self.pos = stop.clone();
                    if distance(&stop, &m.to) > 1e-9 {
                        self.motion = Some(Motion {
                            from: stop,
                            started: None,
                            slowing: None,
                            ..m
                        });
                    }
                }
            }
            if self.motion.is_none()
                && self.queue.is_empty()
                && let Some((seconds, None)) = self.dwell
            {
                self.dwell = Some((seconds, Some(after(t, seconds))));
            }
            return;
        }
        if let Mode::Home(Some(until), outcome) = self.mode
            && until == t
        {
            match outcome {
                Homing::Fails(code) => {
                    self.say(&format!("ALARM:{code}"));
                    self.restart();
                    self.mode = Mode::Alarm(code);
                    let welcome = self.welcome();
                    self.say(welcome);
                    self.say("[MSG:'$H'|'$X' to unlock]");
                }
                Homing::Succeeds | Homing::Endless => {
                    self.pos = self.options.home.clone();
                    self.pos.resize(self.options.axes, 0.0);
                    self.homed = true;
                    self.mode = Mode::Idle;
                    self.say("ok");
                }
            }
            return;
        }
        if let Some((_, Some(until))) = self.dwell
            && until == t
        {
            self.dwell = None;
            self.say("ok");
        }
    }

    /// Starts the next motion queued at `t`, or goes idle if none is.
    fn start_next(&mut self, t: MonoTime) {
        match self.queue.pop_front() {
            Some(b) => {
                self.motion = Some(Motion {
                    from: self.pos.clone(),
                    to: b.to,
                    speed: b.speed,
                    jog: b.jog,
                    started: Some(t),
                    slowing: None,
                });
                if self.mode != Mode::Hold {
                    self.mode = Mode::Cycle;
                }
            }
            None => {
                if self.mode == Mode::Cycle {
                    self.mode = Mode::Idle;
                }
            }
        }
    }

    /// Stops where it is at `now`, the motions queued dropped.
    fn freeze(&mut self, now: MonoTime) {
        self.pos = self.position(now);
        self.motion = None;
        self.queue.clear();
        self.starting = None;
    }

    /// Forgets what it was doing, as a reset does: its buffer, its motions, its modes.
    fn restart(&mut self) {
        self.motion = None;
        self.queue.clear();
        self.starting = None;
        self.waiting.clear();
        self.partial.clear();
        self.buffered = 0;
        self.dwell = None;
        self.error = None;
        self.modal = Modal::default();
        self.critical = false;
    }

    /// Bytes from the connection.
    fn input(&mut self, bytes: &[u8], now: MonoTime) {
        if self.silent {
            return;
        }
        for &b in bytes {
            let in_command = self.partial.first() == Some(&b'$');
            let printable_rt = matches!(b, b'?' | b'!' | b'~') && !in_command;
            if printable_rt || b >= 0x80 || b == 0x18 {
                self.real_time.push(b);
                self.real_time_byte(b, now);
                continue;
            }
            if b == b'\n' && std::mem::take(&mut self.after_cr) {
                continue;
            }
            self.after_cr = b == b'\r';
            if self.buffered >= self.options.rx {
                self.overflowed += 1;
                continue;
            }
            self.buffered += 1;
            self.most_buffered = self.most_buffered.max(self.buffered);
            if b == b'\n' || b == b'\r' {
                let line = String::from_utf8_lossy(&std::mem::take(&mut self.partial)).into_owned();
                self.lines.push(line.clone());
                self.waiting.push_back(line);
                self.act(now);
            } else {
                self.partial.push(b);
            }
        }
    }

    /// Acts on the lines waiting, in order, while it can.
    fn act(&mut self, now: MonoTime) {
        while !self.critical
            && self.dwell.is_none()
            && !matches!(self.mode, Mode::Home(..))
            && let Some(line) = self.waiting.front().cloned()
        {
            match self.line(&line, now) {
                Step::Wait => return,
                Step::Taken(answers) => {
                    self.waiting.pop_front();
                    self.buffered = self.buffered.saturating_sub(line.len() + 1);
                    for a in answers {
                        if self.options.repeat_errors
                            && let Some(n) = a.strip_prefix("error:")
                        {
                            self.error = n.parse().ok();
                        }
                        self.say(&a);
                    }
                }
            }
        }
    }

    fn real_time_byte(&mut self, b: u8, now: MonoTime) {
        match b {
            b'?' | 0x80 => {
                if self.answers_reports() {
                    let r = self.report(now, false);
                    self.say(&r);
                }
            }
            0x87 if self.options.extended => {
                if self.answers_reports() {
                    let r = self.report(now, true);
                    self.say(&r);
                }
            }
            b'!' | 0x82 => {
                if self.jogging() || self.jog_waiting() {
                    self.cancel_jog(now);
                } else if self.starting.take().is_some() {
                    // Held before it starts: `Hold:0`, the motion still queued.
                    self.mode = Mode::Hold;
                } else if self.mode == Mode::Cycle
                    && let Some(m) = &mut self.motion
                {
                    m.slowing = Some((now, false));
                    self.mode = Mode::Hold;
                }
            }
            b'~' | 0x81 => {
                let stopped = self.motion.as_ref().is_none_or(|m| m.slowing.is_none());
                if self.mode == Mode::Hold && stopped {
                    self.mode = Mode::Cycle;
                    match &mut self.motion {
                        Some(m) => m.started = Some(now),
                        None => self.start_next(now),
                    }
                }
            }
            0x85 => {
                if self.jogging() || self.jog_waiting() {
                    self.cancel_jog(now);
                }
            }
            0x18 => self.reset(now),
            _ => {}
        }
    }

    /// Whether it answers a `?` now: not while it homes, as grblHAL's simulator didn't, unless
    /// `$10`'s bit 12 asks for reports then. One asked meanwhile is never answered.
    fn answers_reports(&self) -> bool {
        !matches!(self.mode, Mode::Home(..)) || self.mask(10) & (1 << 12) != 0
    }

    fn cancel_jog(&mut self, now: MonoTime) {
        self.queue.clear();
        self.starting = None;
        if let Some(m) = &mut self.motion
            && m.slowing.is_none()
        {
            m.slowing = Some((now, true));
        }
    }

    /// A soft reset: an alarm if it was moving or homing; its welcome; and, in alarm, how to
    /// unlock it. grblHAL's simulator alarmed at no reset in a hold, slowing or stopped, so
    /// grblHAL's flavour doesn't; grbl 1.1's wiki has one in `Hold:1` alarm, and grbl 1.1's
    /// flavour keeps that, a guess.
    fn reset(&mut self, now: MonoTime) {
        let slowing = self.motion.as_ref().is_some_and(|m| m.slowing.is_some());
        let alarm = match self.mode {
            Mode::Cycle => Some(3),
            Mode::Hold if slowing && !self.options.extended => Some(3),
            Mode::Home(..) => Some(6),
            _ => None,
        };
        let was = match self.mode {
            Mode::Alarm(code) => Some(code),
            _ => None,
        };
        self.freeze(now);
        self.restart();
        if let Some(code) = alarm {
            self.say(&format!("ALARM:{code}"));
        }
        self.mode = match alarm.or(was) {
            Some(code) => Mode::Alarm(code),
            None => Mode::Idle,
        };
        let welcome = self.welcome();
        self.say(welcome);
        if matches!(self.mode, Mode::Alarm(_)) {
            self.say("[MSG:'$H'|'$X' to unlock]");
        }
    }

    fn raise(&mut self, code: u16, now: MonoTime) {
        self.freeze(now);
        self.dwell = None;
        self.mode = Mode::Alarm(code);
        self.say(&format!("ALARM:{code}"));
        if crate::codes::needs_reset(code) {
            self.critical = true;
            self.say("[MSG:Reset to continue]");
        }
    }

    fn reboot(&mut self, now: MonoTime) {
        self.freeze(now);
        self.restart();
        self.homed = false;
        self.mode = Mode::Idle;
        let welcome = self.welcome();
        self.say(welcome);
        if self.homing_at_start() {
            self.mode = Mode::Alarm(11);
            self.say("ALARM:11");
        }
    }

    /// What a line comes to, at `now`.
    fn line(&mut self, text: &str, now: MonoTime) -> Step {
        let upper = text.trim().to_ascii_uppercase();
        if upper.is_empty() {
            self.error = None;
            return answer("ok");
        }
        if upper.starts_with('$') {
            self.error = None;
            return self.command(&upper, now);
        }
        if let Some(code) = self.error {
            return answer(&format!("error:{code}"));
        }
        self.gcode(&upper, now)
    }

    /// A `$` command.
    fn command(&mut self, text: &str, now: MonoTime) -> Step {
        let still = matches!(self.mode, Mode::Idle | Mode::Alarm(_));
        match text {
            "$$" => {
                let mut lines: Vec<String> = self
                    .settings
                    .iter()
                    .map(|(n, v)| format!("${n}={v}"))
                    .collect();
                lines.push("ok".into());
                Step::Taken(lines)
            }
            "$I" => Step::Taken(self.build(false)),
            "$I+" if self.options.extended => Step::Taken(self.build(true)),
            "$G" => {
                let m = self.modal;
                let motion = if m.rapid { "G0" } else { "G1" };
                let units = if m.inches { "G20" } else { "G21" };
                let distance = if m.absolute { "G90" } else { "G91" };
                let feed = m.feed.unwrap_or(0.0);
                Step::Taken(vec![
                    format!("[GC:{motion} G54 G17 {units} {distance} G94 M5 M9 T0 F{feed:.0} S0]"),
                    "ok".into(),
                ])
            }
            "$X" => {
                if matches!(self.mode, Mode::Alarm(_)) {
                    self.mode = Mode::Idle;
                    return Step::Taken(vec!["[MSG:Caution: Unlocked]".into(), "ok".into()]);
                }
                answer("ok")
            }
            _ if text.starts_with("$J=") => self.jog(&text[3..], now),
            _ if crate::controller::is_homing(text) => {
                if !self.homing_enabled() {
                    return answer("error:5");
                }
                if !still {
                    return answer("error:8");
                }
                let outcome = self.outcomes.pop_front().unwrap_or(Homing::Succeeds);
                let until = match outcome {
                    Homing::Endless => None,
                    _ => Some(now.saturating_add(self.options.homing)),
                };
                // A report saying `Home` is pushed as a cycle starts from `Idle`, as the
                // simulator's was, and from `Alarm` none.
                let pushed = self.mode == Mode::Idle;
                self.mode = Mode::Home(until, outcome);
                let r = self.report(now, false);
                Step::Taken(if pushed { vec![r] } else { Vec::new() })
            }
            _ => {
                let set = text[1..]
                    .split_once('=')
                    .and_then(|(n, v)| Some((n.parse::<u16>().ok()?, v)));
                let Some((n, value)) = set else {
                    return answer("error:3");
                };
                if !still {
                    return answer("error:8");
                }
                if !self.settings.contains_key(&n) {
                    return answer("error:3");
                }
                if value.parse::<f64>().is_err() {
                    return answer("error:2");
                }
                self.settings.insert(n, value.into());
                answer("ok")
            }
        }
    }

    /// `$I`'s lines, or `$I+`'s, with `ok`.
    fn build(&self, plus: bool) -> Vec<String> {
        let o = &self.options;
        let rx = o.says_rx.unwrap_or(o.rx);
        let mut lines = if o.extended {
            let axes: String = AXES.chars().take(o.axes).collect();
            vec![
                "[VER:1.1f.20261215:]".to_string(),
                format!("[OPT:VNMSL,{},{rx},{},0]", o.blocks, o.axes),
                format!("[AXS:{}:{axes}]", o.axes),
                "[NEWOPT:ENUMS,RT+,HOME,SED]".into(),
                "[FIRMWARE:grblHAL]".into(),
                "[DRIVER:tetera-grbl's fake]".into(),
            ]
        } else {
            vec![
                "[VER:1.1h.20190825:]".to_string(),
                format!("[OPT:VL,{},{rx}]", o.blocks),
            ]
        };
        if plus {
            lines.push("[PLUGIN:none]".into());
        }
        lines.push("ok".into());
        lines
    }

    /// The axis lettered `letter`, if it has one.
    fn axis(&self, letter: char) -> Option<usize> {
        AXES.chars()
            .take(self.options.axes)
            .position(|c| c == letter)
    }

    /// Where the motions queued end.
    fn planned_end(&self) -> Vec<f64> {
        if let Some(b) = self.queue.back() {
            return b.to.clone();
        }
        match &self.motion {
            Some(m) => m.to.clone(),
            None => self.pos.clone(),
        }
    }

    /// Whether soft limits act: `$20`'s bit 0, once homed, as the simulator's acted on
    /// nothing before an axis was homed.
    fn soft_limits(&self) -> bool {
        self.mask(20) & 1 != 0 && self.homed
    }

    /// Whether `target` is within every axis's soft limits: from its home switch, at 0, along
    /// its travel, `$130` on, away from the switch, by `$23`.
    fn within_limits(&self, target: &[f64]) -> bool {
        let dirs = self.mask(23);
        target.iter().enumerate().all(|(i, &x)| {
            let travel = self.number(130 + i as u16);
            let (low, high) = if dirs & (1 << i) != 0 {
                (0.0, travel)
            } else {
                (-travel, 0.0)
            };
            x >= low - 1e-9 && x <= high + 1e-9
        })
    }

    /// The fastest a motion from `from` to `to` may go, in mm/min: the slowest axis it moves
    /// along, at its `$110` on.
    fn rapid(&self, from: &[f64], to: &[f64]) -> f64 {
        let moved = from
            .iter()
            .zip(to)
            .enumerate()
            .filter(|(_, (f, t))| (*f - *t).abs() > 1e-12);
        let rates = moved.map(|(i, _)| self.number(110 + i as u16));
        rates.fold(f64::INFINITY, f64::min)
    }

    fn planner_full(&self) -> bool {
        self.queue.len() + usize::from(self.motion.is_some()) >= self.options.blocks
    }

    fn plan(&mut self, block: Block, now: MonoTime) {
        let idle = self.mode == Mode::Idle && self.motion.is_none() && self.starting.is_none();
        self.queue.push_back(block);
        if idle {
            let wait = self.options.start_after;
            if wait.is_zero() {
                self.start_next(now);
            } else {
                self.starting = Some(now.saturating_add(wait));
            }
        }
    }

    /// A jog, `$J=` and what follows it.
    fn jog(&mut self, body: &str, now: MonoTime) -> Step {
        if !(self.mode == Mode::Idle || self.jogging()) {
            return answer("error:8");
        }
        if self.planner_full() {
            return Step::Wait;
        }
        let Ok(words) = words(body) else {
            return answer("error:16");
        };
        let (mut absolute, mut machine, mut inches) =
            (self.modal.absolute, false, self.modal.inches);
        let (mut feed, mut axes) = (None, vec![None; self.options.axes]);
        for (letter, value) in words {
            match letter {
                'G' if value == 20.0 => inches = true,
                'G' if value == 21.0 => inches = false,
                'G' if value == 53.0 => machine = true,
                'G' if value == 90.0 => absolute = true,
                'G' if value == 91.0 => absolute = false,
                'F' => feed = Some(value),
                _ => match self.axis(letter) {
                    Some(i) => axes[i] = Some(value),
                    None => return answer("error:16"),
                },
            }
        }
        let Some(feed) = feed else {
            return answer("error:16");
        };
        let scale = if inches { 25.4 } else { 1.0 };
        let base = self.planned_end();
        let target = self.target(&base, &axes, absolute || machine, scale);
        if self.soft_limits() && !self.within_limits(&target) {
            return answer("error:15");
        }
        if distance(&base, &target) > 0.0 {
            let rate = (feed * scale).min(self.rapid(&base, &target));
            let block = Block {
                to: target,
                speed: rate / 60.0,
                jog: true,
            };
            self.plan(block, now);
        }
        answer("ok")
    }

    fn target(&self, base: &[f64], axes: &[Option<f64>], absolute: bool, scale: f64) -> Vec<f64> {
        base.iter()
            .zip(axes)
            .map(|(b, a)| match a {
                None => *b,
                Some(v) if absolute => v * scale,
                Some(v) => b + v * scale,
            })
            .collect()
    }

    /// A line of G-code.
    fn gcode(&mut self, text: &str, now: MonoTime) -> Step {
        if matches!(self.mode, Mode::Alarm(_)) || self.jogging() {
            return answer("error:9");
        }
        if self.planner_full() {
            return Step::Wait;
        }
        let words = match words(text) {
            Ok(words) => words,
            Err(code) => return answer(&format!("error:{code}")),
        };
        let mut modal = self.modal;
        let (mut machine, mut dwell, mut g4) = (false, None, false);
        let (mut feed, mut axes) = (None, vec![None; self.options.axes]);
        for (letter, value) in words {
            match letter {
                'G' if value == 0.0 => modal.rapid = true,
                'G' if value == 1.0 => modal.rapid = false,
                'G' if value == 4.0 => g4 = true,
                'G' if value == 20.0 => modal.inches = true,
                'G' if value == 21.0 => modal.inches = false,
                'G' if value == 53.0 => machine = true,
                'G' if value == 90.0 => modal.absolute = true,
                'G' if value == 91.0 => modal.absolute = false,
                'F' => feed = Some(value),
                'P' => dwell = Some(value),
                'N' => {}
                _ => match self.axis(letter) {
                    Some(i) => axes[i] = Some(value),
                    None => return answer("error:20"),
                },
            }
        }
        let scale = if modal.inches { 25.4 } else { 1.0 };
        if let Some(f) = feed {
            modal.feed = Some(f * scale);
        }
        // A line's modes stay only if it is taken.
        if g4 {
            let Some(seconds) = dwell.filter(|p| *p >= 0.0) else {
                return answer("error:20");
            };
            self.modal = modal;
            let until =
                (self.motion.is_none() && self.queue.is_empty()).then(|| after(now, seconds));
            self.dwell = Some((seconds, until));
            return Step::Taken(Vec::new());
        }
        if axes.iter().all(Option::is_none) {
            self.modal = modal;
            return answer("ok");
        }
        let base = self.planned_end();
        let target = self.target(&base, &axes, modal.absolute || machine, scale);
        let fastest = self.rapid(&base, &target);
        let rate = if modal.rapid {
            fastest
        } else {
            let Some(f) = modal.feed else {
                return answer("error:22");
            };
            f.min(fastest)
        };
        self.modal = modal;
        if self.soft_limits() && !self.within_limits(&target) {
            // A target past the soft limits holds the feed and alarms, the position kept, as
            // a limit's alarm: the line gets no answer before a reset.
            self.raise(2, now);
            return Step::Taken(Vec::new());
        }
        if distance(&base, &target) > 0.0 {
            let block = Block {
                to: target,
                speed: rate / 60.0,
                jog: false,
            };
            self.plan(block, now);
        }
        answer("ok")
    }
}

/// A line's words: a letter and a number each, spaces and comments left out. An error's
/// number if it isn't: 1 a letter missing, 2 a number missing or malformed.
fn words(text: &str) -> Result<Vec<(char, f64)>, u16> {
    let mut clean = String::new();
    let mut comment = false;
    for c in text.chars() {
        match c {
            '(' => comment = true,
            ')' => comment = false,
            ';' => break,
            _ if comment || c.is_whitespace() => {}
            _ => clean.push(c.to_ascii_uppercase()),
        }
    }
    let chars: Vec<char> = clean.chars().collect();
    let (mut words, mut i) = (Vec::new(), 0);
    while i < chars.len() {
        let letter = chars[i];
        if !letter.is_ascii_alphabetic() {
            return Err(1);
        }
        i += 1;
        let start = i;
        while i < chars.len() && (chars[i].is_ascii_digit() || matches!(chars[i], '.' | '-' | '+'))
        {
            i += 1;
        }
        let number: String = chars[start..i].iter().collect();
        let value = number.parse::<f64>().map_err(|_| 2u16)?;
        words.push((letter, value));
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_reads_as_its_words() {
        assert_eq!(
            words("g53 G1 x-1.5 (to the left) Y2 F600 ; done"),
            Ok(vec![
                ('G', 53.0),
                ('G', 1.0),
                ('X', -1.5),
                ('Y', 2.0),
                ('F', 600.0)
            ])
        );
        assert_eq!(words("1X"), Err(1));
        assert_eq!(words("X"), Err(2));
        assert_eq!(words("X1.2.3"), Err(2));
    }

    fn at(s: f64) -> MonoTime {
        MonoTime::from_duration(Duration::from_secs_f64(s))
    }

    #[test]
    fn a_motion_speeds_up_keeps_its_speed_and_slows_to_its_end() {
        // 10 mm at 5 mm/s and 10 mm/s²: 0.5 s and 1.25 mm to speed up, and as much to slow
        // down, with 7.5 mm at speed between, 1.5 s.
        let m = Motion {
            from: vec![0.0, 0.0],
            to: vec![10.0, 0.0],
            speed: 5.0,
            jog: false,
            started: Some(at(1.0)),
            slowing: None,
        };
        assert_eq!(m.end(10.0), Some(at(3.5)));
        assert!((m.along(at(1.25), 10.0) - 0.3125).abs() < 1e-9);
        assert_eq!(m.at(at(2.0), 10.0), [3.75, 0.0]);
        assert_eq!(m.speed_at(at(2.0), 10.0), 5.0);
        assert!((m.speed_at(at(3.25), 10.0) - 2.5).abs() < 1e-9);
        assert_eq!(m.at(at(9.0), 10.0), [10.0, 0.0]);
        // Held at 2 s, at speed: it stops 0.5 s later, 1.25 mm on.
        let held = Motion {
            slowing: Some((at(2.0), false)),
            ..m.clone()
        };
        assert_eq!(held.end(10.0), Some(at(2.5)));
        assert!((held.along(at(2.5), 10.0) - 5.0).abs() < 1e-9);
        assert_eq!(held.speed_at(at(2.25), 10.0), 2.5);
        // Held as it slows to its end, it comes to rest there, when it would have.
        let late = Motion {
            slowing: Some((at(3.4), false)),
            ..m
        };
        let end = late.end(10.0).unwrap();
        let off = secs(end.saturating_since(at(3.5))) + secs(at(3.5).saturating_since(end));
        assert!(off < 1e-6, "{end:?}");
        assert!((late.along(end, 10.0) - 10.0).abs() < 1e-6);
    }

    #[test]
    fn a_short_block_never_reaches_its_speed() {
        // P0.06's session: 1 mm at 250 mm/min, at 10 mm/s², peaked at 180 mm/min in the
        // simulator's reports. Here it peaks at the square root of 10 mm/s, 190 mm/min, half
        // way, 0.32 s after it sets off.
        let m = Motion {
            from: vec![0.0],
            to: vec![1.0],
            speed: 250.0 / 60.0,
            jog: false,
            started: Some(at(0.0)),
            slowing: None,
        };
        let peak = m.speed_at(at(0.1f64.sqrt()), 10.0);
        assert!((peak - 10f64.sqrt()).abs() < 1e-6, "{peak}");
        assert!((m.along(at(0.1f64.sqrt()), 10.0) - 0.5).abs() < 1e-6);
        let end = secs(m.end(10.0).unwrap().saturating_since(at(0.0)));
        assert!((end - 2.0 * 0.1f64.sqrt()).abs() < 1e-6, "{end}");
    }
}
