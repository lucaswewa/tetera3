//! The HAL's stage on grblHAL's simulator, with `TETERA_GRBL_SIM=1`: the HAL's suite, each
//! of its checks on a simulator of its own; the walk-through's eight checks, each a test of
//! what P0.06's session found, the link lost and found again among them; and a stage that
//! doesn't home unlocked out of a probe's alarm where it stands (P2.28). Each simulator
//! runs on a port the system picks, in a fresh folder of its own under the target folder,
//! one at a time, the stage on the system's clock, as the server's is; each is stopped by
//! its process ID, and its port confirms it has ended. Without the variable, each test says
//! it skipped. Where a check bounds a motion, it bounds the distance, which the controller's
//! acceleration sets, never the time it took.
//!
//! With `TETERA_GRBL_RECORD=1` as well, the suite's sessions are recorded again, one for each
//! of its checks, and the unlock's, for `tests/recorded.rs` to play back without the
//! simulator.

mod common;

use common::sessions::{self, CHECKS, RECORD, UNLOCKED};
use common::sim::{self, Sim};
use common::{ANSWER, NET, until};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, StagePos, SystemClock, Um};
use tetera_grbl::StageOptions;
use tetera_grbl::parse::{self, Line};
use tetera_grbl::record::{Entry, Mark};
use tetera_grbl::{Address, Controller, GrblStage, Options, Recorder, Reply, Report, State};
use tetera_hal::contract;
use tetera_hal::stage::{
    Axis, Backlash, Stage, StageCapabilities, StageEvent, StageReading, StageState, Velocity,
};

/// The system's clock, as the server's.
fn clock() -> Arc<dyn Clock> {
    Arc::new(SystemClock::new())
}

fn at(x: f64, y: f64, z: f64) -> StagePos {
    StagePos::new(Um(x), Um(y), Um(z))
}

/// Where `sim` listens.
fn address(sim: &Sim) -> Address {
    Address::Tcp {
        host: "127.0.0.1".into(),
        port: sim.port,
    }
}

/// The stage on `sim`, as the provider opens one: its session kept, on the system's clock.
fn open(sim: &Sim) -> GrblStage {
    GrblStage::connect(address(sim), clock(), StageOptions::default())
        .unwrap_or_else(|e| panic!("the stage on the simulator: {e}"))
}

/// Sets each of `settings` on `sim`, through a controller of its own, then has a report
/// answered, so that a kill after it keeps them, as P0.06 found it must.
fn set(sim: &Sim, settings: &[(u16, &str)]) {
    let recorder = Recorder::new(clock());
    let options = Options::default();
    let (c, _) = Controller::connect(&address(sim), recorder, 'a', options, &Cancel::new())
        .unwrap_or_else(|e| panic!("a controller on the simulator: {e}"));
    for (n, value) in settings {
        let answer = c.command(&format!("${n}={value}"), ANSWER, &Cancel::new());
        let answer = answer.unwrap_or_else(|e| panic!("${n}={value}: {e}"));
        assert_eq!(answer.reply, Reply::Ok, "${n}={value}");
    }
    c.ask(ANSWER, &Cancel::new())
        .expect("a report after the settings");
}

/// Leaves `sim` in a probe's alarm, through a controller of its own: a probe towards minus on
/// z touches nothing, as the simulator has no probe, and alarms 5 at the end of its travel.
fn probe_alarms(sim: &Sim) {
    let recorder = Recorder::new(clock());
    let options = Options::default();
    let (c, _) = Controller::connect(&address(sim), recorder, 'a', options, &Cancel::new())
        .unwrap_or_else(|e| panic!("a controller on the simulator: {e}"));
    let probed = c.command("G38.2 Z-1 F100", ANSWER, &Cancel::new());
    probed.unwrap_or_else(|e| panic!("the probe: {e}"));
    assert_eq!(c.alarm(), Some(5), "the probe's alarm");
    let r = c.ask(ANSWER, &Cancel::new()).expect("a report in alarm");
    assert_eq!(r.state, State::Alarm, "{r:?}");
}

/// Whether `stage` sent `$X`.
fn unlocked(stage: &GrblStage) -> bool {
    let entries = stage.recorder().entries();
    entries
        .iter()
        .any(|e| e.mark == Mark::Sent && e.text == "$X")
}

/// The events come so far.
fn seen(events: &Receiver<StageEvent>) -> Vec<StageEvent> {
    events.try_iter().collect()
}

/// The states the events said, in order.
fn states(said: &[StageEvent]) -> Vec<StageState> {
    let state = |e: &StageEvent| match e {
        StageEvent::State { state, .. } => Some(*state),
        _ => None,
    };
    said.iter().filter_map(state).collect()
}

/// The error events' messages.
fn errors(said: &[StageEvent]) -> Vec<String> {
    let error = |e: &StageEvent| match e {
        StageEvent::Error { message, .. } => Some(message.clone()),
        _ => None,
    };
    said.iter().filter_map(error).collect()
}

/// The stage's reading once `what` says it is the one waited for, polled.
fn reading_until(
    stage: &dyn Stage,
    waiting_for: &str,
    what: impl Fn(&StageReading) -> bool,
) -> StageReading {
    until(waiting_for, || {
        let r = stage.reading().ok()?;
        what(&r).then_some(r)
    })
}

/// The stage's reading once it is still.
fn still(stage: &dyn Stage) -> StageReading {
    stage.wait(NET, &Cancel::new()).expect("still")
}

/// Whether `entry` sent `byte` as a real-time byte.
fn sends(entry: &Entry, byte: u8) -> bool {
    entry.mark == Mark::RealTime && entry.bytes() == Some(vec![byte])
}

/// Where the first entry that sent `byte` as a real-time byte is.
fn sent_at(entries: &[Entry], byte: u8) -> Option<usize> {
    entries.iter().position(|e| sends(e, byte))
}

/// The report `entry` received, if it is one.
fn report_in(entry: &Entry) -> Option<Report> {
    if entry.mark != Mark::Received {
        return None;
    }
    match parse::line(&entry.text, 3) {
        Ok(Line::Report(r)) => Some(r),
        _ => None,
    }
}

/// Whether `text` is a welcome.
fn welcome_in(text: &str) -> bool {
    matches!(parse::line(text, 3), Ok(Line::Welcome(_)))
}

/// Where `r` puts x, in µm.
fn x_of(r: &Report) -> f64 {
    r.machine_pos(None).expect("MPos")[0] * 1000.0
}

/// A stage on a simulator of its own, as the suite takes one for each of its checks: the
/// stage closes first, then the simulator is stopped. Where it is to be kept, the session
/// for the suite's check `keep` is written first, once the check has passed.
struct OnSim {
    stage: GrblStage,
    _sim: Sim,
    keep: Option<usize>,
}

impl Drop for OnSim {
    fn drop(&mut self) {
        let Some(i) = self.keep else {
            return;
        };
        if std::thread::panicking() {
            return;
        }
        let mut text = Vec::new();
        let header = sessions::header(i);
        let written = self.stage.recorder().write(&mut text, &header);
        written.expect("the session, written");
        let path = sessions::path(i);
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
}

impl Stage for OnSim {
    fn capabilities(&self) -> StageCapabilities {
        self.stage.capabilities()
    }
    fn reading(&self) -> tetera_core::Result<StageReading> {
        self.stage.reading()
    }
    fn move_to(&self, target: StagePos, speed: Option<f64>) -> tetera_core::Result<()> {
        self.stage.move_to(target, speed)
    }
    fn jog(&self, velocity: Velocity) -> tetera_core::Result<()> {
        self.stage.jog(velocity)
    }
    fn stop_jog(&self) -> tetera_core::Result<()> {
        self.stage.stop_jog()
    }
    fn halt(&self) -> tetera_core::Result<()> {
        self.stage.halt()
    }
    fn home(&self) -> tetera_core::Result<()> {
        self.stage.home()
    }
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> tetera_core::Result<StageReading> {
        self.stage.wait(timeout, cancel)
    }
    fn backlash(&self) -> Backlash {
        self.stage.backlash()
    }
    fn set_backlash(&self, backlash: Backlash) -> tetera_core::Result<()> {
        self.stage.set_backlash(backlash)
    }
    fn subscribe(&self) -> Receiver<StageEvent> {
        self.stage.subscribe()
    }
}

#[test]
fn the_launcher_looks_where_the_doctor_does() {
    let worktree = Path::new(r"D:\repos\tetera3\.claude\worktrees\p");
    let main = PathBuf::from(r"D:\repos\tetera3\spikes\grbl-probe\sim");
    assert_eq!(
        sim::folders(worktree),
        vec![worktree.join(sim::SIM), main.clone()]
    );
    assert_eq!(sim::folders(Path::new(r"D:\repos\tetera3")), vec![main]);
}

#[test]
fn a_missing_simulator_says_where_it_looked_and_how_to_get_it() {
    let why = sim::find(&[PathBuf::from(r"Z:\nowhere\sim")]).unwrap_err();
    assert!(
        why.contains(r"Z:\nowhere\sim") && why.contains("Web Builder"),
        "{why}"
    );
}

#[test]
fn the_hals_stage_suite_passes_on_the_simulator() {
    if !sim::wanted("the HAL's stage suite on the simulator") {
        return;
    }
    let _one = sim::one_at_a_time();
    // As built: homing off, so the suite's homing checks find a stage that doesn't home.
    let make = || -> Box<dyn Stage> {
        let sim = Sim::new("suite", 1);
        let stage = open(&sim);
        Box::new(OnSim {
            stage,
            _sim: sim,
            keep: None,
        })
    };
    contract::stage::all(&make, NET);
}

#[test]
fn the_hals_stage_suite_is_recorded_on_the_simulator_for_its_play_back() {
    if !sim::wanted("recording the HAL's stage suite on the simulator") {
        return;
    }
    if std::env::var(RECORD).as_deref() != Ok("1") {
        eprintln!("skipped recording the suite's sessions: set {RECORD}=1 too to record them");
        return;
    }
    let _one = sim::one_at_a_time();
    std::fs::create_dir_all(sessions::folder()).expect("the sessions' folder");
    let made = AtomicUsize::new(0);
    let make = || -> Box<dyn Stage> {
        let i = made.fetch_add(1, Ordering::SeqCst);
        assert!(
            i < CHECKS.len(),
            "the suite has a check that CHECKS doesn't name"
        );
        let sim = Sim::new(&format!("record-{:02}", i + 1), 1);
        let stage = open(&sim);
        Box::new(OnSim {
            stage,
            _sim: sim,
            keep: Some(i),
        })
    };
    contract::stage::all(&make, NET);
    assert_eq!(
        made.into_inner(),
        CHECKS.len(),
        "a check CHECKS names wasn't run"
    );
}

#[test]
fn check_1_homing_fails_on_this_build_leaving_the_stage_in_alarm_9() {
    if !sim::wanted("the walk-through's first check") {
        return;
    }
    let _one = sim::one_at_a_time();
    let sim = Sim::new("check-1", 10);
    // As built, `$22=0`: it doesn't home, and each axis runs from 0 towards minus.
    let built = open(&sim);
    let caps = built.capabilities();
    assert_eq!(caps.home, None);
    assert_eq!(built.home().unwrap_err().kind(), ErrorKind::InvalidArgument);
    drop(built);
    // Homing on, and x homing towards minus by `$23`: x's travel runs towards plus.
    set(&sim, &[(22, "1"), (23, "1")]);
    let stage = open(&sim);
    let caps = stage.capabilities();
    assert_eq!(caps.home, Some(StagePos::default()));
    let x = caps.axis(Axis::X).expect("x").travel;
    let y = caps.axis(Axis::Y).expect("y").travel;
    assert!(x.min == 0.0 && x.max > 0.0, "{x:?}");
    assert!(y.min < 0.0 && y.max == 0.0, "{y:?}");
    // It simulates no switches, so homing fails, `ALARM:9`, and the stage holds the alarm.
    let events = stage.subscribe();
    stage.home().unwrap();
    let e = stage.wait(NET, &Cancel::new()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);
    assert!(e.to_string().contains("alarm 9"), "{e}");
    let said = seen(&events);
    let failed = errors(&said);
    assert!(failed.iter().any(|m| m.starts_with("alarm 9")), "{said:?}");
    assert_eq!(states(&said), [StageState::Homing, StageState::Alarm]);
    assert_eq!(stage.reading().unwrap().state, StageState::Alarm);
    // The controller restarted itself after the alarm, its welcome reaching this client,
    // which wasn't its first.
    let entries = stage.recorder().entries();
    let got = |e: &&Entry, line: &str| e.mark == Mark::Received && e.text == line;
    let alarm = entries
        .iter()
        .position(|e| got(&e, "ALARM:9"))
        .expect("ALARM:9");
    let welcome = |e: &Entry| e.mark == Mark::Received && welcome_in(&e.text);
    assert!(
        entries[alarm..].iter().any(welcome),
        "the restart's welcome"
    );
}

#[test]
fn check_2_a_long_jog_stops_at_one_jog_cancel_within_its_slowing() {
    if !sim::wanted("the walk-through's second check") {
        return;
    }
    let _one = sim::one_at_a_time();
    let sim = Sim::new("check-2", 1);
    let stage = open(&sim);
    let caps = stage.capabilities();
    let x = caps.axis(Axis::X).expect("x").clone();
    stage.jog(Velocity::along(Axis::X, -x.max_speed)).unwrap();
    reading_until(&stage, "the jog under way", |r| r.position.x.um() < -2000.0);
    stage.stop_jog().unwrap();
    let end = still(&stage);
    assert_eq!(end.state, StageState::Idle);
    let entries = stage.recorder().entries();
    let cancels = entries.iter().filter(|e| sends(e, 0x85)).count();
    assert_eq!(cancels, 1, "one jog cancel");
    // From the cancel on it slows at its acceleration, from its fastest at most: it goes
    // on no farther than v²/2a from the first report after it.
    let cancel = sent_at(&entries, 0x85).expect("the cancel");
    let after = entries[cancel..]
        .iter()
        .find_map(report_in)
        .expect("a report after it");
    let slowing = x.max_speed * x.max_speed / (2.0 * x.acceleration);
    let on = x_of(&after) - end.position.x.um();
    assert!(
        (0.0..=slowing + caps.resolution.um()).contains(&on),
        "{on} µm on from the report after the cancel, {slowing} at most"
    );
    assert!(
        end.position.x.um() > x.travel.min / 2.0,
        "well short of its end: {end:?}"
    );
}

#[test]
fn check_3_a_halt_holds_then_resets_at_hold_0_and_keeps_where_it_stopped() {
    if !sim::wanted("the walk-through's third check") {
        return;
    }
    let _one = sim::one_at_a_time();
    let sim = Sim::new("check-3", 1);
    let stage = open(&sim);
    let events = stage.subscribe();
    let target = at(-50_000.0, 0.0, 0.0);
    stage.move_to(target, Some(2000.0)).unwrap();
    reading_until(&stage, "the move under way", |r| {
        r.position.x.um() < -1000.0
    });
    stage.halt().unwrap();
    let end = still(&stage);
    assert_eq!(end.state, StageState::Idle);
    assert!(
        end.position.x.um() > target.x.um(),
        "stopped short: {end:?}"
    );
    let said = seen(&events);
    assert!(errors(&said).is_empty(), "no alarm: {said:?}");
    // A feed hold, then a reset once a report said `Hold:0`, where it stays.
    let entries = stage.recorder().entries();
    let hold = sent_at(&entries, b'!').expect("a feed hold");
    let reset = sent_at(&entries, 0x18).expect("a reset");
    assert!(hold < reset, "the hold first");
    let held = entries[..reset].iter().rev().find_map(report_in);
    let held = held.expect("a report before the reset");
    assert_eq!((held.state, held.sub), (State::Hold, Some(0)));
    assert!(
        (x_of(&held) - end.position.x.um()).abs() < 0.5,
        "{held:?}, {end:?}"
    );
    let sent = entries.iter().filter(|e| e.mark == Mark::Sent);
    assert!(!sent.into_iter().any(|e| e.text == "$X"), "no $X");
    // And it moves from there.
    let back = at(-1000.0, 0.0, 0.0);
    stage.move_to(back, None).unwrap();
    assert_eq!(still(&stage).position, back);
}

#[test]
fn check_4_the_build_has_no_backlash_settings_so_the_hals_is_taken() {
    if !sim::wanted("the walk-through's fourth check") {
        return;
    }
    let _one = sim::one_at_a_time();
    let sim = Sim::new("check-4", 1);
    let stage = open(&sim);
    let c = stage.controller().expect("connected");
    let all = c.command("$$", ANSWER, &Cancel::new()).unwrap();
    assert_eq!(all.reply, Reply::Ok);
    let theirs = |l: &&String| ["$160=", "$161=", "$162="].iter().any(|n| l.starts_with(n));
    let theirs: Vec<&String> = all.lines.iter().filter(theirs).collect();
    assert!(theirs.is_empty(), "{theirs:?}");
    let backlash = Backlash {
        x: Um(25.0),
        ..Backlash::default()
    };
    stage.set_backlash(backlash).unwrap();
    assert_eq!(stage.backlash(), backlash);
    for target in [at(-2000.0, 0.0, 0.0), at(-1000.0, 0.0, 0.0)] {
        stage.move_to(target, None).unwrap();
        assert_eq!(still(&stage).position, target);
    }
}

#[test]
fn check_5_the_states_through_a_jog_a_move_a_hold_and_homing() {
    if !sim::wanted("the walk-through's fifth check") {
        return;
    }
    let _one = sim::one_at_a_time();
    let sim = Sim::new("check-5", 10);
    set(&sim, &[(22, "1")]);
    let stage = open(&sim);
    let events = stage.subscribe();
    // A jog, cancelled.
    stage.jog(Velocity::along(Axis::X, -2000.0)).unwrap();
    reading_until(&stage, "the jog under way", |r| r.position.x.um() < -1000.0);
    stage.stop_jog().unwrap();
    still(&stage);
    // A move, back to where it began.
    stage.move_to(StagePos::default(), None).unwrap();
    still(&stage);
    // A move, held and reset.
    stage
        .move_to(at(-30_000.0, 0.0, 0.0), Some(2000.0))
        .unwrap();
    reading_until(&stage, "the move under way", |r| {
        r.position.x.um() < -4000.0
    });
    stage.halt().unwrap();
    still(&stage);
    // Homing, which fails on this build.
    stage.home().unwrap();
    stage.wait(NET, &Cancel::new()).unwrap_err();
    use StageState::{Alarm, Homing, Idle, Jogging, Moving};
    let said = seen(&events);
    let through = [Jogging, Idle, Moving, Idle, Moving, Idle, Homing, Alarm];
    assert_eq!(states(&said), through, "{said:?}");
}

#[test]
fn check_6_a_killed_simulator_is_lost_and_found_again_in_alarm() {
    if !sim::wanted("the walk-through's sixth check") {
        return;
    }
    let _one = sim::one_at_a_time();
    let mut sim = Sim::new("check-6", 1);
    let stage = open(&sim);
    stage.move_to(at(-1000.0, 0.0, 0.0), None).unwrap();
    still(&stage);
    let events = stage.subscribe();
    sim.stop();
    let mut said = Vec::new();
    until("the stage lost", || {
        said.extend(seen(&events));
        (!said.is_empty()).then_some(())
    });
    assert!(
        matches!(said[0], StageEvent::Disconnected { .. }),
        "{said:?}"
    );
    assert_eq!(stage.reading().unwrap_err().kind(), ErrorKind::Hardware);
    // Started again on its port, with what it kept, the stage its first client: it
    // connects again itself, not counting on the welcome.
    sim.start().expect("the simulator again");
    until("the stage back", || {
        said.extend(seen(&events));
        said.iter()
            .any(|e| matches!(e, StageEvent::State { .. }))
            .then_some(())
    });
    assert!(
        matches!(said[1], StageEvent::Reconnected { .. }),
        "{said:?}"
    );
    // It started again at 0: the position is read again, not kept, and the stage can't
    // vouch for it.
    let back = StageEvent::State {
        state: StageState::Alarm,
        position: StagePos::default(),
    };
    assert_eq!(said[2], back, "{said:?}");
    assert!(stage.links() >= 2);
    let e = stage.wait(NET, &Cancel::new()).unwrap_err();
    assert!(e.to_string().contains("reconnected"), "{e}");
    // As built, it doesn't home: `home` takes it out of alarm where it stands, and needs no
    // `$X`, as the controller started again idle.
    contract::stage::a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&stage, NET);
    assert!(!unlocked(&stage), "no $X out of the stage's own alarm");
}

#[test]
fn a_stage_that_doesnt_home_is_unlocked_out_of_a_probes_alarm_where_it_stands() {
    if !sim::wanted("unlocking a stage that doesn't home out of a probe's alarm") {
        return;
    }
    let record = std::env::var(RECORD).as_deref() == Ok("1");
    let _one = sim::one_at_a_time();
    let sim = Sim::new("unlock", 1);
    probe_alarms(&sim);
    // As built, it doesn't home; it opens in the alarm the probe left, as its next client.
    let stage = open(&sim);
    assert_eq!(stage.capabilities().home, None);
    assert_eq!(stage.reading().unwrap().state, StageState::Alarm);
    if record {
        std::fs::create_dir_all(sessions::folder()).expect("the sessions' folder");
    }
    let on = OnSim {
        stage,
        _sim: sim,
        keep: record.then_some(UNLOCKED),
    };
    contract::stage::a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&on, NET);
    assert!(unlocked(&on.stage), "$X, as the controller was in alarm");
}

#[test]
fn check_7_mpos_stays_put_once_a_report_says_idle() {
    if !sim::wanted("the walk-through's seventh check") {
        return;
    }
    let _one = sim::one_at_a_time();
    let sim = Sim::new("check-7", 1);
    let stage = open(&sim);
    let c = stage.controller().expect("connected");
    // The report after `wait`'s reading, and the five after it, Idle where it gave.
    let stays = |after: &str, end: &StageReading| {
        let first = c.ask(ANSWER, &Cancel::new()).unwrap();
        assert_eq!(first.state, State::Idle, "after {after}");
        let x = x_of(&first);
        assert!(
            (x - end.position.x.um()).abs() < 0.5,
            "after {after}: {x}, {end:?}"
        );
        for _ in 0..5 {
            let r = c.ask(ANSWER, &Cancel::new()).unwrap();
            let same = (r.state, r.machine_pos(None));
            assert_eq!(
                same,
                (State::Idle, first.machine_pos(None)),
                "after {after}"
            );
        }
    };
    stage.move_to(at(-2000.0, 0.0, 0.0), Some(1000.0)).unwrap();
    stays("a move", &still(&stage));
    stage
        .move_to(at(-50_000.0, 0.0, 0.0), Some(2000.0))
        .unwrap();
    reading_until(&stage, "the move under way", |r| {
        r.position.x.um() < -4000.0
    });
    stage.halt().unwrap();
    stays("a halt", &still(&stage));
    stage.jog(Velocity::along(Axis::X, 2000.0)).unwrap();
    let from = stage.reading().unwrap().position.x.um();
    reading_until(&stage, "the jog under way", |r| {
        r.position.x.um() > from + 1000.0
    });
    stage.stop_jog().unwrap();
    stays("a jog's cancel", &still(&stage));
}

#[test]
fn check_8_a_reset_while_homing_alarms_6_and_leaves_it_in_alarm() {
    if !sim::wanted("the walk-through's eighth check") {
        return;
    }
    let _one = sim::one_at_a_time();
    let sim = Sim::new("check-8", 10);
    set(&sim, &[(22, "1")]);
    let stage = open(&sim);
    let c = stage.controller().expect("connected");
    let events = stage.subscribe();
    stage.home().unwrap();
    // Once homing is under way, as the report it pushes as it starts says.
    until("homing under way", || {
        let (_, r) = c.report()?;
        (r.state == State::Home).then_some(())
    });
    stage.halt().unwrap();
    let e = stage.wait(NET, &Cancel::new()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);
    assert!(e.to_string().contains("homing was halted"), "{e}");
    let said = seen(&events);
    assert!(
        errors(&said).is_empty(),
        "a halt asked for is no fault: {said:?}"
    );
    assert_eq!(states(&said), [StageState::Homing, StageState::Alarm]);
    let entries = stage.recorder().entries();
    let alarmed = entries
        .iter()
        .any(|e| e.mark == Mark::Received && e.text == "ALARM:6");
    assert!(alarmed, "ALARM:6");
    // Homing again is the way out, as far as this build goes: it fails again.
    stage.home().unwrap();
    let e = stage.wait(NET, &Cancel::new()).unwrap_err();
    assert!(e.to_string().contains("alarm 9"), "{e}");
}
