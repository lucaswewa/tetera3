//! The simulated stage's tests: the HAL's suite on its defaults and beside them, its moves'
//! times on a manual clock, grblHAL's ways, its truth, and each fault, alone and as the
//! suite's checks see it.

use super::*;
use crate::config::VirtualAxis;
use tetera_core::{ManualClock, SystemClock, Um};
use tetera_hal::contract::{WAIT, stage as contract};
use tetera_hal::span::Span;
use tetera_hal::stage::Axis;

/// The longest a test waits for a thread, in the host's time, before it fails.
const SAFETY: Duration = Duration::from_secs(30);

fn at(x: f64, y: f64, z: f64) -> StagePos {
    StagePos::new(Um(x), Um(y), Um(z))
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s)
}

fn manual(config: VirtualStageConfig) -> (VirtualStage, ManualClock) {
    let clock = ManualClock::default();
    let stage = VirtualStage::new(Arc::new(clock.clone()), config).unwrap();
    (stage, clock)
}

fn system(config: VirtualStageConfig) -> VirtualStage {
    VirtualStage::new(Arc::new(SystemClock::new()), config).unwrap()
}

/// Its time, by the stage's clock.
fn now(stage: &VirtualStage) -> MonoTime {
    stage.truth().at.mono
}

/// Advances `clock` to the end of what `stage` is doing: its reading then.
fn finish(stage: &VirtualStage, clock: &ManualClock) -> StageReading {
    let end = stage.shared.lock().plan.end();
    clock.advance_to(end);
    stage.reading().unwrap()
}

fn states(events: &Receiver<StageEvent>) -> Vec<StageState> {
    events
        .try_iter()
        .filter_map(|e| match e {
            StageEvent::State { state, .. } => Some(state),
            _ => None,
        })
        .collect()
}

fn errors(events: &Receiver<StageEvent>) -> Vec<String> {
    events
        .try_iter()
        .filter_map(|e| match e {
            StageEvent::Error { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

/// A trapezoid's time, in s, worked out here on its own: `length` µm at up to `v` µm/s and
/// `a` µm/s² along its path.
fn trapezoid(length: f64, v: f64, a: f64) -> f64 {
    if v * v / a >= length {
        2.0 * (length / a).sqrt()
    } else {
        length / v + v / a
    }
}

/// A stage with play in x and z, and coarse steps: 1 µm in x, 0.5 µm in z.
fn worn() -> VirtualStageConfig {
    let mut config = VirtualStageConfig::default();
    config.axes[0].steps_per_um = 1.0;
    config.axes[0].play_um = 5.0;
    config.axes[2].steps_per_um = 2.0;
    config.axes[2].play_um = 2.0;
    config
}

#[test]
fn the_simulated_stage_keeps_the_hals_contract_on_its_defaults_from_an_alarm_and_worn() {
    let from_alarm = VirtualStageConfig {
        starts_in_alarm: true,
        ..VirtualStageConfig::default()
    };
    for config in [VirtualStageConfig::default(), from_alarm, worn()] {
        contract::all(&|| Box::new(system(config.clone())), WAIT);
    }
}

#[test]
fn on_a_manual_clock_each_move_takes_exactly_its_trapezoids_time() {
    let (stage, clock) = manual(VirtualStageConfig::default());
    let events = stage.subscribe();
    // A long move in x cruises at 20 mm/s; a short one in z never reaches its 2 mm/s; one
    // along x and z goes at z's pace; and one at a speed asked for.
    for (to, speed, secs) in [
        (
            at(10_000.0, 0.0, 0.0),
            None,
            trapezoid(10_000.0, 20_000.0, 200_000.0),
        ),
        (
            at(10_000.0, 0.0, 50.0),
            None,
            trapezoid(50.0, 2_000.0, 20_000.0),
        ),
        (
            at(13_000.0, 0.0, 4_050.0),
            None,
            trapezoid(5_000.0, 2_500.0, 25_000.0),
        ),
        (
            at(3_000.0, 0.0, 4_050.0),
            Some(1_000.0),
            trapezoid(10_000.0, 1_000.0, 200_000.0),
        ),
    ] {
        let start = now(&stage);
        stage.move_to(to, speed).unwrap();
        let expected = start.saturating_add(Duration::from_secs_f64(secs));
        let before = MonoTime(expected.0 - 2);
        clock.advance_to(before);
        // So close to its target, it reports it already, in whole steps; but it still moves.
        let r = stage.reading().unwrap();
        assert_eq!(
            r.state,
            StageState::Moving,
            "2 ns before its {secs} s are up"
        );
        clock.advance_to(MonoTime(expected.0 + 2));
        let r = stage.reading().unwrap();
        assert_eq!(
            (r.state, r.position),
            (StageState::Idle, to),
            "2 ns after its {secs} s"
        );
        assert_eq!(states(&events), [StageState::Moving, StageState::Idle]);
    }
}

#[test]
fn a_halt_holds_a_move_to_rest_at_its_acceleration() {
    let (stage, clock) = manual(VirtualStageConfig::default());
    let events = stage.subscribe();
    stage.move_to(at(10_000.0, 0.0, 0.0), None).unwrap();
    // 0.3 s in, it cruises at 20 mm/s, 5 mm along: 0.1 s and 1 mm more to rest.
    clock.advance(ms(300));
    stage.halt().unwrap();
    assert_eq!(stage.grbl_state(), GrblState::Hold);
    assert_eq!(stage.reading().unwrap().state, StageState::Moving);
    let rests = stage.shared.lock().plan.end();
    assert!(
        rests.0.abs_diff(400_000_000) <= 1,
        "at rest 0.4 s in, not {rests:?}"
    );
    stage.halt().unwrap();
    assert_eq!(stage.shared.lock().plan.end(), rests);
    clock.advance(ms(99));
    assert_eq!(
        stage.grbl_state(),
        GrblState::Hold,
        "a second halt changes nothing"
    );
    clock.advance(ms(2));
    let r = stage.reading().unwrap();
    assert_eq!(r.state, StageState::Idle);
    assert!(
        (r.position.x.um() - 6_000.0).abs() <= 0.3125,
        "{:?}",
        r.position
    );
    assert_eq!(states(&events), [StageState::Moving, StageState::Idle]);
    let waited = stage.wait(WAIT, &Cancel::new()).unwrap();
    assert_eq!(waited.position, r.position);
}

#[test]
fn a_jog_runs_to_the_end_of_its_travel_or_until_stopped() {
    let (stage, clock) = manual(VirtualStageConfig::default());
    stage.jog(Velocity::along(Axis::X, 1_000.0)).unwrap();
    clock.advance(secs(1.0));
    let r = stage.reading().unwrap();
    assert_eq!(r.state, StageState::Jogging);
    // 1 s at 1 mm/s, less what it lost speeding up: 2.5 µm.
    assert!(
        (r.position.x.um() - 997.5).abs() <= 0.3125,
        "{:?}",
        r.position
    );
    // Its cancel slows it to rest in 5 ms, jogging until it is.
    stage.stop_jog().unwrap();
    clock.advance(ms(4));
    assert_eq!(stage.grbl_state(), GrblState::Jog);
    clock.advance(ms(2));
    let r = stage.reading().unwrap();
    assert_eq!(r.state, StageState::Idle);
    assert!(
        (r.position.x.um() - 1_000.0).abs() <= 0.3125,
        "{:?}",
        r.position
    );
    // Faster than z goes, it goes at z's fastest, to the end of z's travel, and stops there.
    let start = now(&stage);
    stage.jog(Velocity::along(Axis::Z, -9_000.0)).unwrap();
    let takes = secs(trapezoid(5_000.0, 2_000.0, 20_000.0));
    clock.advance_to(start.saturating_add(takes - ms(1)));
    assert_eq!(stage.reading().unwrap().state, StageState::Jogging);
    clock.advance(ms(2));
    let r = stage.reading().unwrap();
    assert_eq!((r.state, r.position.z), (StageState::Idle, Um(-5_000.0)));
    // At the end already, a jog on outward ends where it starts.
    let events = stage.subscribe();
    stage.jog(Velocity::along(Axis::Z, -100.0)).unwrap();
    assert_eq!(stage.reading().unwrap().position.z, Um(-5_000.0));
    assert_eq!(states(&events), [StageState::Jogging, StageState::Idle]);
}

#[test]
fn homing_moves_z_first_then_x_and_y_then_locates_its_switches() {
    let config = VirtualStageConfig {
        start: at(1_000.0, -2_000.0, 300.0),
        ..VirtualStageConfig::default()
    };
    let (stage, clock) = manual(config);
    stage.home().unwrap();
    // z at the homing speed, kept to its 2 mm/s; then x and y at 5 mm/s, along their line.
    let tz = trapezoid(300.0, 2_000.0, 20_000.0);
    let xy = (1_000.0f64.powi(2) + 2_000.0f64.powi(2)).sqrt();
    let txy = trapezoid(xy, 5_000.0, 200_000.0 * xy / 2_000.0);
    clock.advance(secs(tz / 2.0));
    let r = stage.reading().unwrap();
    assert_eq!(r.state, StageState::Homing);
    assert_eq!((r.position.x, r.position.y), (Um(1_000.0), Um(-2_000.0)));
    assert!(r.position.z.um() < 300.0 && r.position.z.um() > 0.0);
    clock.advance(secs(tz / 2.0 + txy / 2.0));
    let r = stage.reading().unwrap();
    assert_eq!(r.position.z, Um::ZERO, "z first");
    assert!(r.position.x.um() < 1_000.0 && r.position.y.um() > -2_000.0);
    // At home, it locates its switches for a quarter of a second, still homing.
    clock.advance(secs(txy / 2.0) + ms(1));
    let r = stage.reading().unwrap();
    assert_eq!(
        (r.state, r.position),
        (StageState::Homing, StagePos::default())
    );
    clock.advance(ms(248));
    assert_eq!(stage.reading().unwrap().state, StageState::Homing);
    clock.advance(ms(2));
    let r = stage.reading().unwrap();
    assert_eq!(
        (r.state, r.position),
        (StageState::Idle, StagePos::default())
    );
}

#[test]
fn it_is_busy_while_it_moves_and_a_halted_homing_is_left_in_alarm() {
    let (stage, clock) = manual(VirtualStageConfig::default());
    stage.move_to(at(1_000.0, 0.0, 0.0), None).unwrap();
    for busy in [
        stage.move_to(StagePos::default(), None),
        stage.jog(Velocity::along(Axis::Y, 10.0)),
        stage.home(),
    ] {
        let e = busy.unwrap_err();
        assert_eq!(
            (e.kind(), e.message()),
            (ErrorKind::Busy, "the stage is moving")
        );
    }
    finish(&stage, &clock);
    let events = stage.subscribe();
    stage.home().unwrap();
    clock.advance(ms(10));
    stage.halt().unwrap();
    // Reset, it stops dead, in alarm, saying so, but not as an error: the halt was asked for.
    let r = stage.reading().unwrap();
    assert_eq!(r.state, StageState::Alarm);
    let said: Vec<StageEvent> = events.try_iter().collect();
    assert!(
        matches!(
            &said[..],
            [
                StageEvent::State {
                    state: StageState::Homing,
                    ..
                },
                StageEvent::State {
                    state: StageState::Alarm,
                    ..
                }
            ]
        ),
        "{said:?}"
    );
    assert_eq!(stage.truth().alarm, Some(Alarm::HomingReset));
    let e = stage.wait(WAIT, &Cancel::new()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);
    assert_eq!(
        e.message(),
        "the stage is in alarm: its homing was halted (grblHAL's alarm 6); home it"
    );
    let e = stage.move_to(StagePos::default(), None).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);
    stage.jog(Velocity::along(Axis::X, 1.0)).unwrap_err();
    // Homing is the way out.
    stage.home().unwrap();
    let r = finish(&stage, &clock);
    assert_eq!(
        (r.state, r.position),
        (StageState::Idle, StagePos::default())
    );
    assert_eq!(stage.truth().alarm, None);
}

#[test]
fn it_reports_whole_steps_and_ends_its_moves_on_them() {
    let (stage, clock) = manual(worn());
    stage.move_to(at(10.4, 0.2, 3.3), None).unwrap();
    for _ in 0..20 {
        clock.advance(Duration::from_micros(500));
        let r = stage.reading().unwrap();
        assert_eq!(r.position.x.um().fract(), 0.0, "{:?}", r.position);
        assert_eq!((r.position.z.um() * 2.0).fract(), 0.0, "{:?}", r.position);
    }
    let r = finish(&stage, &clock);
    assert_eq!(r.position, at(10.0, 0.3125, 3.5));
    // Its motors stopped there, not only its report: the carriage lags them by half the
    // play in x and z, and is where they are in y, which has none.
    assert_eq!(stage.truth().position, at(7.5, 0.3125, 2.5));
    assert_eq!(
        stage.capabilities().resolution,
        Um(1.0),
        "its coarsest step"
    );
}

#[test]
fn with_play_the_truth_lags_where_the_motors_turn_back_and_compensation_takes_it_up() {
    let (stage, clock) = manual(worn());
    let went = |to: StagePos| {
        stage.move_to(to, None).unwrap();
        finish(&stage, &clock);
        let truth = stage.truth();
        assert_eq!(truth.reported, to);
        truth.position
    };
    // Pushed out, the carriage lags by half x's play; turned back, it leads by half.
    assert_eq!(went(at(100.0, 0.0, 10.0)), at(97.5, 0.0, 9.0));
    assert_eq!(went(at(50.0, 0.0, 0.0)), at(52.5, 0.0, 1.0));
    // Turned back by less than the play, the carriage stays where it was.
    assert_eq!(went(at(54.0, 0.0, 0.0)), at(52.5, 0.0, 1.0));
    // Compensated from below in x, it ends half the play below each target, from either
    // side: where it stops no longer depends on where it came from.
    let up = Backlash {
        x: Um(20.0),
        ..Backlash::NONE
    };
    stage.set_backlash(up).unwrap();
    assert_eq!(went(at(100.0, 0.0, 0.0)).x, Um(97.5));
    assert_eq!(went(at(60.0, 0.0, 0.0)).x, Um(57.5));
    assert_eq!(went(at(65.0, 0.0, 0.0)).x, Um(62.5));
    // Homing takes it home, and its carriage with it.
    stage.home().unwrap();
    finish(&stage, &clock);
    let truth = stage.truth();
    assert_eq!(
        (truth.reported, truth.position),
        (StagePos::default(), StagePos::default())
    );
}

#[test]
fn the_same_commands_at_the_same_times_give_the_same_truth_bit_for_bit() {
    let run = || {
        let (stage, clock) = manual(worn());
        let events = stage.subscribe();
        let mut seen = Vec::new();
        stage.move_to(at(1_234.5, -678.9, 12.3), None).unwrap();
        clock.advance(ms(37));
        seen.push(stage.truth());
        stage.halt().unwrap();
        clock.advance(ms(11));
        seen.push(stage.truth());
        finish(&stage, &clock);
        stage.jog(Velocity::along(Axis::Y, 3_000.0)).unwrap();
        clock.advance(ms(250));
        stage.stop_jog().unwrap();
        seen.push(stage.truth());
        finish(&stage, &clock);
        stage.home().unwrap();
        clock.advance(ms(100));
        seen.push(stage.truth());
        finish(&stage, &clock);
        seen.push(stage.truth());
        (seen, events.try_iter().collect::<Vec<_>>())
    };
    let (seen, said) = run();
    assert_eq!((seen.len(), said.len() >= 6), (5, true), "{said:?}");
    assert_eq!(run(), (seen, said));
}

#[test]
fn truth_at_a_time_ahead_is_where_it_will_be_then() {
    let (stage, clock) = manual(worn());
    stage.move_to(at(2_000.0, 1_000.0, 0.0), None).unwrap();
    let start = now(&stage);
    let ahead: Vec<StageTruth> = [10, 50, 90, 1_000]
        .iter()
        .map(|&n| stage.truth_at(start.saturating_add(ms(n))))
        .collect();
    for (n, then) in [10, 50, 90, 1_000].iter().zip(&ahead) {
        clock.advance_to(start.saturating_add(ms(*n)));
        let truth = stage.truth();
        assert_eq!(
            (truth.reported, truth.position, truth.state),
            (then.reported, then.position, then.state),
            "{n} ms in"
        );
        assert_eq!(truth.at.mono, then.at.mono);
    }
    assert_eq!(ahead[3].state, GrblState::Idle);
    assert_eq!(ahead[0].state, GrblState::Run);
}

/// Starts a wait of `timeout` on `stage`, on a thread of its own: its result comes on the
/// channel, so a wait that never ends fails the test rather than hanging it.
fn waiting(stage: &Arc<VirtualStage>, timeout: Duration) -> Receiver<Result<StageReading>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let stage = stage.clone();
    std::thread::spawn(move || tx.send(stage.wait(timeout, &Cancel::new())));
    rx
}

#[test]
fn a_wait_ends_with_its_motion_on_time_or_runs_out() {
    let (stage, clock) = manual(VirtualStageConfig::default());
    let stage = Arc::new(stage);
    stage.move_to(at(0.0, 5_000.0, 0.0), None).unwrap();
    let waited = waiting(&stage, WAIT);
    // The motion's thread and the wait, both waiting on the clock.
    assert!(clock.wait_for_waiters(2, SAFETY));
    let end = stage.shared.lock().plan.end();
    clock.advance_to(end);
    let r = waited.recv_timeout(SAFETY).expect("the wait ends").unwrap();
    assert_eq!(
        (r.state, r.position, r.at.mono),
        (StageState::Idle, at(0.0, 5_000.0, 0.0), end)
    );
    // A wait on a jog runs out, saying it still jogs.
    stage.jog(Velocity::along(Axis::X, 10.0)).unwrap();
    let waited = waiting(&stage, secs(1.0));
    assert!(clock.wait_for_waiters(2, SAFETY));
    clock.advance(secs(1.0));
    let e = waited
        .recv_timeout(SAFETY)
        .expect("the wait runs out")
        .unwrap_err();
    assert_eq!(
        (e.kind(), e.message()),
        (ErrorKind::Timeout, "the stage was still jogging after 1s")
    );
}

#[test]
fn its_events_come_on_time_without_anyone_reading() {
    let (stage, clock) = manual(VirtualStageConfig::default());
    let events = stage.subscribe();
    stage.move_to(at(500.0, 0.0, 0.0), None).unwrap();
    assert!(clock.wait_for_waiters(1, SAFETY));
    let end = stage.shared.lock().plan.end();
    clock.advance_to(end);
    let said: Vec<StageEvent> = (0..2)
        .map(|_| events.recv_timeout(SAFETY).expect("an event"))
        .collect();
    assert_eq!(
        said,
        [
            StageEvent::State {
                state: StageState::Moving,
                position: StagePos::default()
            },
            StageEvent::State {
                state: StageState::Idle,
                position: at(500.0, 0.0, 0.0)
            }
        ]
    );
}

#[test]
fn dropping_the_stage_lets_its_motions_thread_go() {
    let (stage, clock) = manual(VirtualStageConfig::default());
    stage.jog(Velocity::along(Axis::X, 1.0)).unwrap();
    assert!(clock.wait_for_waiters(1, SAFETY));
    drop(stage);
    let host = SystemClock::new();
    let cancel = Cancel::new();
    while clock.waiting() > 0 {
        assert!(
            host.now().as_duration() < SAFETY,
            "its thread is still waiting"
        );
        let _ = host.wait_for(ms(1), &cancel);
    }
}

#[test]
fn each_fault_comes_when_asked() {
    let (stage, clock) = manual(VirtualStageConfig::default());
    let events = stage.subscribe();
    // A refused move changes nothing, and says nothing; the next goes.
    stage.inject(StageFault::RefuseMove);
    let e = stage.move_to(at(100.0, 0.0, 0.0), None).unwrap_err();
    assert_eq!(
        (e.kind(), e.message()),
        (ErrorKind::Hardware, "the stage refused to move")
    );
    assert!(events.try_iter().next().is_none());
    stage.move_to(at(100.0, 0.0, 0.0), None).unwrap();
    finish(&stage, &clock);
    events.try_iter().for_each(drop);
    // A stall: its motors stop dead halfway through its time, in alarm, a motor fault.
    stage.inject(StageFault::Stall);
    let start = now(&stage);
    stage.move_to(at(1_100.0, 0.0, 0.0), None).unwrap();
    let whole = Profile::new(
        at(100.0, 0.0, 0.0),
        at(1_100.0, 0.0, 0.0),
        None,
        &stage.config().limits(),
    )
    .unwrap()
    .duration();
    let r = finish(&stage, &clock);
    assert_eq!(now(&stage), start.saturating_add(whole / 2));
    assert_eq!(r.state, StageState::Alarm);
    assert!(r.position.x.um() > 100.0 && r.position.x.um() < 1_100.0);
    assert_eq!(
        errors(&events),
        ["the stage is in alarm: it stalled, a motor fault (grblHAL's alarm 17)"]
    );
    assert_eq!(stage.truth().alarm, Some(Alarm::MotorFault));
    stage.home().unwrap();
    finish(&stage, &clock);
    // Past the controller's soft limits: in alarm at once, where it was, the move not begun.
    stage.inject(StageFault::SoftLimit);
    let events = stage.subscribe();
    stage.move_to(at(0.0, 100.0, 0.0), None).unwrap();
    let r = stage.reading().unwrap();
    assert_eq!(
        (r.state, r.position),
        (StageState::Alarm, StagePos::default())
    );
    let said: Vec<StageEvent> = events.try_iter().collect();
    assert!(
        matches!(&said[..], [StageEvent::Error { message, .. }, StageEvent::State { state: StageState::Alarm, .. }] if message.contains("soft limits (grblHAL's alarm 2)")),
        "{said:?}"
    );
    stage.home().unwrap();
    finish(&stage, &clock);
    // A hard limit mid-move: stopped dead, in alarm.
    stage.move_to(at(5_000.0, 0.0, 0.0), None).unwrap();
    clock.advance(ms(100));
    let there = stage.reading().unwrap().position;
    stage.inject(StageFault::HardLimit);
    clock.advance(ms(100));
    let r = stage.reading().unwrap();
    assert_eq!((r.state, r.position), (StageState::Alarm, there));
    assert_eq!(stage.truth().alarm, Some(Alarm::HardLimit));
    stage.home().unwrap();
    finish(&stage, &clock);
    // Gone mid-move: stopped, and every call that needs it fails, while its capabilities
    // and backlash still answer.
    let events = stage.subscribe();
    stage.move_to(at(0.0, 0.0, 1_000.0), None).unwrap();
    clock.advance(ms(100));
    stage.inject(StageFault::Disconnect);
    // Each is called only once the one before has failed, and the wait is given no time: a
    // stage that missed the disconnection fails here, where a wait on this clock would
    // block.
    let calls: [(&str, &dyn Fn() -> Result<()>); 8] = [
        ("reading", &|| stage.reading().map(drop)),
        ("move_to", &|| stage.move_to(StagePos::default(), None)),
        ("jog", &|| stage.jog(Velocity::along(Axis::X, 1.0))),
        ("stop_jog", &|| stage.stop_jog()),
        ("halt", &|| stage.halt()),
        ("home", &|| stage.home()),
        ("wait", &|| {
            stage.wait(Duration::ZERO, &Cancel::new()).map(drop)
        }),
        ("set_backlash", &|| stage.set_backlash(Backlash::NONE)),
    ];
    for (call, make) in calls {
        let e = make().expect_err(call);
        assert_eq!(
            (e.kind(), e.message()),
            (ErrorKind::Hardware, "the stage is disconnected"),
            "{call}"
        );
    }
    assert_eq!(stage.capabilities().model, crate::config::MODEL);
    assert_eq!(stage.backlash(), Backlash::NONE);
    let truth = stage.truth();
    assert!(!truth.connected && truth.reported.z.um() > 0.0);
    clock.advance(ms(500));
    assert_eq!(stage.truth().reported, truth.reported, "it stopped");
    // Back, in alarm, as it can't vouch for where it is; homing brings it out.
    stage.inject(StageFault::Reconnect);
    let said: Vec<StageEvent> = events.try_iter().collect();
    assert!(
        matches!(
            &said[..],
            [
                StageEvent::State {
                    state: StageState::Moving,
                    ..
                },
                StageEvent::Disconnected { .. },
                StageEvent::Reconnected { .. },
                StageEvent::State {
                    state: StageState::Alarm,
                    ..
                }
            ]
        ),
        "{said:?}"
    );
    assert_eq!(stage.truth().alarm, Some(Alarm::HomingRequired));
    assert_eq!(stage.reading().unwrap().state, StageState::Alarm);
    stage.home().unwrap();
    assert_eq!(finish(&stage, &clock).state, StageState::Idle);
}

/// A stage that shows `fault` as soon as each move has set off: how the suite meets a fault
/// that comes during a move.
struct Midway {
    stage: VirtualStage,
    fault: StageFault,
}

impl Stage for Midway {
    fn capabilities(&self) -> StageCapabilities {
        self.stage.capabilities()
    }
    fn reading(&self) -> Result<StageReading> {
        self.stage.reading()
    }
    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        self.stage.move_to(target, speed)?;
        self.stage.inject(self.fault);
        Ok(())
    }
    fn jog(&self, velocity: Velocity) -> Result<()> {
        self.stage.jog(velocity)
    }
    fn stop_jog(&self) -> Result<()> {
        self.stage.stop_jog()
    }
    fn halt(&self) -> Result<()> {
        self.stage.halt()
    }
    fn home(&self) -> Result<()> {
        self.stage.home()
    }
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        self.stage.wait(timeout, cancel)
    }
    fn backlash(&self) -> Backlash {
        self.stage.backlash()
    }
    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        self.stage.set_backlash(backlash)
    }
    fn subscribe(&self) -> Receiver<StageEvent> {
        self.stage.subscribe()
    }
}

/// A stage on the host's clock that shows `fault` before the suite's check.
fn faulty(fault: StageFault) -> VirtualStage {
    let stage = system(VirtualStageConfig::default());
    stage.inject(fault);
    stage
}

fn midway(fault: StageFault) -> Midway {
    Midway {
        stage: system(VirtualStageConfig::default()),
        fault,
    }
}

#[test]
#[should_panic(expected = "after a move, a wait: the stage is in alarm: it stalled, a motor fault")]
fn the_suite_sees_a_stall() {
    contract::a_move_ends_where_it_was_sent(&faulty(StageFault::Stall), WAIT);
}

#[test]
#[should_panic(expected = "a move: Error { kind: Hardware, message: \"the stage refused to move\"")]
fn the_suite_sees_a_refused_move() {
    contract::a_move_ends_where_it_was_sent(&faulty(StageFault::RefuseMove), WAIT);
}

#[test]
#[should_panic(
    expected = "a reading: Error { kind: Hardware, message: \"the stage is disconnected\""
)]
fn the_suite_sees_a_disconnection() {
    contract::capabilities_are_sound(&faulty(StageFault::Disconnect));
}

#[test]
#[should_panic(expected = "after a move, a wait: the stage is disconnected")]
fn the_suite_sees_a_disconnection_mid_move() {
    contract::a_move_ends_where_it_was_sent(&midway(StageFault::Disconnect), WAIT);
}

#[test]
#[should_panic(
    expected = "after a move, a wait: the stage is in alarm: its target was past its soft limits"
)]
fn the_suite_sees_a_soft_limit() {
    contract::a_move_ends_where_it_was_sent(&faulty(StageFault::SoftLimit), WAIT);
}

#[test]
#[should_panic(expected = "after a move, a wait: the stage is in alarm: it hit a hard limit")]
fn the_suite_sees_a_hard_limit_mid_move() {
    contract::a_move_ends_where_it_was_sent(&midway(StageFault::HardLimit), WAIT);
}

#[test]
fn a_stage_it_cant_make_is_refused_naming_why() {
    let mut config = VirtualStageConfig::default();
    config.axes[1] = VirtualAxis {
        travel: Span {
            min: 1.0,
            max: -1.0,
        },
        ..config.axes[1]
    };
    let e = VirtualStage::new(Arc::new(ManualClock::default()), config).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert!(e.message().contains("y: a travel from 1 to -1 µm"), "{e}");
}

#[test]
fn its_home_and_start_are_on_whole_steps_and_it_may_start_in_alarm() {
    let config = VirtualStageConfig {
        home: at(0.2, 0.0, 0.0),
        start: at(10.1, 0.0, 0.0),
        starts_in_alarm: true,
        ..VirtualStageConfig::default()
    };
    let (stage, clock) = manual(config);
    assert_eq!(stage.config().home, at(0.3125, 0.0, 0.0));
    assert_eq!(stage.capabilities().home, Some(at(0.3125, 0.0, 0.0)));
    let r = stage.reading().unwrap();
    assert_eq!(
        (r.state, r.position),
        (StageState::Alarm, at(10.0, 0.0, 0.0))
    );
    assert_eq!(stage.truth().alarm, Some(Alarm::HomingRequired));
    let e = stage.wait(WAIT, &Cancel::new()).unwrap_err();
    assert!(e.message().contains("grblHAL's alarm 11"), "{e}");
    stage.home().unwrap();
    let r = finish(&stage, &clock);
    assert_eq!(
        (r.state, r.position),
        (StageState::Idle, at(0.3125, 0.0, 0.0))
    );
}

// Its conditions, for calibration to find (P3.08).

/// The default stage with `change` made to it.
fn with(change: impl FnOnce(&mut VirtualStageConfig)) -> VirtualStageConfig {
    let mut config = VirtualStageConfig::default();
    change(&mut config);
    config
}

/// The default stage, x's end of travel from -100 to 200 µm.
fn ended() -> VirtualStageConfig {
    with(|c| {
        c.axes[0].end = Some(Span {
            min: -100.0,
            max: 200.0,
        })
    })
}

#[test]
fn the_simulated_stage_keeps_the_hals_contract_with_each_condition_on() {
    // None of them shows in what it says, so the HAL's suite sees the stage it always did.
    let reversed = with(|c| {
        c.axes[0].reversed = true;
        c.axes[2].reversed = true;
    });
    let creeping = with(|c| c.axes[1].creep_um_min = 5.0);
    for config in [ended(), reversed, creeping] {
        contract::all(&|| Box::new(system(config.clone())), WAIT);
    }
}

#[test]
fn an_end_of_travel_holds_the_carriage_while_its_motors_count_on_with_no_alarm() {
    let (stage, clock) = manual(ended());
    let events = stage.subscribe();
    stage.move_to(at(500.0, 0.0, 0.0), None).unwrap();
    // On its way, it follows its motors until its end, and stays there.
    let start = now(&stage);
    let end = stage.shared.lock().plan.end();
    let mut held_from = None;
    for k in 1..=50u32 {
        let t = start.saturating_add(end.saturating_since(start) * k / 50);
        let then = stage.truth_at(t);
        let motor = stage.shared.lock().plan.position(t).x.um();
        if motor <= 200.0 {
            assert_eq!((then.position.x.um(), then.at_end[0]), (motor, false));
        } else {
            assert_eq!((then.position.x.um(), then.at_end[0]), (200.0, true));
            held_from.get_or_insert(k);
        }
    }
    assert!(held_from.is_some_and(|k| k < 50), "{held_from:?}");
    // Its motors are where they were sent, and say so; it is idle, in no alarm.
    let r = finish(&stage, &clock);
    assert_eq!(
        (r.position, r.state),
        (at(500.0, 0.0, 0.0), StageState::Idle)
    );
    stage.wait(WAIT, &Cancel::new()).unwrap();
    let truth = stage.truth();
    assert_eq!(truth.reported, at(500.0, 0.0, 0.0));
    assert_eq!(truth.position, at(200.0, 0.0, 0.0));
    assert_eq!((truth.at_end, truth.alarm), ([true, false, false], None));
    assert!(errors(&events).is_empty(), "no error said");
    // Back to 300, its motors still past the end: it stays. Back to 150: it follows.
    for (to, truly, held) in [(300.0, 200.0, true), (150.0, 150.0, false)] {
        stage.move_to(at(to, 0.0, 0.0), None).unwrap();
        finish(&stage, &clock);
        let truth = stage.truth();
        assert_eq!(
            (truth.position.x.um(), truth.at_end[0]),
            (truly, held),
            "{to}"
        );
    }
    // Its other end holds it too.
    stage.move_to(at(-2_000.0, 0.0, 0.0), None).unwrap();
    finish(&stage, &clock);
    assert_eq!(stage.truth().position.x.um(), -100.0);
}

#[test]
fn an_axis_that_runs_the_other_way_moves_its_carriage_against_its_count_about_its_home() {
    let config = with(|c| {
        c.axes[0].reversed = true;
        c.axes[2].reversed = true;
        c.home = at(0.0, 0.0, 100.0);
        c.start = at(0.0, 0.0, 100.0);
    });
    let (stage, clock) = manual(config);
    assert_eq!(
        stage.truth().position,
        at(0.0, 0.0, 100.0),
        "at its home, as it says"
    );
    stage.move_to(at(1_000.0, 500.0, 160.0), None).unwrap();
    let r = finish(&stage, &clock);
    assert_eq!(r.position, at(1_000.0, 500.0, 160.0));
    // x the other way about 0; y its own way; z the other way about 100.
    assert_eq!(stage.truth().position, at(-1_000.0, 500.0, 40.0));
    stage.home().unwrap();
    finish(&stage, &clock);
    assert_eq!(stage.truth().position, at(0.0, 0.0, 100.0));
}

#[test]
fn an_axis_creeps_on_the_clock_and_each_homing_finds_where_it_is() {
    let config = with(|c| {
        c.axes[1].creep_um_min = 2.0;
        c.axes[2].creep_um_min = -0.5;
    });
    let (stage, clock) = manual(config);
    clock.advance(Duration::from_secs(180));
    // Three minutes on, still: 6 µm on in y and 1.5 back in z; its motors where they were.
    let truth = stage.truth();
    assert_eq!(truth.reported, at(0.0, 0.0, 0.0));
    assert_eq!(truth.position, at(0.0, 6.0, -1.5));
    // It creeps from where its moves take it.
    stage.move_to(at(0.0, 1_000.0, 0.0), None).unwrap();
    let r = finish(&stage, &clock);
    let minutes = r.at.mono.saturating_since(MonoTime::ZERO).as_secs_f64() / 60.0;
    let truth = stage.truth();
    assert!(
        (truth.position.y.um() - (1_000.0 + 2.0 * minutes)).abs() < 1e-9,
        "{truth:?}"
    );
    // A homing ends where its switches are: its creep starts again from there.
    stage.home().unwrap();
    let homed = finish(&stage, &clock).at.mono;
    let ahead = stage.truth_at(homed);
    assert_eq!(ahead.position, at(0.0, 0.0, 0.0), "{ahead:?}");
    clock.advance(Duration::from_secs(60));
    assert_eq!(stage.truth().position, at(0.0, 2.0, -0.5));
}

#[test]
fn a_homing_cut_short_finds_nothing_and_its_creep_goes_on() {
    let (stage, clock) = manual(with(|c| c.axes[0].creep_um_min = 6.0));
    stage.move_to(at(3_000.0, 0.0, 0.0), None).unwrap();
    finish(&stage, &clock);
    stage.home().unwrap();
    clock.advance(ms(20));
    stage.halt().unwrap();
    clock.advance(Duration::from_secs(10));
    let truth = stage.truth();
    let t = truth.at.mono;
    let minutes = t.saturating_since(MonoTime::ZERO).as_secs_f64() / 60.0;
    // Its play alone puts it where its motors stopped: the rest is its creep, from its start.
    let carriage = stage.shared.lock().plan.carriage(t);
    let crept = truth.position.x.um() - carriage.x.um();
    assert!(
        (crept - 6.0 * minutes).abs() < 1e-9,
        "{crept} after {minutes} minutes"
    );
    assert_eq!(truth.alarm, Some(Alarm::HomingReset));
}
