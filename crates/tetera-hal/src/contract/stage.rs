//! The stage's contract suite: what any stage must do, as checks that panic with what went
//! wrong. Each stage's tests run [`all`]: the fake now, the virtual stage and the grblHAL
//! driver later. The checks move each axis a little from where it is.
//!
//! A stage that doesn't home runs
//! [`a_stage_that_doesnt_home_leaves_alarm_where_it_stands`] too, once its test has put it
//! in alarm, as only its test knows how.
//!
//! A suite runs on the stage's own time, as a real stage has no other, and never sleeps for
//! a set time (ADR-0008). A check that waits for something waits through [`Stage::wait`],
//! or polls for it, with the safety net it is given, `net`: [`WAIT`](super::WAIT) for a
//! stage that keeps its rules, more for one slower to home. A check that nothing more
//! happens, that the stage stays put and says nothing more of a motion, is made where
//! [`Stage`] promises it: once `wait` has returned a reading.

use crate::stage::{
    Axis, Backlash, Stage, StageCapabilities, StageEvent, StageReading, StageState, Velocity,
};
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, StagePos, SystemClock, Um};

/// How often it looks again, while it polls.
const POLL: Duration = Duration::from_millis(1);
/// How far the suite moves each axis, in µm: within any stage's travel.
const STEP: f64 = 100.0;
/// A speed any stage goes at, in µm/s, slow enough to be stopped partway.
const SLOW: f64 = 100.0;

/// Every check, each on a fresh stage from `make`, each failing past `net`.
pub fn all(make: &dyn Fn() -> Box<dyn Stage>, net: Duration) {
    capabilities_are_sound(&*make());
    a_move_ends_where_it_was_sent(&*make(), net);
    a_move_by_is_relative(&*make(), net);
    targets_beyond_the_travel_are_refused(&*make(), net);
    a_halt_stills_a_move(&*make(), net);
    a_jog_runs_until_stopped(&*make(), net);
    a_cancel_ends_a_wait(&*make(), net);
    homing_takes_it_home(&*make(), net);
    a_halted_homing_is_left_in_alarm(&*make(), net);
    backlash_is_kept_and_its_moves_end_on_target(&*make(), net);
    halting_a_still_stage_does_nothing(&*make(), net);
}

/// The kind of error `result` is, if it is one.
fn kind<T>(result: tetera_core::Result<T>) -> Option<ErrorKind> {
    result.err().map(|e| e.kind())
}

/// What `what` gives once it gives something, polling; a panic naming `waiting_for` if it
/// gives nothing for `net`.
fn until<T>(waiting_for: &str, net: Duration, mut what: impl FnMut() -> Option<T>) -> T {
    let host = SystemClock::new();
    let cancel = Cancel::new();
    loop {
        if let Some(t) = what() {
            return t;
        }
        assert!(
            host.now().as_duration() < net,
            "{waiting_for}: not after {net:?}"
        );
        // Only a poll's interval: what ends the wait is what it waits for.
        let _ = host.wait_for(POLL, &cancel);
    }
}

/// The stage's reading once it is still, waited for, `after` what.
fn still(stage: &dyn Stage, net: Duration, after: &str) -> StageReading {
    stage
        .wait(net, &Cancel::new())
        .unwrap_or_else(|e| panic!("{after}, a wait: {e}"))
}

/// Whether `event` says the stage is in motion.
fn in_motion(event: &StageEvent) -> bool {
    matches!(event, StageEvent::State { state, .. } if !state.is_still())
}

/// The checks at the point [`Stage`] promises, once `wait` has given `waited`: a fresh
/// reading is the same, and among `events`, nothing says the stage is in motion after the
/// first event that says it is still. The events, and where that first is among them.
fn settled(
    stage: &dyn Stage,
    waited: &StageReading,
    events: &Receiver<StageEvent>,
    after: &str,
) -> (Vec<StageEvent>, Option<usize>) {
    let fresh = stage.reading().expect("a reading");
    assert_eq!(
        (fresh.position, fresh.state),
        (waited.position, waited.state),
        "{after}, it stays as its wait gave it"
    );
    let seen: Vec<StageEvent> = events.try_iter().collect();
    let stopped = seen
        .iter()
        .position(|e| matches!(e, StageEvent::State { state, .. } if state.is_still()));
    if let Some(i) = stopped {
        assert!(
            !seen[i + 1..].iter().any(in_motion),
            "{after}, nothing says it moves once it says it stopped: {seen:?}"
        );
    }
    (seen, stopped)
}

/// Ready to move, taken out of alarm first if it is in one, by `home`, which homes it or, on
/// a stage that doesn't home, leaves it where it stands: its reading then.
fn ready(stage: &dyn Stage, net: Duration) -> StageReading {
    let reading = stage.reading().expect("a reading");
    if reading.state != StageState::Alarm {
        return reading;
    }
    stage.home().expect("home, out of alarm");
    still(stage, net, "out of alarm")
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
pub fn a_move_ends_where_it_was_sent(stage: &dyn Stage, net: Duration) {
    let caps = stage.capabilities();
    let here = ready(stage, net).position;
    let events = stage.subscribe();
    let target = step_from(&caps, here);
    stage.move_to(target, None).expect("a move");
    let end = still(stage, net, "after a move");
    assert!(
        close(&caps, &end.position, &target),
        "a move ends where it was sent, {target:?}, not {:?}",
        end.position
    );
    assert_eq!(end.state, StageState::Idle, "idle at its end");
    let (seen, _) = settled(stage, &end, &events, "after a move");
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
pub fn a_move_by_is_relative(stage: &dyn Stage, net: Duration) {
    let caps = stage.capabilities();
    let start = step_from(&caps, ready(stage, net).position);
    stage.move_to(start, None).expect("a move");
    let here = still(stage, net, "after a move").position;
    let target = step_from(&caps, here);
    let delta = StagePos::new(target.x - here.x, target.y - here.y, target.z - here.z);
    stage.move_by(delta, None).expect("a move by");
    let end = still(stage, net, "after a move by").position;
    assert!(
        close(&caps, &end, &target),
        "a move by {delta:?} from {here:?} ends at {target:?}, not {end:?}"
    );
}

/// A target beyond the travel, a speed at or below zero, or a jog that doesn't move, is
/// refused: nothing moves, and nothing is said.
pub fn targets_beyond_the_travel_are_refused(stage: &dyn Stage, net: Duration) {
    let caps = stage.capabilities();
    let before = ready(stage, net);
    let events = stage.subscribe();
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
    let after = still(stage, net, "after refusals");
    assert_eq!(
        (after.position, after.state),
        (before.position, before.state),
        "a refused move changes nothing"
    );
    let (seen, _) = settled(stage, &after, &events, "after refusals");
    assert!(seen.is_empty(), "a refused call says nothing: {seen:?}");
}

/// Once a halt has been waited for, the stage is idle wherever the move had got to, and
/// stays there: it said it stopped, and says nothing more of the move.
pub fn a_halt_stills_a_move(stage: &dyn Stage, net: Duration) {
    let caps = stage.capabilities();
    let here = ready(stage, net).position;
    let far = Axis::X.with(here, Um(far_x(&caps, &here)));
    let events = stage.subscribe();
    stage.move_to(far, Some(SLOW)).expect("a slow move");
    until("the slow move under way", net, || {
        (stage.reading().expect("a reading").position != here).then_some(())
    });
    stage.halt().expect("a halt");
    let halted = still(stage, net, "after a halt");
    assert_eq!(halted.state, StageState::Idle, "after a halt, idle");
    let (seen, stopped) = settled(stage, &halted, &events, "after a halt");
    assert!(stopped.is_some(), "it says it stopped: {seen:?}");
}

/// A jog moves until it is stopped, refusing a move meanwhile; once its stop has been
/// waited for, it is idle and stays there.
pub fn a_jog_runs_until_stopped(stage: &dyn Stage, net: Duration) {
    let caps = stage.capabilities();
    let here = ready(stage, net).position;
    let events = stage.subscribe();
    let speed = (far_x(&caps, &here) - here.x.um()).signum() * SLOW;
    stage.jog(Velocity::along(Axis::X, speed)).expect("a jog");
    let jogging = until("the jog under way", net, || {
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
    let stopped = still(stage, net, "after a jog");
    assert_eq!(stopped.state, StageState::Idle, "idle after a jog");
    let (seen, at) = settled(stage, &stopped, &events, "after a jog");
    assert!(at.is_some(), "it says the jog stopped: {seen:?}");
}

/// A wait whose cancel has come ends at once, as cancelled, while the stage jogs.
pub fn a_cancel_ends_a_wait(stage: &dyn Stage, net: Duration) {
    let caps = stage.capabilities();
    let here = ready(stage, net).position;
    let speed = (far_x(&caps, &here) - here.x.um()).signum() * SLOW;
    stage.jog(Velocity::along(Axis::X, speed)).expect("a jog");
    let cancel = Cancel::new();
    cancel.cancel();
    let waited = stage.wait(net, &cancel).map(|r| r.state);
    stage.stop_jog().expect("the jog stops");
    still(stage, net, "after a jog");
    assert_eq!(
        waited.map_err(|e| e.kind()),
        Err(ErrorKind::Cancelled),
        "a cancelled wait ends at once, as cancelled, while the stage jogs"
    );
}

/// Homing ends at home, idle; a stage that doesn't home refuses `home` out of alarm, as
/// `InvalidArgument`.
pub fn homing_takes_it_home(stage: &dyn Stage, net: Duration) {
    let caps = stage.capabilities();
    let Some(home) = caps.home else {
        ready(stage, net);
        assert_eq!(
            kind(stage.home()),
            Some(ErrorKind::InvalidArgument),
            "a stage that doesn't home refuses home out of alarm"
        );
        return;
    };
    stage
        .move_to(step_from(&caps, ready(stage, net).position), None)
        .expect("a move away");
    still(stage, net, "after a move away");
    stage.home().expect("homing");
    let homed = still(stage, net, "after homing");
    assert!(
        close(&caps, &homed.position, &home),
        "homing ends at home, {home:?}, not {:?}",
        homed.position
    );
    assert_eq!(homed.state, StageState::Idle, "idle once homed");
}

/// A homing halted before it ends leaves the stage in alarm, as grblHAL's reset does: it
/// didn't finish, so the stage can't vouch for where it is. Its wait says so, as `Hardware`,
/// and homing again brings it out. It homes from ten steps along x, and from a hundred if
/// that homing ended before its halt came; a stage that is home by then each time, or
/// doesn't home, has nothing to show.
pub fn a_halted_homing_is_left_in_alarm(stage: &dyn Stage, net: Duration) {
    let caps = stage.capabilities();
    let Some(home) = caps.home else {
        return;
    };
    let x = caps.axis(Axis::X).expect("x").travel;
    for steps in [10.0, 100.0] {
        ready(stage, net);
        let along = home.x.um() + steps * STEP;
        let along = if along <= x.max {
            along
        } else {
            home.x.um() - steps * STEP
        };
        let away = Axis::X.with(home, Um(along.clamp(x.min, x.max)));
        stage.move_to(away, None).expect("a move away from home");
        still(stage, net, "after a move away from home");
        stage.home().expect("homing");
        stage.halt().expect("a halt of a homing");
        match stage.wait(net, &Cancel::new()) {
            // Home before the halt came, so nothing was halted: farther, then.
            Ok(r) => assert!(
                close(&caps, &r.position, &home),
                "a halted homing leaves it in alarm, not {:?} at {:?}",
                r.state,
                r.position
            ),
            Err(e) => {
                assert_eq!(e.kind(), ErrorKind::Hardware, "a halted homing's wait: {e}");
                let halted = stage.reading().expect("a reading");
                assert_eq!(
                    halted.state,
                    StageState::Alarm,
                    "a halted homing leaves it in alarm"
                );
                stage.home().expect("homing again, out of alarm");
                let homed = still(stage, net, "after homing again");
                assert_eq!(homed.state, StageState::Idle, "idle once homed again");
                return;
            }
        }
    }
}

/// The backlash it is set to is kept, one it can't take is refused, and compensated moves
/// end where they were sent, either way along each axis. It is set back as it was.
pub fn backlash_is_kept_and_its_moves_end_on_target(stage: &dyn Stage, net: Duration) {
    let caps = stage.capabilities();
    let was = stage.backlash();
    let here = ready(stage, net).position;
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
        let end = still(stage, net, "after a compensated move").position;
        assert!(
            close(&caps, &end, &target),
            "a compensated move ends where it was sent, {target:?}, not {end:?}"
        );
    }
    stage.set_backlash(was).expect("the backlash as it was");
}

/// Halting a still stage, or stopping a jog that isn't there, does nothing, says nothing,
/// and isn't an error.
pub fn halting_a_still_stage_does_nothing(stage: &dyn Stage, net: Duration) {
    let before = ready(stage, net);
    let events = stage.subscribe();
    stage.halt().expect("nothing to halt");
    stage.stop_jog().expect("no jog to stop");
    let after = still(stage, net, "after halting a still stage");
    assert_eq!(after.position, before.position, "nothing moved");
    let (seen, _) = settled(stage, &after, &events, "after halting a still stage");
    assert!(
        seen.is_empty(),
        "halting a still stage says nothing: {seen:?}"
    );
}

/// A stage that doesn't home, put in alarm by its test, leaves it through `home` where it
/// stands: idle as its wait gives it, at once, at the position it read in alarm; it says so,
/// and nothing of a motion; and it moves as asked again. Out of alarm, it refuses `home`, as
/// `InvalidArgument`, changing nothing and saying nothing.
///
/// Not among [`all`]'s checks, as only the stage's test knows how to put it in alarm: the
/// test calls it with the stage there. A stage that homes leaves alarm by homing, which
/// [`homing_takes_it_home`] and [`a_halted_homing_is_left_in_alarm`] check.
pub fn a_stage_that_doesnt_home_leaves_alarm_where_it_stands(stage: &dyn Stage, net: Duration) {
    let caps = stage.capabilities();
    assert_eq!(caps.home, None, "the check takes a stage that doesn't home");
    let alarm = stage.reading().expect("a reading, in alarm");
    assert_eq!(
        alarm.state,
        StageState::Alarm,
        "the check takes a stage in alarm, put there by its test"
    );
    let events = stage.subscribe();
    stage
        .home()
        .expect("home takes a stage that doesn't home out of alarm");
    let out = still(stage, net, "out of alarm");
    assert_eq!(out.state, StageState::Idle, "idle out of alarm");
    assert!(
        close(&caps, &out.position, &alarm.position),
        "it leaves alarm where it stands, {:?}, not {:?}",
        alarm.position,
        out.position
    );
    let (seen, _) = settled(stage, &out, &events, "out of alarm");
    assert!(
        !seen.iter().any(in_motion),
        "it leaves alarm without moving: {seen:?}"
    );
    assert!(
        matches!(seen.last(), Some(StageEvent::State { state: StageState::Idle, position }) if close(&caps, position, &alarm.position)),
        "it says it is out of alarm, where it stands: {seen:?}"
    );
    let events = stage.subscribe();
    assert_eq!(
        kind(stage.home()),
        Some(ErrorKind::InvalidArgument),
        "out of alarm, a stage that doesn't home refuses home"
    );
    let after = still(stage, net, "after home out of alarm");
    assert_eq!(
        (after.position, after.state),
        (out.position, out.state),
        "a refused home changes nothing"
    );
    let (seen, _) = settled(stage, &after, &events, "after home out of alarm");
    assert!(seen.is_empty(), "a refused home says nothing: {seen:?}");
    let target = step_from(&caps, out.position);
    stage.move_to(target, None).expect("a move, out of alarm");
    let end = still(stage, net, "after a move out of alarm");
    assert!(
        close(&caps, &end.position, &target),
        "out of alarm, it moves as asked, to {target:?}, not {:?}",
        end.position
    );
}

#[cfg(test)]
mod tests {
    //! The suite's own tests: a stage flawed on purpose, in one way for each check, fails it.
    use super::*;
    use crate::contract::WAIT;
    use crate::fake::stage::{FakeStage, Pace, StageFault};
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};
    use tetera_core::{Error, Result};

    /// Whether `flaw` makes `wait` say the stage is idle at once, whatever it does.
    fn lies(flaw: Flaw) -> bool {
        matches!(
            flaw,
            Flaw::ReportsDoneEarly | Flaw::HaltIgnored | Flaw::StopJogIgnored
        )
    }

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
        /// `halt` doesn't, and `wait` says it did.
        HaltIgnored,
        /// After a halt, it sets off again, if only for nothing.
        SetsOffAfterHalt,
        /// `stop_jog` doesn't, and `wait` says it did.
        StopJogIgnored,
        /// A cancelled wait gives a reading, as if it had ended.
        CancelReadsAsDone,
        /// Homing does nothing.
        HomingIgnored,
        /// A halted homing leaves it idle, where it stopped, as if it were homed.
        HaltedHomingIdles,
        /// It forgets the backlash it is set to.
        ForgetsBacklash,
        /// Halting it when it is still is an error.
        FailsToHaltWhenStill,
        /// It refuses `home` in alarm, though it doesn't home: the contract before P2.28.
        StaysInAlarm,
        /// `home` takes it out of alarm, then moves it to the origin.
        UnlockMoves,
        /// Out of alarm, `home` on a stage that doesn't home is taken, and does nothing.
        UnlocksOutOfAlarm,
        /// Out of alarm, as it says, it refuses every move, as a driver that never unlocked
        /// its controller would.
        StaysLocked,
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
            let reading = self.stage.reading()?;
            if self.flaw == Flaw::HaltedHomingIdles && reading.state == StageState::Alarm {
                return Ok(StageReading {
                    state: StageState::Idle,
                    ..reading
                });
            }
            Ok(reading)
        }

        fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
            if self.flaw == Flaw::StaysLocked {
                return Err(Error::hardware("the controller is still in alarm"));
            }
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
                Flaw::SetsOffAfterHalt => {
                    self.stage.halt()?;
                    let here = self.stage.reading()?.position;
                    self.stage.move_to(here, None)
                }
                Flaw::FailsToHaltWhenStill if self.reading()?.state.is_still() => {
                    Err(Error::invalid_argument("the stage isn't moving"))
                }
                _ => self.stage.halt(),
            }
        }

        fn home(&self) -> Result<()> {
            match self.flaw {
                Flaw::HomingIgnored => Ok(()),
                Flaw::StaysInAlarm => Err(Error::invalid_argument("the stage doesn't home")),
                Flaw::UnlockMoves => {
                    self.stage.home()?;
                    self.stage.move_to(StagePos::default(), None)
                }
                Flaw::UnlocksOutOfAlarm if self.stage.reading()?.state != StageState::Alarm => {
                    Ok(())
                }
                _ => self.stage.home(),
            }
        }

        fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
            if lies(self.flaw) {
                return Ok(StageReading {
                    state: StageState::Idle,
                    ..self.stage.reading()?
                });
            }
            if self.flaw == Flaw::CancelReadsAsDone && cancel.is_cancelled() {
                return self.stage.reading();
            }
            match self.stage.wait(timeout, cancel) {
                // In alarm, its wait would say so: it reads as idle instead.
                Err(e)
                    if self.flaw == Flaw::HaltedHomingIdles && e.kind() == ErrorKind::Hardware =>
                {
                    self.reading()
                }
                waited => waited,
            }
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

    /// The instant fake stage made without a home, a step from where it starts, in alarm
    /// there.
    fn unhomed_in_alarm() -> FakeStage {
        let stage = instant().without_home();
        let away = step_from(&stage.capabilities(), StagePos::default());
        stage.move_to(away, None).expect("a move away");
        still(&stage, WAIT, "after a move away");
        stage.inject(StageFault::Alarm);
        stage
    }

    /// [`unhomed_in_alarm`], with a flaw.
    fn in_alarm(flaw: Flaw) -> Flawed {
        Flawed {
            stage: unhomed_in_alarm(),
            flaw,
        }
    }

    #[test]
    fn the_suite_takes_a_stage_that_doesnt_home_out_of_alarm_where_it_stands() {
        all(
            &|| {
                let stage = instant().without_home();
                stage.inject(StageFault::Alarm);
                Box::new(stage)
            },
            WAIT,
        );
        a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&unhomed_in_alarm(), WAIT);
    }

    #[test]
    #[should_panic(expected = "the check takes a stage that doesn't home")]
    fn the_check_out_of_alarm_takes_a_stage_that_doesnt_home() {
        let stage = instant();
        stage.inject(StageFault::Alarm);
        a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&stage, WAIT);
    }

    #[test]
    #[should_panic(expected = "the check takes a stage in alarm")]
    fn the_check_out_of_alarm_takes_a_stage_in_alarm() {
        a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&instant().without_home(), WAIT);
    }

    #[test]
    #[should_panic(expected = "home takes a stage that doesn't home out of alarm")]
    fn a_stage_that_doesnt_home_and_refuses_to_leave_alarm_fails() {
        a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&in_alarm(Flaw::StaysInAlarm), WAIT);
    }

    #[test]
    #[should_panic(expected = "out of alarm, a wait")]
    fn a_stage_that_doesnt_home_and_stays_in_alarm_fails() {
        a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&in_alarm(Flaw::HomingIgnored), WAIT);
    }

    #[test]
    #[should_panic(expected = "it leaves alarm where it stands")]
    fn a_stage_that_moves_as_it_leaves_alarm_fails() {
        a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&in_alarm(Flaw::UnlockMoves), WAIT);
    }

    #[test]
    #[should_panic(expected = "it says it is out of alarm")]
    fn a_stage_that_leaves_alarm_saying_nothing_fails() {
        a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&in_alarm(Flaw::Silent), WAIT);
    }

    #[test]
    #[should_panic(expected = "out of alarm, a stage that doesn't home refuses home")]
    fn a_stage_that_takes_home_out_of_alarm_fails() {
        a_stage_that_doesnt_home_leaves_alarm_where_it_stands(
            &in_alarm(Flaw::UnlocksOutOfAlarm),
            WAIT,
        );
    }

    #[test]
    #[should_panic(expected = "a move, out of alarm")]
    fn a_stage_still_locked_once_out_of_alarm_fails() {
        a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&in_alarm(Flaw::StaysLocked), WAIT);
    }

    #[test]
    #[should_panic(expected = "a stage that doesn't home refuses home out of alarm")]
    fn a_stage_that_doesnt_home_but_takes_home_out_of_alarm_fails_the_homing_check() {
        let stage = Flawed {
            stage: instant().without_home(),
            flaw: Flaw::UnlocksOutOfAlarm,
        };
        homing_takes_it_home(&stage, WAIT);
    }

    #[test]
    fn the_suite_homes_a_stage_in_alarm_first() {
        all(
            &|| {
                let stage = instant();
                stage.inject(StageFault::Alarm);
                Box::new(stage)
            },
            WAIT,
        );
    }

    #[test]
    fn the_suite_works_from_the_far_end_of_the_travel() {
        all(
            &|| {
                let stage = instant();
                let caps = stage.capabilities();
                let far = Axis::ALL.iter().fold(StagePos::default(), |pos, &axis| {
                    axis.with(pos, Um(caps.axis(axis).unwrap().travel.max))
                });
                stage.move_to(far, None).unwrap();
                Box::new(stage)
            },
            WAIT,
        );
    }

    #[test]
    #[should_panic(expected = "nothing to halt")]
    fn the_suite_runs_every_check_to_the_last() {
        all(&|| Box::new(flawed(Flaw::FailsToHaltWhenStill)), WAIT);
    }

    #[test]
    #[should_panic(expected = "a stage has x, y and z")]
    fn a_stage_without_z_fails() {
        capabilities_are_sound(&flawed(Flaw::NoZ));
    }

    #[test]
    #[should_panic(expected = "a move ends where it was sent")]
    fn a_stage_that_reports_a_move_done_early_fails() {
        a_move_ends_where_it_was_sent(&flawed(Flaw::ReportsDoneEarly), WAIT);
    }

    #[test]
    #[should_panic(expected = "it says it set off")]
    fn a_silent_stage_fails() {
        a_move_ends_where_it_was_sent(&flawed(Flaw::Silent), WAIT);
    }

    #[test]
    #[should_panic(expected = "a move by")]
    fn a_stage_that_moves_by_as_to_fails() {
        a_move_by_is_relative(&flawed(Flaw::MovesByAsTo), WAIT);
    }

    #[test]
    #[should_panic(expected = "beyond its travel")]
    fn a_stage_that_clamps_its_targets_fails() {
        targets_beyond_the_travel_are_refused(&flawed(Flaw::Clamps), WAIT);
    }

    #[test]
    #[should_panic(expected = "after a halt, it stays as its wait gave it")]
    fn a_stage_that_doesnt_halt_fails() {
        a_halt_stills_a_move(&flawed(Flaw::HaltIgnored), WAIT);
    }

    #[test]
    #[should_panic(expected = "after a halt, nothing says it moves once it says it stopped")]
    fn a_stage_that_sets_off_after_a_halt_fails() {
        a_halt_stills_a_move(&flawed(Flaw::SetsOffAfterHalt), WAIT);
    }

    #[test]
    #[should_panic(expected = "after a jog, it stays as its wait gave it")]
    fn a_stage_that_doesnt_stop_jogging_fails() {
        a_jog_runs_until_stopped(&flawed(Flaw::StopJogIgnored), WAIT);
    }

    #[test]
    #[should_panic(expected = "a cancelled wait ends at once")]
    fn a_stage_whose_cancelled_wait_reads_as_done_fails() {
        a_cancel_ends_a_wait(&flawed(Flaw::CancelReadsAsDone), WAIT);
    }

    #[test]
    #[should_panic(expected = "homing ends at home")]
    fn a_stage_that_doesnt_home_fails() {
        homing_takes_it_home(&flawed(Flaw::HomingIgnored), WAIT);
    }

    #[test]
    #[should_panic(expected = "a halted homing leaves it in alarm")]
    fn a_stage_that_halts_a_homing_into_idle_fails() {
        a_halted_homing_is_left_in_alarm(&flawed(Flaw::HaltedHomingIdles), WAIT);
    }

    #[test]
    #[should_panic(expected = "the backlash is kept")]
    fn a_stage_that_forgets_its_backlash_fails() {
        backlash_is_kept_and_its_moves_end_on_target(&flawed(Flaw::ForgetsBacklash), WAIT);
    }

    #[test]
    #[should_panic(expected = "nothing to halt")]
    fn a_stage_that_cant_halt_when_still_fails() {
        halting_a_still_stage_does_nothing(&flawed(Flaw::FailsToHaltWhenStill), WAIT);
    }

    #[test]
    #[should_panic(expected = "halting a still stage says nothing")]
    fn a_stage_that_sets_off_when_halted_still_fails() {
        halting_a_still_stage_does_nothing(&flawed(Flaw::SetsOffAfterHalt), WAIT);
    }
}
