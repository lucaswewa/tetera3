//! The fake stage: three axes that move at once or in time, on straight lines through the
//! points of each move's path at each axis's speed; that jog, home, compensate for backlash,
//! and fail when asked. Made without a home, it leaves alarm where it stands, as a stage that
//! doesn't home does. It stands in for a stage in tests and examples; the virtual stage (M1)
//! adds acceleration and grblHAL's ways.
//!
//! All its time is its clock's. Where it is comes from the clock whenever it is read, and a
//! motion whose time is up ends then, so a test on a [`ManualClock`](tetera_core::ManualClock)
//! sees it exactly; a thread for each motion also ends it on time, so its events come
//! without anyone reading.

use super::{Look, on_time, wait};
use crate::event::Events;
use crate::span::Span;
use crate::stage::{
    Axis, AxisCapabilities, Backlash, Stage, StageCapabilities, StageEvent, StageReading,
    StageState, Velocity,
};
use std::any::Any;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, ErrorKind, MonoTime, Result, StagePos, Timestamp, Um};

/// How the fake stage's moves and homing take their time. Jogs always take theirs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// Done the moment they start.
    Instant,
    /// At each axis's speed, on the clock.
    Timed,
}

/// A fault the fake stage shows when asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageFault {
    /// The next move, jog or homing, or way out of alarm, is refused, as a hardware error.
    FailMove,
    /// The next move stalls halfway: an error, and the stage stops there in alarm.
    Stall,
    /// Into alarm now, as at a limit switch: stopped, and refusing to move until
    /// [`Stage::home`] takes it out.
    Alarm,
    /// The next backlash it is set to is refused, as a hardware error.
    RefuseSetting,
    /// Gone: stopped where it was, and failing every call that needs it, as a hardware
    /// error, until it comes back.
    Disconnect,
    /// Back again, in alarm.
    Reconnect,
}

/// A motion: the points it passes through, from where it set off to its target, how long
/// each leg between them takes, and when it set off.
#[derive(Debug, Clone)]
struct Path {
    points: Vec<StagePos>,
    legs: Vec<Duration>,
    started: MonoTime,
}

impl Path {
    fn still(at: StagePos) -> Self {
        Self {
            points: vec![at],
            legs: Vec::new(),
            started: MonoTime::ZERO,
        }
    }

    fn end(&self) -> MonoTime {
        self.started.saturating_add(self.legs.iter().sum())
    }

    fn target(&self) -> StagePos {
        self.points[self.points.len() - 1]
    }

    /// Where it is at `now`: on its leg's line, in proportion to the time.
    fn at(&self, now: MonoTime) -> StagePos {
        let mut t = now.saturating_since(self.started);
        for (i, &leg) in self.legs.iter().enumerate() {
            if t < leg {
                let f = t.as_secs_f64() / leg.as_secs_f64();
                let (a, b) = (self.points[i], self.points[i + 1]);
                let along = |a: Um, b: Um| a + (b - a) * f;
                return StagePos::new(along(a.x, b.x), along(a.y, b.y), along(a.z, b.z));
            }
            t -= leg;
        }
        self.target()
    }
}

struct State {
    path: Path,
    state: StageState,
    /// Whether it answers. Gone, it keeps its state, in alarm, for when it is back.
    connected: bool,
    backlash: Backlash,
    /// Ends the motion's thread, when the motion is cut short or the stage dropped.
    finisher: Cancel,
    /// One for each wait under way: cancelled when anything changes, so it looks again.
    waits: Vec<Cancel>,
    /// The motion under way ends in alarm: a stall.
    stalls: bool,
    fail_move: bool,
    stall_next: bool,
    refuse_setting: bool,
}

fn disconnected() -> Error {
    Error::hardware("the stage is disconnected")
}

impl State {
    fn connected(&self) -> Result<()> {
        if !self.connected {
            return Err(disconnected());
        }
        Ok(())
    }

    /// Ready to set off: still, and not in alarm, unless it is homing.
    fn ready(&mut self, homing: bool) -> Result<()> {
        self.connected()?;
        if !self.state.is_still() {
            return Err(Error::busy(format!("the stage is {:?}", self.state)));
        }
        if self.state == StageState::Alarm && !homing {
            return Err(Error::hardware("the stage is in alarm; home it"));
        }
        if std::mem::take(&mut self.fail_move) {
            return Err(Error::hardware("the stage refused to move"));
        }
        Ok(())
    }

    /// Stops the motion under way where it is at `now`: where that is.
    fn stop(&mut self, now: MonoTime) -> StagePos {
        let at = self.path.at(now);
        self.path = Path::still(at);
        self.finisher.cancel();
        self.stalls = false;
        at
    }

    fn wake(&mut self) {
        for wait in self.waits.drain(..) {
            wait.cancel();
        }
    }
}

/// What the stage shares with its motions' threads.
struct Shared {
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
    events: Events<StageEvent>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn said(&self, s: &mut State, position: StagePos) {
        self.events.emit(StageEvent::State {
            state: s.state,
            position,
        });
        s.wake();
    }

    /// Brings `s` to `now`: a motion whose time is up ends where it was going, and says so.
    fn settle(&self, s: &mut State, now: MonoTime) {
        let moving = matches!(
            s.state,
            StageState::Moving | StageState::Jogging | StageState::Homing
        );
        if !moving || now < s.path.end() {
            return;
        }
        let at = s.path.target();
        s.path = Path::still(at);
        s.state = if std::mem::take(&mut s.stalls) {
            self.events.emit(StageEvent::Error {
                kind: ErrorKind::Hardware,
                message: "the stage stalled".into(),
            });
            StageState::Alarm
        } else {
            StageState::Idle
        };
        self.said(s, at);
    }

    /// Stops the motion under way where it is at `now`, in `state`, and says so.
    fn halt(&self, s: &mut State, now: MonoTime, state: StageState) {
        let at = s.stop(now);
        s.state = state;
        self.said(s, at);
    }
}

/// A fake stage: 100 × 75 mm of travel in x and y at 10 mm/s, 10 mm in z at 2 mm/s, homing to
/// the origin, where it starts, idle, with no backlash compensation. Its readings are
/// timestamped by its clock. [`FakeStage::without_home`] makes one that doesn't home.
pub struct FakeStage {
    capabilities: StageCapabilities,
    pace: Pace,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for FakeStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeStage")
            .field("model", &self.capabilities.model)
            .field("pace", &self.pace)
            .finish_non_exhaustive()
    }
}

impl FakeStage {
    /// A fake stage at the origin, moving at `pace`, its time from `clock`.
    pub fn new(clock: Arc<dyn Clock>, pace: Pace) -> Self {
        let axis = |axis, max: f64, max_speed| AxisCapabilities {
            axis,
            travel: Span { min: 0.0, max },
            max_speed,
            acceleration: 10.0 * max_speed,
        };
        Self {
            capabilities: StageCapabilities {
                model: "Tetera fake stage".into(),
                axes: vec![
                    axis(Axis::X, 100_000.0, 10_000.0),
                    axis(Axis::Y, 75_000.0, 10_000.0),
                    axis(Axis::Z, 10_000.0, 2_000.0),
                ],
                resolution: Um(0.1),
                home: Some(StagePos::default()),
            },
            pace,
            shared: Arc::new(Shared {
                clock,
                state: Mutex::new(State {
                    path: Path::still(StagePos::default()),
                    state: StageState::Idle,
                    connected: true,
                    backlash: Backlash::NONE,
                    finisher: Cancel::new(),
                    waits: Vec::new(),
                    stalls: false,
                    fail_move: false,
                    stall_next: false,
                    refuse_setting: false,
                }),
                events: Events::default(),
            }),
        }
    }

    /// The same stage, but one that doesn't home, as grblHAL's with homing off: its
    /// capabilities give no home, and [`Stage::home`] takes it out of alarm where it stands.
    pub fn without_home(mut self) -> Self {
        self.capabilities.home = None;
        self
    }

    /// Shows `fault`.
    pub fn inject(&self, fault: StageFault) {
        let (mut s, at) = self.stamped();
        let now = at.mono;
        match fault {
            StageFault::FailMove => s.fail_move = true,
            StageFault::Stall => s.stall_next = true,
            StageFault::RefuseSetting => s.refuse_setting = true,
            StageFault::Alarm if s.connected => {
                self.shared.events.emit(StageEvent::Error {
                    kind: ErrorKind::Hardware,
                    message: "the stage hit a limit".into(),
                });
                self.shared.halt(&mut s, now, StageState::Alarm);
            }
            StageFault::Disconnect if s.connected => {
                s.stop(now);
                s.state = StageState::Alarm;
                s.connected = false;
                self.shared.events.emit(StageEvent::Disconnected {
                    at,
                    message: "the stage stopped answering".into(),
                });
                s.wake();
            }
            StageFault::Reconnect if !s.connected => {
                s.connected = true;
                self.shared.events.emit(StageEvent::Reconnected { at });
                let here = s.path.at(now);
                self.shared.said(&mut s, here);
            }
            StageFault::Alarm | StageFault::Disconnect | StageFault::Reconnect => {}
        }
    }

    /// Its state, brought to now, and now.
    fn now(&self) -> (MutexGuard<'_, State>, MonoTime) {
        let (s, at) = self.stamped();
        (s, at.mono)
    }

    /// Its state, brought to now, and now, stamped.
    fn stamped(&self) -> (MutexGuard<'_, State>, Timestamp) {
        let mut s = self.shared.lock();
        let at = self.shared.clock.stamp();
        self.shared.settle(&mut s, at.mono);
        (s, at)
    }

    /// How long a straight leg from `from` to `to` takes at `speed`, or as fast as it goes,
    /// each axis kept to its own fastest.
    fn duration(&self, from: &StagePos, to: &StagePos, speed: Option<f64>) -> Duration {
        if self.pace == Pace::Instant {
            return Duration::ZERO;
        }
        let mut secs: f64 = 0.0;
        for axis in &self.capabilities.axes {
            let d = (axis.axis.of(to) - axis.axis.of(from)).um().abs();
            secs = secs.max(d / axis.max_speed);
        }
        if let Some(speed) = speed {
            secs = secs.max(from.distance(to).um() / speed);
        }
        Duration::try_from_secs_f64(secs).unwrap_or(Duration::MAX)
    }

    /// Sets off from where it is at `now` through `points`, its legs taking `legs`, in
    /// `state`; a thread of its own ends it on time.
    fn set_off(
        &self,
        mut s: MutexGuard<'_, State>,
        now: MonoTime,
        points: Vec<StagePos>,
        legs: Vec<Duration>,
        state: StageState,
    ) -> Result<()> {
        let from = s.path.at(now);
        let mut all = vec![from];
        all.extend(points);
        s.path = Path {
            points: all,
            legs,
            started: now,
        };
        s.state = state;
        self.shared.said(&mut s, from);
        let end = s.path.end();
        if end <= now {
            self.shared.settle(&mut s, now);
            return Ok(());
        }
        let finisher = Cancel::new();
        s.finisher = finisher.clone();
        drop(s);
        let shared = self.shared.clone();
        on_time(
            &self.shared.clock,
            end,
            finisher,
            "fake stage",
            move |now| {
                shared.settle(&mut shared.lock(), now);
            },
        )
    }

    fn read(&self, s: &State, at: Timestamp) -> StageReading {
        StageReading {
            position: s.path.at(at.mono),
            state: s.state,
            at,
        }
    }

    /// Out of alarm where it stands, for a stage made without a home: idle, and saying so.
    /// Out of alarm, whatever it is doing, it refuses, as it has no home.
    fn unlock(&self) -> Result<()> {
        let (mut s, now) = self.now();
        s.connected()?;
        if s.state != StageState::Alarm {
            return Err(Error::invalid_argument(
                "the stage doesn't home: home takes it out of alarm, and it isn't in alarm",
            ));
        }
        if std::mem::take(&mut s.fail_move) {
            return Err(Error::hardware("the stage refused to leave alarm"));
        }
        s.state = StageState::Idle;
        let here = s.path.at(now);
        self.shared.said(&mut s, here);
        Ok(())
    }
}

impl Stage for FakeStage {
    fn capabilities(&self) -> StageCapabilities {
        self.capabilities.clone()
    }

    fn reading(&self) -> Result<StageReading> {
        let (s, at) = self.stamped();
        s.connected()?;
        Ok(self.read(&s, at))
    }

    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        self.capabilities.check_target(&target)?;
        if let Some(speed) = speed {
            StageCapabilities::check_speed(speed)?;
        }
        let (mut s, now) = self.now();
        s.ready(false)?;
        let here = s.path.at(now);
        let points = if std::mem::take(&mut s.stall_next) {
            s.stalls = true;
            vec![StagePos::new(
                (here.x + target.x) / 2.0,
                (here.y + target.y) / 2.0,
                (here.z + target.z) / 2.0,
            )]
        } else {
            s.backlash.path(&self.capabilities, &here, &target)
        };
        let legs = std::iter::once(&here)
            .chain(&points)
            .zip(&points)
            .map(|(from, to)| self.duration(from, to, speed))
            .collect();
        self.set_off(s, now, points, legs, StageState::Moving)
    }

    fn jog(&self, velocity: Velocity) -> Result<()> {
        StageCapabilities::check_velocity(&velocity)?;
        let (mut s, now) = self.now();
        s.ready(false)?;
        let here = s.path.at(now);
        let end = self.capabilities.jog_end(&here, &velocity);
        let speed = self.capabilities.limit(&velocity).speed();
        let takes =
            Duration::try_from_secs_f64(here.distance(&end).um() / speed).unwrap_or(Duration::MAX);
        self.set_off(s, now, vec![end], vec![takes], StageState::Jogging)
    }

    fn stop_jog(&self) -> Result<()> {
        let (mut s, now) = self.now();
        s.connected()?;
        if s.state == StageState::Jogging {
            self.shared.halt(&mut s, now, StageState::Idle);
        }
        Ok(())
    }

    fn halt(&self) -> Result<()> {
        let (mut s, now) = self.now();
        s.connected()?;
        if !s.state.is_still() {
            // A homing halted didn't finish, so it is left in alarm, as grblHAL's is.
            let after = match s.state {
                StageState::Homing => StageState::Alarm,
                _ => StageState::Idle,
            };
            self.shared.halt(&mut s, now, after);
        }
        Ok(())
    }

    /// Homing, to its home; or, made without one, out of alarm where it stands.
    fn home(&self) -> Result<()> {
        let Some(home) = self.capabilities.home else {
            return self.unlock();
        };
        let (mut s, now) = self.now();
        s.ready(true)?;
        let takes = self.duration(&s.path.at(now), &home, None);
        self.set_off(s, now, vec![home], vec![takes], StageState::Homing)
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        wait(&self.shared.clock, "stage", timeout, cancel, || {
            let (mut s, at) = self.stamped();
            if let Err(e) = s.connected() {
                return Look::Done(Err(e));
            }
            match s.state {
                StageState::Idle => Look::Done(Ok(self.read(&s, at))),
                StageState::Alarm => {
                    Look::Done(Err(Error::hardware("the stage is in alarm; home it")))
                }
                state => {
                    let wake = Cancel::new();
                    s.waits.push(wake.clone());
                    Look::NotYet {
                        doing: format!("{state:?}").to_lowercase(),
                        end: s.path.end(),
                        wake,
                    }
                }
            }
        })
    }

    fn backlash(&self) -> Backlash {
        self.shared.lock().backlash
    }

    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        self.capabilities.check(&backlash)?;
        let mut s = self.shared.lock();
        s.connected()?;
        if std::mem::take(&mut s.refuse_setting) {
            return Err(Error::hardware("the stage refused its backlash"));
        }
        s.backlash = backlash;
        self.shared.events.emit(StageEvent::Backlash { backlash });
        Ok(())
    }

    fn subscribe(&self) -> Receiver<StageEvent> {
        self.shared.events.subscribe()
    }

    /// Itself, so that a test reaches [`FakeStage::inject`] through the trait object.
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

impl Drop for FakeStage {
    fn drop(&mut self) {
        // Any motion's thread ends, and any wait looks again.
        let mut s = self.shared.lock();
        s.finisher.cancel();
        s.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{WAIT, stage as contract};
    use tetera_core::{ManualClock, SystemClock};

    const SAFETY: Duration = Duration::from_secs(30);

    fn manual(pace: Pace) -> (FakeStage, ManualClock) {
        let clock = ManualClock::default();
        (FakeStage::new(Arc::new(clock.clone()), pace), clock)
    }

    fn at(x: f64, y: f64, z: f64) -> StagePos {
        StagePos::new(Um(x), Um(y), Um(z))
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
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

    #[test]
    fn the_fake_stage_keeps_the_contract_at_either_pace() {
        for pace in [Pace::Instant, Pace::Timed] {
            contract::all(
                &|| Box::new(FakeStage::new(Arc::new(SystemClock::new()), pace)),
                WAIT,
            );
        }
    }

    #[test]
    fn without_a_home_it_keeps_the_contract_and_leaves_each_alarm_where_it_stands() {
        for pace in [Pace::Instant, Pace::Timed] {
            let make = || FakeStage::new(Arc::new(SystemClock::new()), pace).without_home();
            contract::all(&|| Box::new(make()), WAIT);
            let ways: [&dyn Fn(&FakeStage); 3] = [
                &|stage| stage.inject(StageFault::Alarm),
                &|stage| {
                    stage.inject(StageFault::Stall);
                    stage.move_to(at(2_000.0, 1_000.0, 0.0), None).unwrap();
                    let e = stage.wait(WAIT, &Cancel::new()).unwrap_err();
                    assert_eq!(e.kind(), ErrorKind::Hardware, "stalled, in alarm");
                },
                &|stage| {
                    stage.inject(StageFault::Disconnect);
                    stage.inject(StageFault::Reconnect);
                },
            ];
            for into_alarm in ways {
                let stage = make();
                stage.move_to(at(500.0, 500.0, 500.0), None).unwrap();
                stage.wait(WAIT, &Cancel::new()).unwrap();
                into_alarm(&stage);
                contract::a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&stage, WAIT);
            }
        }
    }

    #[test]
    fn without_a_home_home_takes_it_out_of_alarm_where_it_stands_and_only_then() {
        let clock = ManualClock::default();
        let stage = FakeStage::new(Arc::new(clock.clone()), Pace::Timed).without_home();
        assert_eq!(stage.capabilities().home, None);
        let refused = |stage: &FakeStage, when: &str| {
            let e = stage.home().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{when}: {e}");
            assert!(e.message().contains("doesn't home"), "{when}: {e}");
        };
        refused(&stage, "idle");
        stage.move_to(at(1_000.0, 0.0, 0.0), None).unwrap();
        refused(&stage, "moving");
        clock.advance(ms(50));
        stage.inject(StageFault::Alarm);
        let events = stage.subscribe();
        stage.inject(StageFault::FailMove);
        let e = stage.home().unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Hardware, "a failure of its own: {e}");
        assert_eq!(
            stage.reading().unwrap().state,
            StageState::Alarm,
            "still in alarm"
        );
        stage.home().unwrap();
        let out = stage.wait(Duration::ZERO, &Cancel::new()).unwrap();
        assert_eq!(
            (out.position, out.state),
            (at(500.0, 0.0, 0.0), StageState::Idle),
            "idle at once, where the alarm stopped it, halfway"
        );
        assert_eq!(
            events.try_iter().collect::<Vec<_>>(),
            [StageEvent::State {
                state: StageState::Idle,
                position: at(500.0, 0.0, 0.0)
            }]
        );
        refused(&stage, "out of alarm");
        stage.inject(StageFault::Disconnect);
        assert_eq!(
            stage.home().unwrap_err().message(),
            "the stage is disconnected"
        );
        stage.inject(StageFault::Reconnect);
        stage.home().unwrap();
        assert_eq!(
            stage.reading().unwrap().state,
            StageState::Idle,
            "back, and out"
        );
    }

    #[test]
    fn a_leg_takes_as_long_as_its_slowest_axis_or_its_speed() {
        let (stage, _) = manual(Pace::Timed);
        let origin = StagePos::default();
        let secs = |to: StagePos, speed| stage.duration(&origin, &to, speed).as_secs_f64();
        assert_eq!(secs(at(1_000.0, 0.0, 0.0), None), 0.1, "x at 10 mm/s");
        assert_eq!(secs(at(0.0, 500.0, 0.0), None), 0.05, "y at 10 mm/s");
        assert_eq!(secs(at(0.0, 0.0, 400.0), None), 0.2, "z at 2 mm/s");
        assert_eq!(secs(at(1_000.0, 0.0, 400.0), None), 0.2, "the slower axis");
        assert_eq!(
            secs(at(3_000.0, 4_000.0, 0.0), Some(1_000.0)),
            5.0,
            "5 mm at 1 mm/s"
        );
        assert_eq!(
            secs(at(3_000.0, 4_000.0, 0.0), Some(1e9)),
            0.4,
            "no faster than y"
        );
        assert_eq!(
            secs(at(3_000.0, 0.0, 0.0), Some(1e-300)),
            Duration::MAX.as_secs_f64()
        );
        assert_eq!(
            stage.duration(&at(3_000.0, 0.0, 0.0), &at(1_000.0, 0.0, 0.0), None),
            ms(200),
            "back 2 mm"
        );
        let (instant, _) = manual(Pace::Instant);
        assert_eq!(
            instant.duration(&origin, &at(1_000.0, 0.0, 0.0), None),
            Duration::ZERO
        );
    }

    #[test]
    fn a_path_is_on_its_legs_lines_in_proportion_to_the_time() {
        let started = MonoTime::from_duration(ms(1_000));
        let path = Path {
            points: vec![
                at(0.0, 0.0, 0.0),
                at(400.0, 0.0, 0.0),
                at(400.0, 200.0, 100.0),
            ],
            legs: vec![ms(200), ms(100)],
            started,
        };
        let after = |n| path.at(started.saturating_add(ms(n)));
        assert_eq!(path.end(), started.saturating_add(ms(300)));
        assert_eq!(
            path.at(MonoTime::ZERO),
            at(0.0, 0.0, 0.0),
            "before it set off"
        );
        assert_eq!(after(50), at(100.0, 0.0, 0.0), "a quarter of the first leg");
        assert_eq!(after(200), at(400.0, 0.0, 0.0));
        assert_eq!(after(250), at(400.0, 100.0, 50.0), "half the second");
        assert_eq!(after(900), at(400.0, 200.0, 100.0), "and there it stays");
    }

    #[test]
    fn a_halted_homing_is_left_in_alarm_until_it_is_homed_again() {
        let (stage, clock) = manual(Pace::Timed);
        let away = at(1_000.0, 0.0, 0.0);
        stage.move_to(away, None).unwrap();
        clock.advance(ms(100));
        stage.wait(Duration::ZERO, &Cancel::new()).unwrap();
        let events = stage.subscribe();
        stage.home().unwrap();
        clock.advance(ms(40));
        stage.halt().unwrap();
        let halted = stage.reading().unwrap();
        assert_eq!(
            (halted.position, halted.state),
            (at(600.0, 0.0, 0.0), StageState::Alarm),
            "stopped 0.4 mm along, at 10 mm/s, in alarm"
        );
        let e = stage.wait(SAFETY, &Cancel::new()).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Hardware, "its wait says so");
        assert_eq!(states(&events), [StageState::Homing, StageState::Alarm]);
        assert_eq!(
            stage.move_to(away, None).unwrap_err().kind(),
            ErrorKind::Hardware,
            "it refuses to move until homed"
        );
        stage.home().unwrap();
        clock.advance(ms(60));
        let homed = stage.wait(Duration::ZERO, &Cancel::new()).unwrap();
        assert_eq!(
            (homed.position, homed.state),
            (StagePos::default(), StageState::Idle)
        );
    }

    #[test]
    fn a_timed_move_is_under_way_on_its_line_then_arrives() {
        let (stage, clock) = manual(Pace::Timed);
        let events = stage.subscribe();
        let target = at(2_000.0, 1_000.0, 0.0);
        stage.move_to(target, None).unwrap();
        clock.advance(ms(50));
        let during = stage.reading().unwrap();
        assert_eq!(during.state, StageState::Moving);
        assert_eq!(
            during.position,
            at(500.0, 250.0, 0.0),
            "a quarter of 2 mm at 10 mm/s"
        );
        assert_eq!(during.at.mono, MonoTime::from_duration(ms(50)));
        clock.advance(ms(150));
        let end = stage.wait(Duration::ZERO, &Cancel::new()).unwrap();
        assert_eq!((end.position, end.state), (target, StageState::Idle));
        assert_eq!(
            events.try_iter().collect::<Vec<_>>(),
            [
                StageEvent::State {
                    state: StageState::Moving,
                    position: StagePos::default()
                },
                StageEvent::State {
                    state: StageState::Idle,
                    position: target
                }
            ]
        );
    }

    #[test]
    fn a_compensated_move_goes_its_backlash_past_its_target_then_back() {
        let (stage, clock) = manual(Pace::Timed);
        stage.move_to(at(0.0, 0.0, 300.0), None).unwrap();
        clock.advance(ms(150));
        let events = stage.subscribe();
        let backlash = Backlash {
            z: Um(50.0),
            ..Backlash::NONE
        };
        stage.set_backlash(backlash).unwrap();
        assert_eq!(stage.backlash(), backlash);
        // Down in z, so first 50 µm below: 150 µm at 2 mm/s, then 50 µm back up.
        stage.move_to(at(0.0, 0.0, 200.0), None).unwrap();
        clock.advance(ms(75));
        let below = stage.reading().unwrap();
        assert_eq!(
            (below.position.z, below.state),
            (Um(150.0), StageState::Moving)
        );
        clock.advance(ms(25));
        let end = stage.reading().unwrap();
        assert_eq!((end.position.z, end.state), (Um(200.0), StageState::Idle));
        assert_eq!(
            events.try_iter().next(),
            Some(StageEvent::Backlash { backlash }),
            "it says it was set"
        );
        // Up by more than the backlash: straight there.
        stage.move_to(at(0.0, 0.0, 400.0), None).unwrap();
        clock.advance(ms(50));
        assert_eq!(
            stage.reading().unwrap().position.z,
            Um(300.0),
            "halfway, rising"
        );
        let e = stage
            .set_backlash(Backlash {
                z: Um(f64::NAN),
                ..Backlash::NONE
            })
            .unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(stage.backlash(), backlash, "unchanged");
    }

    #[test]
    fn a_jog_ends_at_the_end_of_the_travel_on_its_line() {
        let (stage, clock) = manual(Pace::Instant);
        stage.move_to(at(99_990.0, 0.0, 9_995.0), None).unwrap();
        stage.jog(Velocity::along(Axis::X, 1e9)).unwrap();
        clock.advance(ms(1));
        assert_eq!(
            stage.wait(Duration::ZERO, &Cancel::new()).unwrap().position,
            at(100_000.0, 0.0, 9_995.0)
        );
        stage
            .jog(Velocity {
                x: -1_000.0,
                y: 0.0,
                z: 1_000.0,
            })
            .unwrap();
        clock.advance(ms(4));
        let during = stage.reading().unwrap();
        assert_eq!(during.state, StageState::Jogging);
        assert!(
            (during.position.z.um() - 9_999.0).abs() < 1e-6,
            "{during:?}"
        );
        clock.advance(ms(1));
        let end = stage.wait(Duration::ZERO, &Cancel::new()).unwrap();
        assert_eq!(
            end.position,
            at(99_995.0, 0.0, 10_000.0),
            "z reached its end first"
        );
        stage.jog(Velocity::along(Axis::Z, 1_000.0)).unwrap();
        assert_eq!(
            stage.reading().unwrap().state,
            StageState::Idle,
            "at its end already"
        );
    }

    #[test]
    fn it_is_busy_while_it_moves_and_waits_no_longer_than_asked_or_cancelled() {
        let (stage, clock) = manual(Pace::Timed);
        stage.move_to(at(100_000.0, 0.0, 0.0), Some(100.0)).unwrap();
        for refused in [
            stage.move_to(StagePos::default(), None),
            stage.jog(Velocity::along(Axis::Y, 100.0)),
            stage.home(),
        ] {
            assert_eq!(refused.unwrap_err().kind(), ErrorKind::Busy);
        }
        let cancel = Cancel::new();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| stage.wait(ms(20), &Cancel::new()));
            assert!(
                clock.wait_for_waiters(2, SAFETY),
                "the motion's and the wait"
            );
            clock.advance(ms(20));
            let e = waiting.join().unwrap().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Timeout);
            assert!(e.message().contains("still moving after 20ms"), "{e}");
            // A cancel ends a wait, on no time at all.
            let waiting = scope.spawn(|| stage.wait(SAFETY, &cancel));
            assert!(clock.wait_for_waiters(2, SAFETY));
            cancel.cancel();
            let e = waiting.join().unwrap().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Cancelled);
            assert!(e.message().contains("the stage was cancelled"), "{e}");
            assert_eq!(
                stage.wait(SAFETY, &cancel).unwrap_err().kind(),
                ErrorKind::Cancelled,
                "a cancelled token ends a wait before it begins"
            );
        });
        stage.stop_jog().unwrap();
        assert_eq!(
            stage.reading().unwrap().state,
            StageState::Moving,
            "not a jog"
        );
        stage.halt().unwrap();
        let halted = stage.reading().unwrap();
        assert_eq!(
            (halted.position.x, halted.state),
            (Um(2.0), StageState::Idle)
        );
    }

    #[test]
    fn faults_come_when_asked() {
        let (stage, clock) = manual(Pace::Instant);
        let stalls = stage.subscribe();
        stage.inject(StageFault::FailMove);
        let e = stage.move_to(at(10.0, 0.0, 0.0), None).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Hardware);
        stage.move_to(at(10.0, 0.0, 100.0), None).unwrap();
        // A stall: halfway, in alarm, refusing all but homing.
        stage.inject(StageFault::Stall);
        stage.move_to(at(1_010.0, 200.0, 300.0), None).unwrap();
        assert_eq!(
            stage.wait(SAFETY, &Cancel::new()).unwrap_err().kind(),
            ErrorKind::Hardware
        );
        let stalled = stage.reading().unwrap();
        assert_eq!(
            (stalled.position, stalled.state),
            (at(510.0, 100.0, 200.0), StageState::Alarm)
        );
        assert!(stalls.try_iter().any(|e| e
            == StageEvent::Error {
                kind: ErrorKind::Hardware,
                message: "the stage stalled".into()
            }));
        for refused in [
            stage.move_to(StagePos::default(), None),
            stage.jog(Velocity::along(Axis::X, 100.0)),
        ] {
            assert_eq!(refused.unwrap_err().kind(), ErrorKind::Hardware);
        }
        stage.home().unwrap();
        let homed = stage.wait(SAFETY, &Cancel::new()).unwrap();
        assert_eq!(
            (homed.position, homed.state),
            (StagePos::default(), StageState::Idle)
        );
        // An alarm: at once, where it is, during a jog; its end doesn't clear it.
        let events = stage.subscribe();
        stage.jog(Velocity::along(Axis::X, 100.0)).unwrap();
        clock.advance(ms(10));
        stage.inject(StageFault::Alarm);
        clock.advance(ms(10));
        let alarm = stage.reading().unwrap();
        assert_eq!(
            (alarm.position.x, alarm.state),
            (Um(1.0), StageState::Alarm)
        );
        assert_eq!(states(&events), [StageState::Jogging, StageState::Alarm]);
        stage.home().unwrap();
        // A refused setting.
        stage.inject(StageFault::RefuseSetting);
        let e = stage.set_backlash(Backlash::NONE).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Hardware);
        stage.set_backlash(Backlash::NONE).unwrap();
        assert!(format!("{stage:?}").contains("Tetera fake stage"));
    }

    #[test]
    fn disconnected_it_fails_every_call_that_needs_it_and_comes_back_in_alarm() {
        let (stage, clock) = manual(Pace::Timed);
        let backlash = Backlash {
            z: Um(5.0),
            ..Backlash::NONE
        };
        stage.set_backlash(backlash).unwrap();
        let events = stage.subscribe();
        stage.move_to(at(100_000.0, 0.0, 0.0), Some(100.0)).unwrap();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| stage.wait(SAFETY, &Cancel::new()));
            assert!(clock.wait_for_waiters(2, SAFETY));
            clock.advance(ms(30));
            stage.inject(StageFault::Disconnect);
            let e = waiting.join().unwrap().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Hardware, "a disconnection ends a wait");
        });
        for failed in [
            stage.reading().map(drop),
            stage.move_to(StagePos::default(), None),
            stage.move_by(StagePos::default(), None),
            stage.jog(Velocity::along(Axis::X, 100.0)),
            stage.stop_jog(),
            stage.halt(),
            stage.home(),
            stage.set_backlash(Backlash::NONE),
            stage.wait(SAFETY, &Cancel::new()).map(drop),
        ] {
            let e = failed.unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Hardware);
            assert_eq!(e.message(), "the stage is disconnected");
        }
        // What doesn't need it still answers, and a refusal is still a refusal.
        assert_eq!(stage.capabilities().model, "Tetera fake stage");
        assert_eq!(stage.backlash(), backlash, "its last setting");
        assert_eq!(
            stage.move_to(at(-1.0, 0.0, 0.0), None).unwrap_err().kind(),
            ErrorKind::InvalidArgument
        );
        stage.inject(StageFault::Alarm);
        stage.inject(StageFault::Disconnect);
        clock.advance(ms(10));
        stage.inject(StageFault::Reconnect);
        stage.inject(StageFault::Reconnect);
        let back = stage.reading().unwrap();
        assert_eq!(back.state, StageState::Alarm, "back, in alarm");
        assert!(
            (back.position.x.um() - 3.0).abs() < 1e-9,
            "where it stopped: {back:?}"
        );
        let seen: Vec<StageEvent> = events.try_iter().collect();
        assert!(
            matches!(
                &seen[..],
                [
                    StageEvent::State {
                        state: StageState::Moving,
                        ..
                    },
                    StageEvent::Disconnected { at: gone, message },
                    StageEvent::Reconnected { at: back },
                    StageEvent::State {
                        state: StageState::Alarm,
                        position,
                    },
                ] if gone.mono == MonoTime::from_duration(ms(30))
                    && back.mono == MonoTime::from_duration(ms(40))
                    && message == "the stage stopped answering"
                    && *position == stage.reading().unwrap().position
            ),
            "{seen:?}"
        );
        stage.home().unwrap();
        clock.advance(ms(1));
        assert_eq!(
            stage.wait(Duration::ZERO, &Cancel::new()).unwrap().state,
            StageState::Idle,
            "homed, out of alarm: 3 µm at 10 mm/s"
        );
    }

    #[test]
    fn dropping_the_stage_ends_its_motions_thread() {
        let (stage, clock) = manual(Pace::Timed);
        stage.move_to(at(100_000.0, 0.0, 0.0), Some(100.0)).unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY));
        let shared = stage.shared.clone();
        drop(stage);
        let host = SystemClock::new();
        while Arc::strong_count(&shared) > 1 {
            assert!(
                host.now().as_duration() < SAFETY,
                "the motion's thread lives on"
            );
            std::thread::yield_now();
        }
        assert_eq!(clock.waiting(), 0);
    }
}
