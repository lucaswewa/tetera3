//! The fake stage: three axes that move at once or in time, on straight lines through the
//! points of each move's path at each axis's speed; that jog, home, compensate for backlash,
//! and fail when asked. It stands in for a stage in tests and examples; the virtual stage
//! (M1) adds acceleration and grblHAL's ways.
//!
//! All its time is its clock's. Where it is comes from the clock whenever it is read, and a
//! motion whose time is up ends then, so a test on a [`ManualClock`](tetera_core::ManualClock)
//! sees it exactly; a thread for each motion also ends it on time, so its events come
//! without anyone reading.

use crate::event::Events;
use crate::span::Span;
use crate::stage::{
    Axis, AxisCapabilities, Backlash, Stage, StageCapabilities, StageEvent, StageReading,
    StageState, Velocity,
};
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
    /// The next move, jog or homing is refused, as a hardware error.
    FailMove,
    /// The next move stalls halfway: an error, and the stage stops there in alarm.
    Stall,
    /// Into alarm now, as at a limit switch: stopped, and refusing to move until homed.
    Alarm,
    /// The next backlash it is set to is refused, as a hardware error.
    RefuseSetting,
    /// Gone: stopped where it was, and failing every call but a reading, as a hardware
    /// error, until it comes back.
    Disconnect,
    /// Back again, in alarm.
    Reconnect,
}

/// Calls `then` with the time, on a thread named `name`, once `clock` reaches `end`, unless
/// `cancel` is cancelled first: how each fake ends its timed work on time.
pub(crate) fn on_time(
    clock: &Arc<dyn Clock>,
    end: MonoTime,
    cancel: Cancel,
    name: &str,
    then: impl FnOnce(MonoTime) + Send + 'static,
) -> Result<()> {
    let clock = clock.clone();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            if let Ok(now) = clock.wait_until(end, &cancel) {
                then(now);
            }
        })
        .map(drop)
        .map_err(|e| Error::internal(format!("couldn't start the {name}'s timer: {e}")))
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
        if self.state == StageState::Disconnected {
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
        let at = s.path.at(now);
        s.path = Path::still(at);
        s.finisher.cancel();
        s.stalls = false;
        s.state = state;
        self.said(s, at);
    }
}

/// A fake stage: 100 × 75 mm of travel in x and y at 10 mm/s, 10 mm in z at 2 mm/s, homing to
/// the origin, where it starts, idle, with no backlash compensation. Its readings are
/// timestamped by its clock.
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

    /// Shows `fault`.
    pub fn inject(&self, fault: StageFault) {
        let (mut s, now) = self.now();
        let disconnected = s.state == StageState::Disconnected;
        match fault {
            StageFault::FailMove => s.fail_move = true,
            StageFault::Stall => s.stall_next = true,
            StageFault::RefuseSetting => s.refuse_setting = true,
            StageFault::Alarm if !disconnected => {
                self.shared.events.emit(StageEvent::Error {
                    kind: ErrorKind::Hardware,
                    message: "the stage hit a limit".into(),
                });
                self.shared.halt(&mut s, now, StageState::Alarm);
            }
            StageFault::Disconnect if !disconnected => {
                self.shared.halt(&mut s, now, StageState::Disconnected);
            }
            StageFault::Reconnect if disconnected => {
                self.shared.halt(&mut s, now, StageState::Alarm);
            }
            StageFault::Alarm | StageFault::Disconnect | StageFault::Reconnect => {}
        }
    }

    /// Its state, brought to now, and now.
    fn now(&self) -> (MutexGuard<'_, State>, MonoTime) {
        let mut s = self.shared.lock();
        let now = self.shared.clock.now();
        self.shared.settle(&mut s, now);
        (s, now)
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
}

impl Stage for FakeStage {
    fn capabilities(&self) -> StageCapabilities {
        self.capabilities.clone()
    }

    fn reading(&self) -> Result<StageReading> {
        let mut s = self.shared.lock();
        let at = self.shared.clock.stamp();
        self.shared.settle(&mut s, at.mono);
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
        let mut at = here;
        let legs = points
            .iter()
            .map(|to| std::mem::replace(&mut at, *to))
            .zip(&points)
            .map(|(from, to)| self.duration(&from, to, speed))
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
            self.shared.halt(&mut s, now, StageState::Idle);
        }
        Ok(())
    }

    fn home(&self) -> Result<()> {
        let home = self
            .capabilities
            .home
            .ok_or_else(|| Error::invalid_argument("the stage doesn't home"))?;
        let (mut s, now) = self.now();
        s.ready(true)?;
        let takes = self.duration(&s.path.at(now), &home, None);
        self.set_off(s, now, vec![home], vec![takes], StageState::Homing)
    }

    fn wait(&self, timeout: Duration) -> Result<StageReading> {
        let clock = &self.shared.clock;
        let deadline = clock.now().saturating_add(timeout);
        loop {
            let (wake, until) = {
                let mut s = self.shared.lock();
                let at = clock.stamp();
                self.shared.settle(&mut s, at.mono);
                match s.state {
                    StageState::Idle => return Ok(self.read(&s, at)),
                    StageState::Alarm => {
                        return Err(Error::hardware("the stage is in alarm; home it"));
                    }
                    StageState::Disconnected => return Err(disconnected()),
                    state if at.mono >= deadline => {
                        return Err(Error::timeout(format!(
                            "the stage was still {state:?} after {timeout:?}"
                        )));
                    }
                    _ => {}
                }
                let wake = Cancel::new();
                s.waits.push(wake.clone());
                (wake, s.path.end().min(deadline))
            };
            // Ended early by any change, or on time: either way, it looks again.
            let _ = clock.wait_until(until, &wake);
        }
    }

    fn backlash(&self) -> Backlash {
        self.shared.lock().backlash
    }

    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        backlash.check(&self.capabilities)?;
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
    use crate::contract::stage as contract;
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
            contract::all(&|| Box::new(FakeStage::new(Arc::new(SystemClock::new()), pace)));
        }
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
        let end = stage.wait(Duration::ZERO).unwrap();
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
            stage.wait(Duration::ZERO).unwrap().position,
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
        let end = stage.wait(Duration::ZERO).unwrap();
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
    fn it_is_busy_while_it_moves_and_waits_no_longer_than_asked() {
        let (stage, clock) = manual(Pace::Timed);
        stage.move_to(at(100_000.0, 0.0, 0.0), Some(100.0)).unwrap();
        for refused in [
            stage.move_to(StagePos::default(), None),
            stage.jog(Velocity::along(Axis::Y, 100.0)),
            stage.home(),
        ] {
            assert_eq!(refused.unwrap_err().kind(), ErrorKind::Busy);
        }
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| stage.wait(ms(20)));
            assert!(
                clock.wait_for_waiters(2, SAFETY),
                "the motion's and the wait"
            );
            clock.advance(ms(20));
            let e = waiting.join().unwrap().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Timeout);
            assert!(e.message().contains("still Moving after 20ms"), "{e}");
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
        assert_eq!(stage.wait(SAFETY).unwrap_err().kind(), ErrorKind::Hardware);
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
        let homed = stage.wait(SAFETY).unwrap();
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
    fn disconnected_it_fails_all_but_a_reading_and_comes_back_in_alarm() {
        let (stage, clock) = manual(Pace::Timed);
        let events = stage.subscribe();
        stage.move_to(at(100_000.0, 0.0, 0.0), Some(100.0)).unwrap();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| stage.wait(SAFETY));
            assert!(clock.wait_for_waiters(2, SAFETY));
            clock.advance(ms(30));
            stage.inject(StageFault::Disconnect);
            let e = waiting.join().unwrap().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Hardware, "a disconnection ends a wait");
        });
        let gone = stage.reading().unwrap();
        assert_eq!(gone.state, StageState::Disconnected);
        assert!(
            (gone.position.x.um() - 3.0).abs() < 1e-9,
            "where it was: {gone:?}"
        );
        for failed in [
            stage.move_to(StagePos::default(), None),
            stage.jog(Velocity::along(Axis::X, 100.0)),
            stage.stop_jog(),
            stage.halt(),
            stage.home(),
            stage.set_backlash(Backlash::NONE),
            stage.wait(SAFETY).map(drop),
        ] {
            assert_eq!(failed.unwrap_err().kind(), ErrorKind::Hardware);
        }
        stage.inject(StageFault::Alarm);
        stage.inject(StageFault::Reconnect);
        stage.inject(StageFault::Reconnect);
        assert_eq!(stage.reading().unwrap().state, StageState::Alarm);
        assert_eq!(
            states(&events),
            [
                StageState::Moving,
                StageState::Disconnected,
                StageState::Alarm
            ]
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
