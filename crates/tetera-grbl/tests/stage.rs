//! The HAL's stage on P2.06's fake controller, both on a manual clock: the HAL's suite, on
//! the fake's defaults and on others, and the stage's own paths: its capabilities, halts,
//! alarms, homing that fails or never ends, a restart, and the link lost and found again.
//!
//! A thread of the rig's moves the clock on a step at a time, and only once both ends have
//! settled, so the controller's waits never run out while the far end is still answering.

mod common;

use common::until;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, ManualClock, StagePos, SystemClock, Um};
use tetera_grbl::{FakeController, FakeOptions, GrblStage, Homing, Recorder, StageOptions};
use tetera_hal::contract::{self, WAIT};
use tetera_hal::stage::{
    Axis, Backlash, Stage, StageCapabilities, StageEvent, StageReading, StageState, Velocity,
};

/// The clock's step.
const STEP: Duration = Duration::from_millis(10);

/// The far end, the stage on it once it is open, and the test's calls to the stage under
/// way, as the stepper sees them.
struct Ends {
    fake: Arc<FakeController>,
    stage: Mutex<Option<Arc<GrblStage>>>,
    calls: AtomicUsize,
}

/// A call to the stage under way, counted while it lasts.
struct Call<'a>(&'a AtomicUsize);

impl Drop for Call<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Ends {
    /// Counts a call to the stage while it lasts: one that may wait on the clock, so the
    /// clock moves only while it does.
    fn call(&self) -> Call<'_> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Call(&self.calls)
    }

    fn stage(&self) -> Option<Arc<GrblStage>> {
        self.stage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Whether both ends have settled: the fake has done what was due, and the link's
    /// reader has handled every line it pushed and come back for more; every wait a change
    /// woke has looked again, the stage's and its controller's; and the waits on the clock are
    /// asleep. Those are the fake's timer; the controller's poller, while a connection is
    /// open; the stage's supervisor, or, while it connects again, its greeting or its pause,
    /// or, while the stage opens, the opening call's greeting; and a wait for each of the
    /// test's calls under way, which is between its waits otherwise.
    ///
    /// While it opens or connects again, the controller greeting isn't the stage's yet, and
    /// a wait of its that a line woke may still count as asleep: the clock may move a step
    /// before it looks again, and it finds the line when it does.
    fn settled(&self, clock: &ManualClock) -> bool {
        let fake = &self.fake;
        if fake.due() || !fake.all_read() {
            return false;
        }
        if let Some(stage) = self.stage()
            && stage.woken() > 0
        {
            return false;
        }
        let calls = self.calls.load(Ordering::SeqCst);
        clock.waiting() >= 2 + usize::from(fake.connected()) + calls
    }
}

/// A stage on a fake, on a manual clock that a thread of the rig's moves on whenever both
/// ends have settled.
struct Rig {
    clock: ManualClock,
    ends: Arc<Ends>,
    stage: Arc<GrblStage>,
    stop: Cancel,
    stepper: Option<JoinHandle<()>>,
}

impl Rig {
    /// A stage with `options` on a fake as `fake` describes it, with `settings` set.
    fn new(fake: FakeOptions, settings: &[(u16, &str)], options: StageOptions) -> Rig {
        let clock = common::clock();
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let fake = Arc::new(FakeController::new(shared.clone(), fake));
        for (n, value) in settings {
            fake.set(*n, value);
        }
        let ends = Arc::new(Ends {
            fake: fake.clone(),
            stage: Mutex::new(None),
            calls: AtomicUsize::new(0),
        });
        let stop = Cancel::new();
        let stepper = {
            let (clock, ends, stop) = (clock.clone(), ends.clone(), stop.clone());
            std::thread::spawn(move || step(&clock, &ends, &stop))
        };
        let far = fake.clone();
        let opened = GrblStage::open(move || Ok(far.connect()), Recorder::new(shared), options);
        let stage = Arc::new(opened.expect("the stage opens"));
        *ends.stage.lock().unwrap_or_else(PoisonError::into_inner) = Some(stage.clone());
        Rig {
            clock,
            ends,
            stage,
            stop,
            stepper: Some(stepper),
        }
    }

    /// The defaults, both ends.
    fn defaults() -> Rig {
        Rig::new(FakeOptions::default(), &[], StageOptions::default())
    }

    fn fake(&self) -> &FakeController {
        &self.ends.fake
    }

    /// The stage's reading once `what` says of it, polled.
    fn reading_until(
        &self,
        waiting_for: &str,
        what: impl Fn(&StageReading) -> bool,
    ) -> StageReading {
        until(waiting_for, || {
            let r = self.reading().ok()?;
            what(&r).then_some(r)
        })
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        *self
            .ends
            .stage
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.stop.cancel();
        if let Some(stepper) = self.stepper.take() {
            stepper.join().expect("the stepper");
        }
    }
}

/// Moves `clock` on a step whenever `ends` have settled, until `stop`.
fn step(clock: &ManualClock, ends: &Ends, stop: &Cancel) {
    let host = SystemClock::new();
    while !stop.is_cancelled() {
        if ends.settled(clock) {
            clock.advance(STEP);
            continue;
        }
        // Not yet: look again soon, a moment's turn first.
        let mut settled = false;
        for _ in 0..200 {
            std::thread::yield_now();
            if ends.settled(clock) {
                settled = true;
                break;
            }
        }
        if !settled {
            let _ = host.wait_for(Duration::from_millis(1), stop);
        }
    }
}

/// The rig as the suite takes a stage, each of its checks one of its own, and as the tests
/// call it: each call counted while it lasts.
impl Stage for Rig {
    fn capabilities(&self) -> StageCapabilities {
        let _call = self.ends.call();
        self.stage.capabilities()
    }
    fn reading(&self) -> tetera_core::Result<StageReading> {
        let _call = self.ends.call();
        self.stage.reading()
    }
    fn move_to(&self, target: StagePos, speed: Option<f64>) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.move_to(target, speed)
    }
    fn jog(&self, velocity: Velocity) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.jog(velocity)
    }
    fn stop_jog(&self) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.stop_jog()
    }
    fn halt(&self) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.halt()
    }
    fn home(&self) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.home()
    }
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> tetera_core::Result<StageReading> {
        let _call = self.ends.call();
        self.stage.wait(timeout, cancel)
    }
    fn backlash(&self) -> Backlash {
        let _call = self.ends.call();
        self.stage.backlash()
    }
    fn set_backlash(&self, backlash: Backlash) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.set_backlash(backlash)
    }
    fn subscribe(&self) -> Receiver<StageEvent> {
        let _call = self.ends.call();
        self.stage.subscribe()
    }
}

/// The events come so far.
fn seen(events: &Receiver<StageEvent>) -> Vec<StageEvent> {
    events.try_iter().collect()
}

/// The stage's reading once it is still, waited for on its clock.
fn still(stage: &dyn Stage) -> StageReading {
    stage.wait(WAIT, &Cancel::new()).expect("still")
}

fn at(x: f64, y: f64, z: f64) -> StagePos {
    StagePos::new(Um(x), Um(y), Um(z))
}

#[test]
fn the_hals_stage_suite_passes_on_the_fake_on_its_defaults() {
    contract::stage::all(&|| Box::new(Rig::defaults()), WAIT);
}

/// A fake whose motions start a moment after they are planned, as P0.06 saw a report asked
/// for just after a motion's `ok` come before it started: reports say `Idle` meanwhile.
fn late(fake: FakeOptions) -> FakeOptions {
    FakeOptions {
        start_after: Duration::from_millis(300),
        ..fake
    }
}

#[test]
fn the_suite_passes_on_grbl_1_1s_flavour_its_motions_starting_late() {
    // The planner's count in `Bf` tells a motion that hasn't started from one that has
    // ended.
    let make = || Rig::new(late(FakeOptions::grbl()), &[], StageOptions::default());
    contract::stage::all(&|| Box::new(make()), WAIT);
}

#[test]
fn the_suite_passes_where_reports_give_no_planner_it_doesnt_home_and_motions_start_late() {
    // `$10=1`: reports give `MPos` alone, with no `Bf`, so a motion is over once a report
    // has shown it moving, as the probe waited; `$22=0`: no homing, as grblHAL's simulator
    // comes.
    let settings = [(10, "1"), (22, "0")];
    let make = || {
        Rig::new(
            late(FakeOptions::default()),
            &settings,
            StageOptions::default(),
        )
    };
    contract::stage::all(&|| Box::new(make()), WAIT);
}

#[test]
fn its_capabilities_are_the_controllers_settings() {
    // x 1 µm a step; y homes towards minus, so its travel runs plus; y slower, z quicker to
    // speed up, and z shorter.
    let settings = [
        (100, "1000.000"),
        (23, "2"),
        (111, "300.000"),
        (122, "50.000"),
        (132, "10.000"),
    ];
    let rig = Rig::new(FakeOptions::default(), &settings, StageOptions::default());
    let caps = rig.capabilities();
    let axis = |a: Axis| caps.axis(a).expect("an axis").clone();
    let (x, y, z) = (axis(Axis::X), axis(Axis::Y), axis(Axis::Z));
    assert_eq!((x.travel.min, x.travel.max), (-200_000.0, 0.0));
    assert_eq!((y.travel.min, y.travel.max), (0.0, 200_000.0));
    assert_eq!((z.travel.min, z.travel.max), (-10_000.0, 0.0));
    assert!((x.max_speed - 500.0 * 1000.0 / 60.0).abs() < 1e-9);
    assert!((y.max_speed - 5000.0).abs() < 1e-9);
    assert_eq!((x.acceleration, z.acceleration), (10_000.0, 50_000.0));
    // The coarsest axis's step, 4 µm at 250 steps a mm.
    assert_eq!(caps.resolution, Um(4.0));
    assert_eq!(caps.home, Some(StagePos::default()), "it homes, to 0");
    assert_eq!(caps.model, "grblHAL 1.1f.20261215, tetera-grbl's fake");
    let none = Rig::new(
        FakeOptions::default(),
        &[(22, "0")],
        StageOptions::default(),
    );
    assert_eq!(none.capabilities().home, None, "homing off");
    assert_eq!(none.home().unwrap_err().kind(), ErrorKind::InvalidArgument);
    let grbl = Rig::new(FakeOptions::grbl(), &[], StageOptions::default());
    assert_eq!(grbl.capabilities().model, "grbl 1.1h.20190825");
}

#[test]
fn a_move_sends_machine_coordinates_in_mm_at_its_feed_and_ends_on_its_target() {
    let rig = Rig::defaults();
    let events = rig.subscribe();
    rig.stage
        .move_to(at(-1000.0, -2000.0, -500.0), Some(500.0))
        .unwrap();
    let end = still(&rig);
    assert_eq!(end.position, at(-1000.0, -2000.0, -500.0));
    assert_eq!(end.state, StageState::Idle);
    let lines = rig.fake().lines();
    assert!(
        lines.contains(&"G21 G90 G53 G1 X-1.0000 Y-2.0000 Z-0.5000 F30.000".to_string()),
        "{lines:?}"
    );
    rig.move_to(at(0.0, 0.0, 0.0), None).unwrap();
    still(&rig);
    let lines = rig.fake().lines();
    assert_eq!(
        lines.last().map(String::as_str),
        Some("G21 G90 G53 G0 X0.0000 Y0.0000 Z0.0000")
    );
    let states: Vec<StageState> = seen(&events)
        .into_iter()
        .filter_map(|e| match e {
            StageEvent::State { state, .. } => Some(state),
            _ => None,
        })
        .collect();
    use StageState::{Idle, Moving};
    assert_eq!(states, [Moving, Idle, Moving, Idle]);
}

#[test]
fn a_halt_holds_then_resets_at_hold_0_and_keeps_where_it_stopped() {
    let rig = Rig::defaults();
    let events = rig.subscribe();
    rig.move_to(at(-50_000.0, 0.0, 0.0), Some(2000.0)).unwrap();
    rig.reading_until("the move under way", |r| r.position.x.um() < -1000.0);
    rig.halt().unwrap();
    let halted = still(&rig);
    assert_eq!(halted.state, StageState::Idle);
    assert!(halted.position.x.um() > -50_000.0, "it stopped short");
    let bytes = rig.fake().real_time();
    let hold = bytes.iter().position(|&b| b == b'!').expect("a feed hold");
    let reset = bytes.iter().position(|&b| b == 0x18).expect("then a reset");
    assert!(hold < reset, "the hold first: {bytes:?}");
    // Where it stopped, the controller's, and still.
    let mm = rig.fake().position();
    assert!(
        (halted.position.x.um() - mm[0] * 1000.0).abs() < 1.0,
        "{mm:?}"
    );
    assert_eq!(rig.fake().state(), "Idle", "no alarm");
    let said = seen(&events);
    assert!(
        !said.iter().any(|e| matches!(e, StageEvent::Error { .. })),
        "{said:?}"
    );
    // And it moves on again.
    rig.move_to(at(-100.0, 0.0, 0.0), None).unwrap();
    assert_eq!(still(&rig).position, at(-100.0, 0.0, 0.0));
}

#[test]
fn a_jog_goes_to_the_end_of_its_travel_and_one_jog_cancel_stops_it() {
    let rig = Rig::defaults();
    rig.jog(Velocity::along(Axis::X, -1000.0)).unwrap();
    let lines = rig.fake().lines();
    assert_eq!(
        lines.last().map(String::as_str),
        Some("$J=G53 G21 G90 X-200.0000 Y0.0000 Z0.0000 F60.000")
    );
    rig.reading_until("the jog under way", |r| r.position.x.um() < -100.0);
    rig.stop_jog().unwrap();
    rig.stop_jog().unwrap();
    let stopped = still(&rig);
    assert_eq!(stopped.state, StageState::Idle);
    let cancels = rig
        .fake()
        .real_time()
        .iter()
        .filter(|&&b| b == 0x85)
        .count();
    assert_eq!(cancels, 1, "one jog cancel");
}

#[test]
fn an_alarm_is_held_with_its_text_until_it_is_homed() {
    let rig = Rig::defaults();
    let events = rig.subscribe();
    rig.move_to(at(-50_000.0, 0.0, 0.0), Some(2000.0)).unwrap();
    rig.reading_until("the move under way", |r| r.position.x.um() < -1000.0);
    // A hard limit: the controller answers only reports until it is reset.
    rig.fake().alarm(1);
    let alarmed = rig.reading_until("the alarm", |r| r.state == StageState::Alarm);
    let said = seen(&events);
    let error = said.iter().find_map(|e| match e {
        StageEvent::Error { kind, message } => Some((*kind, message.clone())),
        _ => None,
    });
    let (kind, message) = error.expect("an error event");
    assert_eq!(kind, ErrorKind::Hardware);
    assert!(message.starts_with("alarm 1, a hard limit"), "{message}");
    let e = rig.wait(WAIT, &Cancel::new()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);
    assert!(e.to_string().contains("alarm 1"), "{e}");
    let e = rig.move_to(at(0.0, 0.0, 0.0), None).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware, "no move in alarm: {e}");
    assert_eq!(rig.reading().unwrap().position, alarmed.position);
    // Homing resets it first, as the limit's alarm asks, then homes.
    rig.home().unwrap();
    let homed = still(&rig);
    assert_eq!(
        (homed.state, homed.position),
        (StageState::Idle, at(0.0, 0.0, 0.0))
    );
    assert!(
        rig.fake().real_time().contains(&0x18),
        "a reset before homing"
    );
}

#[test]
fn a_homing_that_fails_leaves_it_in_alarm_saying_why() {
    let rig = Rig::defaults();
    rig.fake().homing(&[Homing::Fails(9)]);
    let events = rig.subscribe();
    rig.home().unwrap();
    let e = rig.wait(WAIT, &Cancel::new()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);
    assert!(e.to_string().contains("alarm 9"), "{e}");
    let said = seen(&events);
    assert!(
        matches!(
            said.first(),
            Some(StageEvent::State {
                state: StageState::Homing,
                ..
            })
        ),
        "{said:?}"
    );
    assert!(
        said.iter()
            .any(|e| matches!(e, StageEvent::Error { message, .. } if message.contains("alarm 9"))),
        "{said:?}"
    );
    assert!(
        matches!(
            said.last(),
            Some(StageEvent::State {
                state: StageState::Alarm,
                ..
            })
        ),
        "{said:?}"
    );
    // The next homing succeeds.
    rig.home().unwrap();
    assert_eq!(still(&rig).state, StageState::Idle);
}

#[test]
fn a_halted_homing_is_in_alarm_without_an_error_and_homing_brings_it_out() {
    let rig = Rig::defaults();
    rig.move_to(at(-1000.0, 0.0, 0.0), None).unwrap();
    still(&rig);
    let events = rig.subscribe();
    rig.home().unwrap();
    rig.halt().unwrap();
    let e = rig.wait(WAIT, &Cancel::new()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);
    assert!(e.to_string().contains("homing was halted"), "{e}");
    let said = seen(&events);
    assert!(
        !said.iter().any(|e| matches!(e, StageEvent::Error { .. })),
        "a halt asked for is no fault: {said:?}"
    );
    rig.home().unwrap();
    assert_eq!(still(&rig).state, StageState::Idle);
}

#[test]
fn a_homing_that_never_ends_closes_the_link_at_its_deadline() {
    let rig = Rig::defaults();
    rig.fake().homing(&[Homing::Endless]);
    let events = rig.subscribe();
    let start = rig.clock.now();
    rig.home().unwrap();
    let gone = until("the stage gone", || {
        seen(&events)
            .into_iter()
            .find(|e| matches!(e, StageEvent::Disconnected { .. }))
    });
    let StageEvent::Disconnected { at, message } = gone else {
        unreachable!()
    };
    assert!(message.contains("homing didn't end"), "{message}");
    // Twice the search, 1.5 times each axis's 200 mm at 500 mm/min, and 10 s.
    let deadline = Duration::from_secs(10 + 2 * 3 * 36);
    assert!(at.mono.saturating_since(start) >= deadline, "{at:?}");
    assert_eq!(rig.reading().unwrap_err().kind(), ErrorKind::Hardware);
}

#[test]
fn a_restart_no_reset_asked_for_is_an_alarm() {
    let rig = Rig::defaults();
    let events = rig.subscribe();
    rig.fake().reboot();
    rig.reading_until("the alarm", |r| r.state == StageState::Alarm);
    let said = seen(&events);
    assert!(
        said.iter().any(
            |e| matches!(e, StageEvent::Error { message, .. } if message.contains("restarted"))
        ),
        "{said:?}"
    );
    rig.home().unwrap();
    assert_eq!(still(&rig).state, StageState::Idle);
}

#[test]
fn a_lost_link_is_said_and_it_comes_back_in_alarm() {
    let rig = Rig::defaults();
    rig.move_to(at(-1000.0, 0.0, 0.0), None).unwrap();
    still(&rig);
    let events = rig.subscribe();
    rig.fake().close();
    let back = until("back", || {
        let said = seen(&events);
        (!said.is_empty()).then_some(said)
    });
    let mut said = back;
    until("reconnected", || {
        said.extend(seen(&events));
        said.iter()
            .any(|e| matches!(e, StageEvent::State { .. }))
            .then_some(())
    });
    assert!(
        matches!(said[0], StageEvent::Disconnected { .. }),
        "{said:?}"
    );
    assert!(
        matches!(said[1], StageEvent::Reconnected { .. }),
        "{said:?}"
    );
    assert!(
        matches!(said[2], StageEvent::State { state: StageState::Alarm, position } if position == at(-1000.0, 0.0, 0.0)),
        "{said:?}"
    );
    assert_eq!(rig.stage.links(), 2);
    assert_eq!(rig.fake().connections(), 2);
    let e = rig.wait(WAIT, &Cancel::new()).unwrap_err();
    assert!(e.to_string().contains("reconnected"), "{e}");
    rig.home().unwrap();
    assert_eq!(still(&rig).state, StageState::Idle);
}

#[test]
fn a_silent_controller_is_lost_then_found_again_once_it_answers() {
    let rig = Rig::defaults();
    let events = rig.subscribe();
    rig.fake().silent(true);
    until("the stage gone", || {
        seen(&events)
            .into_iter()
            .find(|e| matches!(e, StageEvent::Disconnected { message, .. } if message.contains("answered no ?")))
    });
    // It tries again, with longer pauses, and fails while the controller says nothing.
    until("tries", || (rig.stage.links() >= 3).then_some(()));
    assert!(rig.reading().is_err());
    rig.fake().silent(false);
    until("back", || {
        seen(&events)
            .into_iter()
            .find(|e| matches!(e, StageEvent::Reconnected { .. }))
    });
    assert_eq!(rig.reading().unwrap().state, StageState::Alarm);
}

#[test]
fn a_backlash_is_refused_on_an_axis_grblhal_compensates_itself() {
    let rig = Rig::new(
        FakeOptions::default(),
        &[(160, "0.010")],
        StageOptions::default(),
    );
    let x = Backlash {
        x: Um(25.0),
        ..Backlash::default()
    };
    let e = rig.set_backlash(x).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert!(e.to_string().contains("$160=0.01"), "{e}");
    let y = Backlash {
        y: Um(25.0),
        ..Backlash::default()
    };
    rig.set_backlash(y).unwrap();
    assert_eq!(rig.backlash(), y);
}

#[test]
fn a_wait_runs_out_on_the_stages_clock_and_a_cancel_ends_it() {
    let rig = Rig::defaults();
    rig.move_to(at(-50_000.0, 0.0, 0.0), Some(100.0)).unwrap();
    let start = rig.clock.now();
    let e = rig
        .wait(Duration::from_secs(1), &Cancel::new())
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Timeout, "{e}");
    assert!(rig.clock.now().saturating_since(start) >= Duration::from_secs(1));
    rig.halt().unwrap();
    assert_eq!(still(&rig).state, StageState::Idle);
}

#[test]
fn a_reading_is_stamped_with_when_its_report_came() {
    let rig = Rig::defaults();
    let r = rig.reading().unwrap();
    let (at, _) = rig.stage.controller().unwrap().report().unwrap();
    assert!(r.at.mono <= at, "a report at most as new as the last");
    let stamp = rig.clock.stamp();
    assert_eq!(r.at.utc, stamp.utc_at(r.at.mono));
}
