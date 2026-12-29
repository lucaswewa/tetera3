//! The simulated stage: a [`Stage`] whose moves are trapezoids within each axis's speed and
//! acceleration, on the clock it is given; whose states are grblHAL's; which homes, keeps to
//! its soft limits, compensates for backlash as the HAL asks, reports itself in whole steps,
//! and has play in its drive; and which shows a fault when asked.
//!
//! What it does from each command on is a plan of legs, each a [`Profile`] in time, worked
//! out from the time alone. So the same commands at the same times put it in the same
//! places, bit for bit, and a test on a [`ManualClock`](tetera_core::ManualClock) sees each
//! move take exactly its time. A motion whose time is up ends whenever the stage is read,
//! and a thread for each motion ends it on time, so its events come without anyone reading.
//!
//! **Two positions.** It reports where its motors are, on whole steps, as a stepper stage
//! without encoders does: that is the HAL's reading. Where its carriage, and the slide on it,
//! truly is follows the motors through each axis's play, and [`VirtualStage::truth`] says
//! it, beside the report, so that backlash can be measured against it (M3).
//!
//! **Its conditions, for calibration to find** (P3.08), each off by default and none in its
//! reading: an axis's end of travel holds its carriage while its motors count on past it,
//! with no alarm, as a flexure stage's does; an axis may run the other way about its home;
//! and an axis may creep on the clock, from when the stage is made and from when each
//! homing ends. Where it truly is says each ([`VirtualAxis::truly`]).
//!
//! **Soft limits.** The HAL refuses a target beyond the travel before anything moves
//! ([`StageCapabilities::check_target`], ADR-0024), so no target reaches the controller's
//! own check. The controller keeps that check behind the HAL's, as grblHAL does, and
//! [`StageFault::SoftLimit`] sends the next move into it: the stage alarms where it is,
//! grblHAL's alarm 2, keeping its position.

#[cfg(doc)]
use crate::config::VirtualAxis;
use crate::config::VirtualStageConfig;
use crate::grbl::{Alarm, GrblState};
use crate::motion::Profile;
use crate::plan::Plan;
use crate::timing::{Look, on_time, wait};
use std::any::Any;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, ErrorKind, MonoTime, Result, StagePos, Timestamp};
use tetera_hal::event::Events;
use tetera_hal::stage::{
    Backlash, Stage, StageCapabilities, StageEvent, StageReading, StageState, Velocity,
};

/// A fault the simulated stage shows when asked: the simulation's controls reach it through
/// [`Stage::as_any`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StageFault {
    /// The next move stalls: its motors stop dead halfway through its time, and the stage
    /// is in alarm there, a motor fault (grblHAL's alarm 17), with an error event.
    Stall,
    /// The next move, jog or homing is refused, as a hardware error: nothing moves.
    RefuseMove,
    /// The next move's target is past the controller's soft limits, as when its own travel
    /// is shorter than the one the HAL was given: the move doesn't start, and the stage is in
    /// alarm where it is, its position kept (grblHAL's alarm 2), with an error event.
    SoftLimit,
    /// A hard limit switch, now: the stage stops dead where it is, in alarm (grblHAL's
    /// alarm 1), with an error event.
    HardLimit,
    /// Gone: stopped dead where it was, and failing every call that needs it, as a hardware
    /// error, until it comes back.
    Disconnect,
    /// Back again, in alarm, as it can't vouch for where it is (grblHAL's alarm 11).
    Reconnect,
}

/// Where the stage truly is, beside where it says it is, at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StageTruth {
    /// When, by the stage's clock.
    pub at: Timestamp,
    /// Where it says it is, as its reading does: its motors' position, on whole steps.
    pub reported: StagePos,
    /// Where its carriage, and the slide on it, truly is: its motors' position through each
    /// axis's play, and through its conditions where it has them.
    pub position: StagePos,
    /// Whether each axis, x, y and z, is held at its end of travel, its motors past it.
    pub at_end: [bool; 3],
    /// What its controller is doing.
    pub state: GrblState,
    /// Why it is in alarm, if it is.
    pub alarm: Option<Alarm>,
    /// Whether it answers.
    pub connected: bool,
}

struct State {
    plan: Plan,
    /// The state its events last said, which its readings give.
    said: StageState,
    /// Whether it answers. Gone, it keeps its state, in alarm, for when it is back.
    connected: bool,
    backlash: Backlash,
    /// Ends the motion's thread, when the motion is cut short or the stage dropped.
    finisher: Cancel,
    /// One for each wait under way: cancelled when anything changes, so it looks again.
    waits: Vec<Cancel>,
    refuse_next: bool,
    stall_next: bool,
    soft_limit_next: bool,
    /// Since when its axes creep: when it was made, or when its last homing ended.
    creep_since: MonoTime,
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

    /// The error for a motion, or a wait, in alarm.
    fn in_alarm(&self, now: MonoTime) -> Error {
        match self.plan.alarm(now) {
            Some(alarm) => Error::hardware(format!("the stage is in alarm: {alarm}; home it")),
            None => Error::hardware("the stage is in alarm; home it"),
        }
    }

    /// Ready to set off at `now`: answering, still, and not in alarm, unless it is homing;
    /// and not refusing.
    fn ready(&mut self, now: MonoTime, homing: bool) -> Result<()> {
        self.connected()?;
        if !self.said.is_still() {
            let doing = format!("{:?}", self.said).to_lowercase();
            return Err(Error::busy(format!("the stage is {doing}")));
        }
        if self.said == StageState::Alarm && !homing {
            return Err(self.in_alarm(now));
        }
        if std::mem::take(&mut self.refuse_next) {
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
    config: VirtualStageConfig,
    state: Mutex<State>,
    events: Events<StageEvent>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where it says it is at `t`: its motors' position, on whole steps.
    fn reported(&self, s: &State, t: MonoTime) -> StagePos {
        self.config.snap(s.plan.position(t))
    }

    /// Says it is in `state` at `position`, and wakes the waits.
    fn say(&self, s: &mut State, state: StageState, position: StagePos) {
        s.said = state;
        self.events.emit(StageEvent::State { state, position });
        s.wake();
    }

    /// An error event, for an alarm out of any call.
    fn alarmed(&self, alarm: Alarm) {
        self.events.emit(StageEvent::Error {
            kind: ErrorKind::Hardware,
            message: format!("the stage is in alarm: {alarm}"),
        });
    }

    /// Brings `s` to `now`: a motion whose time is up ends as its plan says, and says so. A
    /// homing that ends finds where the carriage is: its creep starts again from there.
    fn settle(&self, s: &mut State, now: MonoTime) {
        let end = s.plan.end();
        if s.said.is_still() || now < end {
            return;
        }
        if s.plan.homes() {
            s.creep_since = end;
        }
        s.finisher.cancel();
        let state = s.plan.state(end);
        if let Some(alarm) = s.plan.alarm(end) {
            self.alarmed(alarm);
        }
        let at = self.reported(s, end);
        self.say(s, state.hal(), at);
    }

    /// Stops it dead where it is at `now`, in alarm for `alarm`, and says so.
    fn stop_in_alarm(&self, s: &mut State, now: MonoTime, alarm: Alarm) {
        s.plan = s.plan.stopped(now, GrblState::Alarm, Some(alarm));
        s.finisher.cancel();
        let at = self.reported(s, now);
        self.say(s, StageState::Alarm, at);
    }
}

/// The simulated stage. Its readings are timestamped by its clock, and its capabilities are
/// its configuration's ([`VirtualStageConfig::capabilities`]).
pub struct VirtualStage {
    capabilities: StageCapabilities,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for VirtualStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VirtualStage")
            .field("model", &self.capabilities.model)
            .finish_non_exhaustive()
    }
}

impl VirtualStage {
    /// A simulated stage made as `config` says, its home and start on their nearest whole
    /// steps, its time from `clock`; idle where it starts, or in alarm if it starts so, with
    /// no backlash compensation. [`ErrorKind::InvalidArgument`] naming everything wrong with
    /// `config`, if it doesn't make one.
    pub fn new(clock: Arc<dyn Clock>, config: VirtualStageConfig) -> Result<Self> {
        config.check()?;
        let config = VirtualStageConfig {
            home: config.snap(config.home),
            start: config.snap(config.start),
            ..config
        };
        let (state, alarm) = if config.starts_in_alarm {
            (GrblState::Alarm, Some(Alarm::HomingRequired))
        } else {
            (GrblState::Idle, None)
        };
        let plan = Plan::still(config.start, config.start, state, alarm, config.play());
        Ok(Self {
            capabilities: config.capabilities(),
            shared: Arc::new(Shared {
                clock: clock.clone(),
                config,
                state: Mutex::new(State {
                    plan,
                    said: state.hal(),
                    connected: true,
                    backlash: Backlash::NONE,
                    finisher: Cancel::new(),
                    waits: Vec::new(),
                    refuse_next: false,
                    stall_next: false,
                    soft_limit_next: false,
                    creep_since: clock.now(),
                }),
                events: Events::default(),
            }),
        })
    }

    /// How it is made, its home and start on whole steps.
    pub fn config(&self) -> &VirtualStageConfig {
        &self.shared.config
    }

    /// Shows `fault`. A hard limit, a disconnection or a reconnection comes at once; a stall,
    /// a refusal or a soft limit comes with the next move that would otherwise start.
    pub fn inject(&self, fault: StageFault) {
        let (mut s, at) = self.stamped();
        let now = at.mono;
        match fault {
            StageFault::Stall => s.stall_next = true,
            StageFault::RefuseMove => s.refuse_next = true,
            StageFault::SoftLimit => s.soft_limit_next = true,
            StageFault::HardLimit if s.connected => {
                self.shared.alarmed(Alarm::HardLimit);
                self.shared.stop_in_alarm(&mut s, now, Alarm::HardLimit);
            }
            StageFault::Disconnect if s.connected => {
                s.plan = (s.plan).stopped(now, GrblState::Alarm, Some(Alarm::HomingRequired));
                s.finisher.cancel();
                s.said = StageState::Alarm;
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
                let here = self.shared.reported(&s, now);
                self.shared.say(&mut s, StageState::Alarm, here);
            }
            StageFault::HardLimit | StageFault::Disconnect | StageFault::Reconnect => {}
        }
    }

    /// Where it truly is now, beside where it says it is.
    pub fn truth(&self) -> StageTruth {
        let (s, at) = self.stamped();
        self.truth_of(&s, at)
    }

    /// Where it truly is at `t`, beside where it says it is, as its plan puts it: back to its
    /// last command, and ahead of now as far as nothing changes it. Before its last command,
    /// it is where that command found it.
    pub fn truth_at(&self, t: MonoTime) -> StageTruth {
        let (s, now) = self.stamped();
        let at = Timestamp {
            mono: t,
            utc: now.utc_at(t),
        };
        self.truth_of(&s, at)
    }

    /// What its controller is doing now.
    pub fn grbl_state(&self) -> GrblState {
        let (s, now) = self.now();
        s.plan.state(now)
    }

    fn truth_of(&self, s: &State, at: Timestamp) -> StageTruth {
        let t = at.mono;
        // A homing whose time is up has found where the carriage is, settled or not.
        let since = if s.plan.homes() && t >= s.plan.end() {
            s.plan.end()
        } else {
            s.creep_since
        };
        let minutes = t.saturating_since(since).as_secs_f64() / 60.0;
        let (position, at_end) = self.shared.config.truly(s.plan.carriage(t), minutes);
        StageTruth {
            at,
            reported: self.shared.reported(s, t),
            position,
            at_end,
            state: s.plan.state(t),
            alarm: s.plan.alarm(t),
            connected: s.connected,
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

    /// Sets off on `plan` at `now`, saying it is in `state`; the plan ends on time.
    fn set_off(
        &self,
        mut s: MutexGuard<'_, State>,
        now: MonoTime,
        plan: Plan,
        state: StageState,
    ) -> Result<()> {
        s.finisher.cancel();
        s.plan = plan;
        let from = self.shared.reported(&s, now);
        self.shared.say(&mut s, state, from);
        self.on_time(s, now)
    }

    /// Holds the motion under way at `now`: it slows to rest, and ends on time.
    fn hold(&self, mut s: MutexGuard<'_, State>, now: MonoTime) -> Result<()> {
        s.finisher.cancel();
        s.plan = s.plan.hold(now);
        self.on_time(s, now)
    }

    /// Ends the plan under way on time: now, if its time is up, or on a thread of its own.
    fn on_time(&self, mut s: MutexGuard<'_, State>, now: MonoTime) -> Result<()> {
        let end = s.plan.end();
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
            "simulated stage",
            move |now| shared.settle(&mut shared.lock(), now),
        )
    }

    /// The profiles of a straight leg from each point to the next, at `speed`, in `state`.
    fn profiles(
        &self,
        points: &[StagePos],
        speed: Option<f64>,
        state: GrblState,
    ) -> Result<Vec<(Profile, Duration, GrblState)>> {
        let limits = self.shared.config.limits();
        (points.windows(2))
            .map(|leg| {
                let p = Profile::new(leg[0], leg[1], speed, &limits)?;
                let takes = p.duration();
                Ok((p, takes, state))
            })
            .collect()
    }

    fn read(&self, s: &State, at: Timestamp) -> StageReading {
        StageReading {
            position: self.shared.reported(s, at.mono),
            state: s.said,
            at,
        }
    }
}

impl Stage for VirtualStage {
    fn capabilities(&self) -> StageCapabilities {
        self.capabilities.clone()
    }

    fn reading(&self) -> Result<StageReading> {
        let (s, at) = self.stamped();
        s.connected()?;
        Ok(self.read(&s, at))
    }

    /// Its motors go to `target`'s nearest whole steps, through the point backlash
    /// compensation passes first, if it needs one, each leg a trapezoid.
    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        self.capabilities.check_target(&target)?;
        if let Some(speed) = speed {
            StageCapabilities::check_speed(speed)?;
        }
        let (mut s, now) = self.now();
        s.ready(now, false)?;
        if std::mem::take(&mut s.soft_limit_next) {
            self.shared.alarmed(Alarm::SoftLimit);
            self.shared.stop_in_alarm(&mut s, now, Alarm::SoftLimit);
            return Ok(());
        }
        let here = s.plan.position(now);
        let mut points = vec![here];
        let path = s.backlash.path(&self.capabilities, &here, &target);
        points.extend(path.into_iter().map(|p| self.shared.config.snap(p)));
        let profiles = self.profiles(&points, speed, GrblState::Run)?;
        let mut plan = Plan::legs(
            now,
            s.plan.carriage(now),
            profiles,
            self.shared.config.play(),
        );
        if std::mem::take(&mut s.stall_next) {
            plan = plan.stalling();
        }
        self.set_off(s, now, plan, StageState::Moving)
    }

    /// Its motors go along `velocity`, kept to each axis's fastest, to the last whole step
    /// within the travel on its line, a trapezoid: as grblHAL's jog is, sent to the end of
    /// the travel and cancelled.
    fn jog(&self, velocity: Velocity) -> Result<()> {
        StageCapabilities::check_velocity(&velocity)?;
        let (mut s, now) = self.now();
        s.ready(now, false)?;
        let here = s.plan.position(now);
        let v = self.capabilities.limit(&velocity);
        let end = (self.shared.config).snap(self.capabilities.jog_end(&here, &v));
        let profiles = self.profiles(&[here, end], Some(v.speed()), GrblState::Jog)?;
        let plan = Plan::legs(
            now,
            s.plan.carriage(now),
            profiles,
            self.shared.config.play(),
        );
        self.set_off(s, now, plan, StageState::Jogging)
    }

    /// A jog's cancel: it slows to rest at its acceleration, jogging until it is.
    fn stop_jog(&self) -> Result<()> {
        let (s, now) = self.now();
        s.connected()?;
        if s.plan.state(now) == GrblState::Jog && !s.plan.held() {
            return self.hold(s, now);
        }
        Ok(())
    }

    /// As grblHAL's feed hold then reset: a move or a jog slows to rest at its acceleration,
    /// moving until it is; a homing can't be held, so the reset stops it dead, in alarm
    /// (grblHAL's alarm 6).
    fn halt(&self) -> Result<()> {
        let (mut s, now) = self.now();
        s.connected()?;
        match s.plan.state(now) {
            GrblState::Run | GrblState::Jog if !s.plan.held() => self.hold(s, now),
            GrblState::Home => {
                self.shared.stop_in_alarm(&mut s, now, Alarm::HomingReset);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// As Tetera's virtual stage homes: z to its home first, then x and y, at the homing
    /// speed, then a pause to locate the switches. Once homed, its carriage is where its
    /// motors are.
    fn home(&self) -> Result<()> {
        let (mut s, now) = self.now();
        s.ready(now, true)?;
        let config = &self.shared.config;
        let here = s.plan.position(now);
        let raised = StagePos {
            z: config.home.z,
            ..here
        };
        let mut profiles = self.profiles(
            &[here, raised, config.home],
            Some(config.homing_speed),
            GrblState::Home,
        )?;
        let locate = Profile::new(config.home, config.home, None, &config.limits())?;
        profiles.push((locate, config.homing_locate, GrblState::Home));
        let plan = Plan::legs(now, s.plan.carriage(now), profiles, config.play()).homing();
        self.set_off(s, now, plan, StageState::Homing)
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        wait(&self.shared.clock, "stage", timeout, cancel, || {
            let (mut s, at) = self.stamped();
            if let Err(e) = s.connected() {
                return Look::Done(Err(e));
            }
            match s.said {
                StageState::Idle => Look::Done(Ok(self.read(&s, at))),
                StageState::Alarm => Look::Done(Err(s.in_alarm(at.mono))),
                state => {
                    let wake = Cancel::new();
                    s.waits.push(wake.clone());
                    Look::NotYet {
                        doing: format!("{state:?}").to_lowercase(),
                        end: s.plan.end(),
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
        let (mut s, _) = self.now();
        s.connected()?;
        s.backlash = backlash;
        self.shared.events.emit(StageEvent::Backlash { backlash });
        Ok(())
    }

    fn subscribe(&self) -> Receiver<StageEvent> {
        self.shared.events.subscribe()
    }

    /// Itself, so that the simulation's controls reach [`VirtualStage::inject`] and
    /// [`VirtualStage::truth`] through the trait object.
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

impl Drop for VirtualStage {
    fn drop(&mut self) {
        // Any motion's thread ends, and any wait looks again.
        let mut s = self.shared.lock();
        s.finisher.cancel();
        s.wake();
    }
}

#[cfg(test)]
mod tests;
