//! The stage's contract suite: what any stage must do, as checks that panic with what went
//! wrong. Each stage's tests run [`all`]: the fake now, the virtual stage and the grblHAL
//! driver later. The checks move each axis a little from where it is.
//!
//! A suite runs on the stage's own time, as a real stage has no other. It never sleeps for a
//! set time: it waits through [`Stage::wait`], or polls for what it waits for, with a safety
//! net on a [`SystemClock`]; where a check watches over a span, as for a stage that must stay
//! put, the span is on the stage's clock, by its readings' timestamps.

use crate::stage::{
    Axis, Backlash, Stage, StageCapabilities, StageEvent, StageReading, StageState, Velocity,
};
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, StagePos, SystemClock, Um};

/// How long the suite waits for anything, in the host's time, before it fails.
const WAIT: Duration = Duration::from_secs(30);
/// How often it looks again, while it polls.
const POLL: Duration = Duration::from_millis(1);
/// How long, by the stage's clock, a still stage must stay put.
const SETTLE: Duration = Duration::from_millis(50);
/// How far the suite moves each axis, in µm: within any stage's travel.
const STEP: f64 = 100.0;
/// A speed any stage goes at, in µm/s, slow enough to be stopped partway.
const SLOW: f64 = 100.0;

/// Every check, each on a fresh stage from `make`.
pub fn all(make: &dyn Fn() -> Box<dyn Stage>) {
    capabilities_are_sound(&*make());
    a_move_ends_where_it_was_sent(&*make());
    a_move_by_is_relative(&*make());
    targets_beyond_the_travel_are_refused(&*make());
    a_halt_stills_a_move(&*make());
    a_jog_runs_until_stopped(&*make());
    homing_takes_it_home(&*make());
    backlash_is_kept_and_its_moves_end_on_target(&*make());
    halting_a_still_stage_does_nothing(&*make());
}

/// The kind of error `result` is, if it is one.
fn kind<T>(result: tetera_core::Result<T>) -> Option<ErrorKind> {
    result.err().map(|e| e.kind())
}

/// What `what` gives once it gives something, polling; a panic naming `waiting_for` if it
/// gives nothing for [`WAIT`].
fn until<T>(waiting_for: &str, mut what: impl FnMut() -> Option<T>) -> T {
    let host = SystemClock::new();
    let cancel = Cancel::new();
    loop {
        if let Some(t) = what() {
            return t;
        }
        assert!(
            host.now().as_duration() < WAIT,
            "{waiting_for}: not after {WAIT:?}"
        );
        // Only a poll's interval: what ends the wait is what it waits for.
        let _ = host.wait_for(POLL, &cancel);
    }
}

/// Ready to move, homed first if it is in alarm: its reading then.
fn ready(stage: &dyn Stage) -> StageReading {
    let reading = stage.reading().expect("a reading");
    if reading.state != StageState::Alarm {
        return reading;
    }
    stage.home().expect("homing, out of alarm");
    stage.wait(WAIT).expect("homed")
}

/// `STEP` from `here` along each axis, back where its travel ends.
fn step_from(caps: &StageCapabilities, here: StagePos) -> StagePos {
    Axis::ALL.iter().fold(here, |pos, &axis| {
        let travel = caps.axis(axis).expect("an axis").travel;
        let from = axis.of(&here).um();
        let to = if from + STEP <= travel.max {
            from + STEP
        } else {
            from - STEP
        };
        axis.with(pos, Um(to))
    })
}

/// The end of x's travel farther from `here`.
fn far_x(caps: &StageCapabilities, here: &StagePos) -> f64 {
    let travel = caps.axis(Axis::X).expect("x").travel;
    if here.x.um() - travel.min > travel.max - here.x.um() {
        travel.min
    } else {
        travel.max
    }
}

/// Whether `a` is within the stage's resolution of `b` along each axis.
fn close(caps: &StageCapabilities, a: &StagePos, b: &StagePos) -> bool {
    Axis::ALL
        .iter()
        .all(|axis| (axis.of(a) - axis.of(b)).abs() <= caps.resolution)
}

/// Still, and staying put for [`SETTLE`] of the stage's time: its last reading.
fn stays_put(stage: &dyn Stage, after: &str) -> StageReading {
    let first = stage.reading().expect("a reading");
    assert!(first.state.is_still(), "{after}, still: {:?}", first.state);
    until(&format!("{after}, {SETTLE:?} by the stage's clock"), || {
        let then = stage.reading().expect("another reading");
        assert!(then.state.is_still(), "{after}, still: {:?}", then.state);
        assert_eq!(then.position, first.position, "{after}, it stays put");
        assert!(then.at.mono >= first.at.mono, "readings in time order");
        (then.at.mono.saturating_since(first.at.mono) >= SETTLE).then_some(then)
    })
}

/// It has x, y and z; home and where it is are within its travel; its capabilities survive
/// JSON.
pub fn capabilities_are_sound(stage: &dyn Stage) {
    let caps = stage.capabilities();
    for axis in Axis::ALL {
        assert!(
            caps.axis(axis).is_ok(),
            "a stage has x, y and z: no {axis:?}"
        );
    }
    if let Some(home) = caps.home {
        caps.check_target(&home).expect("home is within the travel");
    }
    let json = serde_json::to_string(&caps).expect("capabilities are JSON");
    assert_eq!(
        serde_json::from_str::<StageCapabilities>(&json).expect("and back"),
        caps
    );
    let reading = stage.reading().expect("a reading");
    caps.check_target(&reading.position)
        .expect("it is within its travel");
}

/// A move ends where it was sent, idle, and stays there; it says it set off and arrived.
pub fn a_move_ends_where_it_was_sent(stage: &dyn Stage) {
    let caps = stage.capabilities();
    let here = ready(stage).position;
    let events = stage.subscribe();
    let target = step_from(&caps, here);
    stage.move_to(target, None).expect("a move");
    let end = stage.wait(WAIT).expect("the move ends");
    assert!(
        close(&caps, &end.position, &target),
        "a move ends where it was sent, {target:?}, not {:?}",
        end.position
    );
    assert_eq!(end.state, StageState::Idle, "idle at its end");
    stays_put(stage, "after a move");
    let seen: Vec<StageEvent> = events.try_iter().collect();
    assert!(
        matches!(
            seen.first(),
            Some(StageEvent::State {
                state: StageState::Moving,
                ..
            })
        ),
        "it says it set off: {seen:?}"
    );
    assert!(
        matches!(seen.last(), Some(StageEvent::State { state: StageState::Idle, position }) if close(&caps, position, &target)),
        "it says it arrived: {seen:?}"
    );
}

/// A move by a displacement ends that far from where it began.
pub fn a_move_by_is_relative(stage: &dyn Stage) {
    let caps = stage.capabilities();
    let start = step_from(&caps, ready(stage).position);
    stage.move_to(start, None).expect("a move");
    let here = stage.wait(WAIT).expect("the move ends").position;
    let target = step_from(&caps, here);
    let delta = StagePos::new(target.x - here.x, target.y - here.y, target.z - here.z);
    stage.move_by(delta, None).expect("a move by");
    let end = stage.wait(WAIT).expect("it ends").position;
    assert!(
        close(&caps, &end, &target),
        "a move by {delta:?} from {here:?} ends at {target:?}, not {end:?}"
    );
}

/// A target beyond the travel, a speed at or below zero, or a jog that doesn't move, is
/// refused, and nothing moves.
pub fn targets_beyond_the_travel_are_refused(stage: &dyn Stage) {
    let caps = stage.capabilities();
    let before = ready(stage);
    for axis in Axis::ALL {
        let travel = caps.axis(axis).expect("an axis").travel;
        for beyond in [travel.max.next_up(), travel.min.next_down(), f64::NAN] {
            assert_eq!(
                kind(stage.move_to(axis.with(before.position, Um(beyond)), None)),
                Some(ErrorKind::InvalidArgument),
                "{axis:?} to {beyond} µm, beyond its travel"
            );
        }
    }
    for speed in [0.0, -SLOW, f64::NAN] {
        assert_eq!(
            kind(stage.move_to(before.position, Some(speed))),
            Some(ErrorKind::InvalidArgument),
            "a move at {speed} µm/s"
        );
    }
    for velocity in [Velocity::default(), Velocity::along(Axis::X, f64::NAN)] {
        assert_eq!(
            kind(stage.jog(velocity)),
            Some(ErrorKind::InvalidArgument),
            "a jog at {velocity:?}"
        );
    }
    let after = stays_put(stage, "after refusals");
    assert_eq!(
        after.position, before.position,
        "a refused move changes nothing"
    );
}

/// Once `halt` returns, the stage is still, wherever the move had got to.
pub fn a_halt_stills_a_move(stage: &dyn Stage) {
    let caps = stage.capabilities();
    let here = ready(stage).position;
    let far = Axis::X.with(here, Um(far_x(&caps, &here)));
    stage.move_to(far, Some(SLOW)).expect("a slow move");
    until("the slow move under way", || {
        (stage.reading().expect("a reading").position != here).then_some(())
    });
    stage.halt().expect("a halt");
    stays_put(stage, "after a halt");
    stage.wait(WAIT).expect("nothing to wait for");
}

/// A jog moves until it is stopped, refusing a move meanwhile.
pub fn a_jog_runs_until_stopped(stage: &dyn Stage) {
    let caps = stage.capabilities();
    let here = ready(stage).position;
    let speed = (far_x(&caps, &here) - here.x.um()).signum() * SLOW;
    stage.jog(Velocity::along(Axis::X, speed)).expect("a jog");
    let jogging = until("the jog under way", || {
        let r = stage.reading().expect("a reading");
        (r.position.x != here.x).then_some(r)
    });
    assert_eq!(jogging.state, StageState::Jogging, "it jogs");
    assert_eq!(
        kind(stage.move_to(here, None)),
        Some(ErrorKind::Busy),
        "a move while jogging"
    );
    stage.stop_jog().expect("the jog stops");
    let after = stays_put(stage, "after a jog");
    assert_eq!(after.state, StageState::Idle, "idle after a jog");
}

/// Homing ends at home, idle; a stage that doesn't home refuses to.
pub fn homing_takes_it_home(stage: &dyn Stage) {
    let caps = stage.capabilities();
    let Some(home) = caps.home else {
        assert!(stage.home().is_err(), "a stage that doesn't home refuses");
        return;
    };
    stage
        .move_to(step_from(&caps, ready(stage).position), None)
        .expect("a move away");
    stage.wait(WAIT).expect("moved away");
    stage.home().expect("homing");
    let homed = stage.wait(WAIT).expect("homed");
    assert!(
        close(&caps, &homed.position, &home),
        "homing ends at home, {home:?}, not {:?}",
        homed.position
    );
    assert_eq!(homed.state, StageState::Idle, "idle once homed");
}

/// The backlash it is set to is kept, one it can't take is refused, and compensated moves
/// end where they were sent, either way along each axis. It is set back as it was.
pub fn backlash_is_kept_and_its_moves_end_on_target(stage: &dyn Stage) {
    let caps = stage.capabilities();
    let was = stage.backlash();
    let here = ready(stage).position;
    let set = Backlash {
        x: Um(STEP / 4.0),
        y: Um(-STEP / 4.0),
        z: Um(STEP / 4.0),
    };
    stage.set_backlash(set).expect("a backlash");
    assert_eq!(stage.backlash(), set, "the backlash is kept");
    let z = caps.axis(Axis::Z).expect("z").travel;
    for bad in [
        Backlash {
            x: Um(f64::NAN),
            ..set
        },
        Backlash {
            z: Um(z.max - z.min + 1.0),
            ..set
        },
    ] {
        assert_eq!(
            kind(stage.set_backlash(bad)),
            Some(ErrorKind::InvalidArgument),
            "a backlash of {bad:?}"
        );
    }
    assert_eq!(stage.backlash(), set, "a refused backlash changes nothing");
    for target in [step_from(&caps, here), here] {
        stage.move_to(target, None).expect("a compensated move");
        let end = stage.wait(WAIT).expect("it ends").position;
        assert!(
            close(&caps, &end, &target),
            "a compensated move ends where it was sent, {target:?}, not {end:?}"
        );
    }
    stage.set_backlash(was).expect("the backlash as it was");
}

/// Halting a still stage, or stopping a jog that isn't there, does nothing and isn't an
/// error.
pub fn halting_a_still_stage_does_nothing(stage: &dyn Stage) {
    let before = ready(stage);
    stage.halt().expect("nothing to halt");
    stage.stop_jog().expect("no jog to stop");
    let after = stays_put(stage, "after halting a still stage");
    assert_eq!(after.position, before.position, "nothing moved");
}

#[cfg(test)]
mod tests {
    //! The suite's own tests: a stage flawed on purpose, in one way for each check, fails it.
    use super::*;
    use crate::fake::stage::{FakeStage, Pace, StageFault};
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};
    use tetera_core::{Error, Result};

    /// What is wrong with a flawed stage.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Flaw {
        /// It has no z axis.
        NoZ,
        /// `wait` reports a move finished before it is.
        ReportsDoneEarly,
        /// It says nothing.
        Silent,
        /// It takes a move by a displacement as a move to it.
        MovesByAsTo,
        /// It moves to the end of its travel when sent beyond it.
        Clamps,
        /// `halt` doesn't.
        HaltIgnored,
        /// `stop_jog` doesn't.
        StopJogIgnored,
        /// Homing does nothing.
        HomingIgnored,
        /// It forgets the backlash it is set to.
        ForgetsBacklash,
        /// Halting it when it is still is an error.
        FailsToHaltWhenStill,
    }

    /// The timed fake stage, with a flaw.
    struct Flawed {
        stage: FakeStage,
        flaw: Flaw,
    }

    fn flawed(flaw: Flaw) -> Flawed {
        Flawed {
            stage: FakeStage::new(Arc::new(SystemClock::new()), Pace::Timed),
            flaw,
        }
    }

    impl Stage for Flawed {
        fn capabilities(&self) -> StageCapabilities {
            let mut caps = self.stage.capabilities();
            if self.flaw == Flaw::NoZ {
                caps.axes.retain(|a| a.axis != Axis::Z);
            }
            caps
        }

        fn reading(&self) -> Result<StageReading> {
            self.stage.reading()
        }

        fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
            if self.flaw != Flaw::Clamps {
                return self.stage.move_to(target, speed);
            }
            let caps = self.stage.capabilities();
            let clamped = Axis::ALL.iter().fold(target, |pos, &axis| {
                let travel = caps.axis(axis).expect("an axis").travel;
                let v = axis.of(&pos).um();
                let v = if v.is_nan() { travel.min } else { v };
                axis.with(pos, Um(v.clamp(travel.min, travel.max)))
            });
            self.stage.move_to(clamped, speed)
        }

        fn move_by(&self, delta: StagePos, speed: Option<f64>) -> Result<()> {
            if self.flaw == Flaw::MovesByAsTo {
                return self.stage.move_to(delta, speed);
            }
            self.stage.move_by(delta, speed)
        }

        fn jog(&self, velocity: Velocity) -> Result<()> {
            self.stage.jog(velocity)
        }

        fn stop_jog(&self) -> Result<()> {
            if self.flaw == Flaw::StopJogIgnored {
                return Ok(());
            }
            self.stage.stop_jog()
        }

        fn halt(&self) -> Result<()> {
            match self.flaw {
                Flaw::HaltIgnored => Ok(()),
                Flaw::FailsToHaltWhenStill if self.reading()?.state.is_still() => {
                    Err(Error::invalid_argument("the stage isn't moving"))
                }
                _ => self.stage.halt(),
            }
        }

        fn home(&self) -> Result<()> {
            if self.flaw == Flaw::HomingIgnored {
                return Ok(());
            }
            self.stage.home()
        }

        fn wait(&self, timeout: Duration) -> Result<StageReading> {
            if self.flaw != Flaw::ReportsDoneEarly {
                return self.stage.wait(timeout);
            }
            Ok(StageReading {
                state: StageState::Idle,
                ..self.stage.reading()?
            })
        }

        fn backlash(&self) -> Backlash {
            if self.flaw == Flaw::ForgetsBacklash {
                return Backlash::NONE;
            }
            self.stage.backlash()
        }

        fn set_backlash(&self, backlash: Backlash) -> Result<()> {
            self.stage.set_backlash(backlash)
        }

        fn subscribe(&self) -> Receiver<StageEvent> {
            if self.flaw == Flaw::Silent {
                return channel().1;
            }
            self.stage.subscribe()
        }
    }

    fn instant() -> FakeStage {
        FakeStage::new(Arc::new(SystemClock::new()), Pace::Instant)
    }

    #[test]
    fn the_suite_homes_a_stage_in_alarm_first() {
        all(&|| {
            let stage = instant();
            stage.inject(StageFault::Alarm);
            Box::new(stage)
        });
    }

    #[test]
    fn the_suite_works_from_the_far_end_of_the_travel() {
        all(&|| {
            let stage = instant();
            let caps = stage.capabilities();
            let far = Axis::ALL.iter().fold(StagePos::default(), |pos, &axis| {
                axis.with(pos, Um(caps.axis(axis).unwrap().travel.max))
            });
            stage.move_to(far, None).unwrap();
            Box::new(stage)
        });
    }

    #[test]
    #[should_panic(expected = "nothing to halt")]
    fn the_suite_runs_every_check_to_the_last() {
        all(&|| Box::new(flawed(Flaw::FailsToHaltWhenStill)));
    }

    #[test]
    #[should_panic(expected = "a stage has x, y and z")]
    fn a_stage_without_z_fails() {
        capabilities_are_sound(&flawed(Flaw::NoZ));
    }

    #[test]
    #[should_panic(expected = "a move ends where it was sent")]
    fn a_stage_that_reports_a_move_done_early_fails() {
        a_move_ends_where_it_was_sent(&flawed(Flaw::ReportsDoneEarly));
    }

    #[test]
    #[should_panic(expected = "it says it set off")]
    fn a_silent_stage_fails() {
        a_move_ends_where_it_was_sent(&flawed(Flaw::Silent));
    }

    #[test]
    #[should_panic(expected = "a move by")]
    fn a_stage_that_moves_by_as_to_fails() {
        a_move_by_is_relative(&flawed(Flaw::MovesByAsTo));
    }

    #[test]
    #[should_panic(expected = "beyond its travel")]
    fn a_stage_that_clamps_its_targets_fails() {
        targets_beyond_the_travel_are_refused(&flawed(Flaw::Clamps));
    }

    #[test]
    #[should_panic(expected = "after a halt, still")]
    fn a_stage_that_doesnt_halt_fails() {
        a_halt_stills_a_move(&flawed(Flaw::HaltIgnored));
    }

    #[test]
    #[should_panic(expected = "after a jog, still")]
    fn a_stage_that_doesnt_stop_jogging_fails() {
        a_jog_runs_until_stopped(&flawed(Flaw::StopJogIgnored));
    }

    #[test]
    #[should_panic(expected = "homing ends at home")]
    fn a_stage_that_doesnt_home_fails() {
        homing_takes_it_home(&flawed(Flaw::HomingIgnored));
    }

    #[test]
    #[should_panic(expected = "the backlash is kept")]
    fn a_stage_that_forgets_its_backlash_fails() {
        backlash_is_kept_and_its_moves_end_on_target(&flawed(Flaw::ForgetsBacklash));
    }

    #[test]
    #[should_panic(expected = "nothing to halt")]
    fn a_stage_that_cant_halt_when_still_fails() {
        halting_a_still_stage_does_nothing(&flawed(Flaw::FailsToHaltWhenStill));
    }
}
