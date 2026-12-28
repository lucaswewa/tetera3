//! The stage: its axes and their limits, its position, moves and states, backlash
//! compensation, and its events; and the trait every stage implements, a driver, the virtual
//! stage, a fake, or a bridge to another process.
//!
//! Moves, jogs and homing start and return; [`Stage::wait`] waits until the stage is still,
//! and its events say what it is doing. Positions are in µm, speeds in µm/s (ADR-0005). The
//! states are grblHAL's (ADR-0024); the rules every device keeps are ADR-0008's.

use crate::problem::{Problem, refuse};
use crate::span::Span;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_core::{Cancel, Error, ErrorKind, Result, StagePos, Timestamp, Um};

/// One of the stage's axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// Across the sample.
    X,
    /// Along the sample.
    Y,
    /// Focus.
    Z,
}

impl Axis {
    /// All three, in order.
    pub const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

    /// Its name, as a setting: `x`, `y` or `z`.
    pub fn name(self) -> &'static str {
        match self {
            Axis::X => "x",
            Axis::Y => "y",
            Axis::Z => "z",
        }
    }

    /// Its coordinate in `pos`.
    pub fn of(self, pos: &StagePos) -> Um {
        match self {
            Axis::X => pos.x,
            Axis::Y => pos.y,
            Axis::Z => pos.z,
        }
    }

    /// `pos` with its coordinate set to `to`.
    pub fn with(self, pos: StagePos, to: Um) -> StagePos {
        match self {
            Axis::X => StagePos { x: to, ..pos },
            Axis::Y => StagePos { y: to, ..pos },
            Axis::Z => StagePos { z: to, ..pos },
        }
    }
}

/// A velocity, in µm/s along each axis: a jog's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Velocity {
    /// Along x.
    pub x: f64,
    /// Along y.
    pub y: f64,
    /// Along z.
    pub z: f64,
}

impl Velocity {
    /// `speed` µm/s along `axis` alone, below zero to go back.
    pub fn along(axis: Axis, speed: f64) -> Self {
        let mut v = Self::default();
        match axis {
            Axis::X => v.x = speed,
            Axis::Y => v.y = speed,
            Axis::Z => v.z = speed,
        }
        v
    }

    /// Its part along `axis`.
    pub fn of(&self, axis: Axis) -> f64 {
        match axis {
            Axis::X => self.x,
            Axis::Y => self.y,
            Axis::Z => self.z,
        }
    }

    /// Its speed, along its direction.
    pub fn speed(&self) -> f64 {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }
}

/// What one axis can do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AxisCapabilities {
    /// Which axis.
    pub axis: Axis,
    /// Its travel, in µm: its limits.
    pub travel: Span,
    /// Its fastest speed, in µm/s.
    pub max_speed: f64,
    /// How fast it speeds up and slows down, in µm/s²: with the speed, how long a move
    /// takes.
    pub acceleration: f64,
}

/// What a stage can do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StageCapabilities {
    /// Its maker and model.
    pub model: String,
    /// Its axes.
    pub axes: Vec<AxisCapabilities>,
    /// Its smallest step, in µm: a move ends within this of its target.
    pub resolution: Um,
    /// Where homing takes it, if it homes. A stage that doesn't home leaves alarm through
    /// [`Stage::home`] where it stands.
    pub home: Option<StagePos>,
}

impl StageCapabilities {
    /// What `axis` can do.
    pub fn axis(&self, axis: Axis) -> Result<&AxisCapabilities> {
        self.axes
            .iter()
            .find(|a| a.axis == axis)
            .ok_or_else(|| Error::invalid_argument(format!("the stage has no {axis:?} axis")))
    }

    /// Everything wrong with `backlash` for this stage, each by its axis: a value is finite,
    /// and no longer than its axis's travel. None if it takes it.
    pub fn problems(&self, backlash: &Backlash) -> Vec<Problem> {
        let mut problems = Vec::new();
        for axis in Axis::ALL {
            let b = backlash.of(axis).um();
            let Ok(a) = self.axis(axis) else {
                problems.push(Problem::new(
                    axis.name(),
                    format!("the stage has no {axis:?} axis"),
                ));
                continue;
            };
            let length = a.travel.max - a.travel.min;
            if !b.is_finite() {
                problems.push(Problem::new(axis.name(), format!("{b} µm isn't a length")));
            } else if b.abs() > length {
                problems.push(Problem::new(
                    axis.name(),
                    format!("{b} µm is longer than the axis's travel, {length} µm"),
                ));
            }
        }
        problems
    }

    /// Whether this stage takes `backlash`: an [`ErrorKind::InvalidArgument`] error naming
    /// every problem ([`StageCapabilities::problems`]) if it doesn't. Every stage checks its
    /// backlash with this.
    pub fn check(&self, backlash: &Backlash) -> Result<()> {
        refuse(&self.problems(backlash))
    }

    /// Whether `target` is within the travel of every axis: an
    /// [`ErrorKind::InvalidArgument`] error naming each coordinate that isn't, if not.
    pub fn check_target(&self, target: &StagePos) -> Result<()> {
        let mut problems = Vec::new();
        for axis in Axis::ALL {
            let to = axis.of(target).um();
            let why = match self.axis(axis) {
                Err(_) => format!("the stage has no {axis:?} axis"),
                Ok(a) if !a.travel.holds(to) => format!(
                    "{to} µm is beyond the stage's travel, {} to {} µm",
                    a.travel.min, a.travel.max
                ),
                Ok(_) => continue,
            };
            problems.push(Problem::new(axis.name(), why));
        }
        refuse(&problems)
    }

    /// Whether `speed`, in µm/s, is one a move can take: finite and above zero. The stage
    /// keeps each axis to its own fastest.
    pub fn check_speed(speed: f64) -> Result<()> {
        if speed.is_finite() && speed > 0.0 {
            return Ok(());
        }
        refuse(&[Problem::new(
            "speed",
            format!("{speed} µm/s isn't a speed above zero"),
        )])
    }

    /// Whether `v` is one a jog can take: finite, and not still.
    pub fn check_velocity(v: &Velocity) -> Result<()> {
        if Axis::ALL.iter().all(|&a| v.of(a).is_finite()) && v.speed() > 0.0 {
            return Ok(());
        }
        refuse(&[Problem::new(
            "velocity",
            format!(
                "a jog moves, at a finite speed, not at ({}, {}, {}) µm/s",
                v.x, v.y, v.z
            ),
        )])
    }

    /// `v`, slowed so that no axis goes faster than its own fastest, in the same direction.
    pub fn limit(&self, v: &Velocity) -> Velocity {
        let k = self.axes.iter().fold(1.0_f64, |k, a| {
            let along = v.of(a.axis).abs();
            if along > 0.0 {
                k.min(a.max_speed / along)
            } else {
                k
            }
        });
        Velocity {
            x: v.x * k,
            y: v.y * k,
            z: v.z * k,
        }
    }

    /// Where a jog from `from` at `v` ends: where it first reaches the end of an axis's
    /// travel, on its line. `from` is within the travel, and `v` checked.
    pub fn jog_end(&self, from: &StagePos, v: &Velocity) -> StagePos {
        // How long, at `v`, until the first axis reaches the end of its travel.
        let t = self.axes.iter().fold(f64::INFINITY, |t, a| {
            let along = v.of(a.axis);
            let to = if along > 0.0 {
                a.travel.max
            } else {
                a.travel.min
            };
            if along == 0.0 {
                t
            } else {
                t.min(((to - a.axis.of(from).um()) / along).max(0.0))
            }
        });
        self.axes.iter().fold(*from, |pos, a| {
            let to = a.axis.of(from).um() + v.of(a.axis) * t;
            a.axis.with(pos, Um(to.clamp(a.travel.min, a.travel.max)))
        })
    }
}

/// Backlash compensation: each axis reaches its targets from one side, so that the slack in
/// its drive is always taken up the same way, and where it stops doesn't depend on where it
/// came from. A move that would end against that side, or with less than the backlash of
/// travel the right way, first goes the backlash past its target, then back to it
/// ([`Backlash::path`]). Jogs and homing aren't compensated.
///
/// Each axis's value is signed: above zero, its targets are reached moving up, from below;
/// below zero, moving down; zero, it isn't compensated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Backlash {
    /// For x, in µm.
    pub x: Um,
    /// For y, in µm.
    pub y: Um,
    /// For z, in µm.
    pub z: Um,
}

impl Backlash {
    /// None on any axis.
    pub const NONE: Self = Self {
        x: Um::ZERO,
        y: Um::ZERO,
        z: Um::ZERO,
    };

    /// Its value for `axis`.
    pub fn of(&self, axis: Axis) -> Um {
        match axis {
            Axis::X => self.x,
            Axis::Y => self.y,
            Axis::Z => self.z,
        }
    }

    /// The points a compensated move from `from` to `to` passes through, `to` last: just
    /// `to`, or first a point the backlash past it along each axis that needs it, kept
    /// within the travel. An axis that doesn't move, or isn't compensated, goes straight to
    /// its target. Both ends are within the travel, and the backlash checked.
    pub fn path(&self, caps: &StageCapabilities, from: &StagePos, to: &StagePos) -> Vec<StagePos> {
        let mut via = *to;
        for axis in Axis::ALL {
            let b = self.of(axis).um();
            let delta = (axis.of(to) - axis.of(from)).um();
            let Ok(a) = caps.axis(axis) else { continue };
            if b == 0.0 || delta == 0.0 || delta * b.signum() >= b.abs() {
                continue;
            }
            let past = (axis.of(to).um() - b).clamp(a.travel.min, a.travel.max);
            via = axis.with(via, Um(past));
        }
        if via == *to {
            vec![*to]
        } else {
            vec![via, *to]
        }
    }
}

/// What a stage is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StageState {
    /// Still, and ready.
    Idle,
    /// Moving to a target.
    Moving,
    /// Jogging.
    Jogging,
    /// Homing.
    Homing,
    /// Still, after a fault or a limit, or back from a disconnection, as it can't vouch for
    /// where it is: it moves again once [`Stage::home`] takes it out, homing it, or, on a
    /// stage that doesn't home, where it stands.
    Alarm,
}

impl StageState {
    /// Whether it is still: idle, or in alarm.
    pub fn is_still(self) -> bool {
        matches!(self, StageState::Idle | StageState::Alarm)
    }
}

/// Where a stage is, what it is doing, and when it was read.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StageReading {
    /// Its position.
    pub position: StagePos,
    /// Its state.
    pub state: StageState,
    /// When it was read, by the stage's clock.
    pub at: Timestamp,
}

/// What a stage tells its subscribers.
///
/// A 1.x may add an event (ADR-0035). So a match outside this crate has an arm for one it
/// doesn't know:
///
/// ```
/// use tetera_hal::StageEvent;
///
/// fn said(event: &StageEvent) -> &'static str {
///     match event {
///         StageEvent::State { .. } => "its state changed",
///         StageEvent::Backlash { .. } => "its backlash set",
///         StageEvent::Disconnected { .. } => "disconnected",
///         StageEvent::Reconnected { .. } => "reconnected",
///         StageEvent::Error { .. } => "failed",
///         _ => "another event",
///     }
/// }
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_hal::StageEvent;
/// # fn said(event: &StageEvent) -> &'static str {
/// match event {
///     // Each named as above, and no arm for the rest.
/// #   StageEvent::State { .. } => "its state changed",
/// #   StageEvent::Backlash { .. } => "its backlash set",
/// #   StageEvent::Disconnected { .. } => "disconnected",
/// #   StageEvent::Reconnected { .. } => "reconnected",
/// #   StageEvent::Error { .. } => "failed",
/// }
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
#[non_exhaustive]
pub enum StageEvent {
    /// Its state changed, at this position.
    State {
        /// The new state.
        state: StageState,
        /// Where it was.
        position: StagePos,
    },
    /// Its backlash compensation was set.
    Backlash {
        /// How it is set now.
        backlash: Backlash,
    },
    /// The stage has gone, unplugged or silent, stopped as far as anyone knows. Until it is
    /// back, every call that needs it fails as [`ErrorKind::Hardware`].
    Disconnected {
        /// When it was found gone, on the stage's clock.
        at: Timestamp,
        /// How.
        message: String,
    },
    /// The stage is back, in alarm, as it can't vouch for where it is: a `State` event says
    /// so next. [`Stage::home`] takes it out, as from any alarm.
    Reconnected {
        /// When, on the stage's clock.
        at: Timestamp,
    },
    /// Something went wrong out of any call, such as a stall.
    Error {
        /// The kind of failure.
        kind: ErrorKind,
        /// What went wrong.
        message: String,
    },
}

/// A stage, shared by every thread that uses it.
///
/// Calls that start a motion return at once: [`Stage::move_to`], [`Stage::move_by`],
/// [`Stage::jog`] and [`Stage::home`]; [`Stage::halt`] and [`Stage::stop_jog`] start it
/// stopping. [`Stage::wait`] waits until it is still, and its events say what it does.
///
/// **Once `wait` has returned a reading,** the events up to it have been sent, and the
/// stage stays as that reading says, sending no event of a motion, until a call starts
/// another, or a fault or a disconnection comes. The contract suite checks a stage there,
/// and nowhere after a pause.
///
/// Errors: a target, speed, velocity or backlash the capabilities refuse is
/// [`ErrorKind::InvalidArgument`], whatever the stage is doing, and so is `home` out of
/// alarm on a stage that doesn't home; a motion while another is under way is
/// [`ErrorKind::Busy`]; a motion other than homing, in alarm, and a fault, are
/// [`ErrorKind::Hardware`]; while the stage is gone, every call that needs it is `Hardware`,
/// and `capabilities` and `backlash` still answer. A refused call changes nothing, and
/// sends no event.
pub trait Stage: Send + Sync {
    /// What it can do.
    fn capabilities(&self) -> StageCapabilities;

    /// Where it is, what it is doing, and when.
    fn reading(&self) -> Result<StageReading>;

    /// Starts a move to `target`, at `speed` µm/s along its path or as fast as it goes,
    /// compensated for backlash, checked by [`StageCapabilities::check_target`] and
    /// [`StageCapabilities::check_speed`].
    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()>;

    /// Starts a move by `delta` from where it is, as [`Stage::move_to`].
    fn move_by(&self, delta: StagePos, speed: Option<f64>) -> Result<()> {
        let here = self.reading()?.position;
        let target = StagePos::new(here.x + delta.x, here.y + delta.y, here.z + delta.z);
        self.move_to(target, speed)
    }

    /// Starts jogging at `velocity`, checked by [`StageCapabilities::check_velocity`], each
    /// axis kept to its fastest, until [`Stage::stop_jog`], [`Stage::halt`], or the end of
    /// its travel.
    fn jog(&self, velocity: Velocity) -> Result<()>;

    /// Starts a jog stopping: [`Stage::wait`] then gives its reading, idle, where it
    /// stopped. Nothing, if it isn't jogging.
    fn stop_jog(&self) -> Result<()>;

    /// Starts whatever it is doing stopping: [`Stage::wait`] then gives its reading, idle,
    /// where it stopped. Nothing, if it is still already, in alarm too: only
    /// [`Stage::home`] takes it out. A homing halted is left in alarm, as grblHAL's reset
    /// leaves it: it didn't finish, so the stage can't vouch for where it is, and `wait` says
    /// so as a `Hardware` error until it is homed again.
    fn halt(&self) -> Result<()>;

    /// The way out of alarm.
    ///
    /// On a stage that homes, it starts homing, from idle or from alarm; halted, the homing
    /// leaves the stage in alarm.
    ///
    /// On a stage that doesn't home, whose capabilities give no home, it takes the stage out
    /// of alarm where it stands, before it returns. The stage is then idle, at the position
    /// it reads, which it can't vouch for, and a `State` event says so; [`Stage::wait`]
    /// gives that reading at once. Out of alarm, such a stage refuses `home`, as
    /// [`ErrorKind::InvalidArgument`], whatever it is doing.
    fn home(&self) -> Result<()>;

    /// Waits until it is still, and gives its reading then; at once if it is. In alarm, it
    /// is a `Hardware` error. Past `timeout`, by the stage's clock, it is
    /// [`ErrorKind::Timeout`]; once `cancel` is cancelled, [`ErrorKind::Cancelled`].
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading>;

    /// Its backlash compensation.
    fn backlash(&self) -> Backlash;

    /// Sets its backlash compensation, checked by [`StageCapabilities::check`], for the
    /// moves that start from now on.
    fn set_backlash(&self, backlash: Backlash) -> Result<()>;

    /// A channel of its events from now on.
    fn subscribe(&self) -> Receiver<StageEvent>;

    /// The stage as its own type, for a crate that knows its kind: a simulator's controls,
    /// or a driver's own features. `None` unless the implementation offers it, as
    /// `Some(self)`, which [`FakeStage`](crate::fake::FakeStage) does. Never for what this
    /// trait already says (ADR-0008, rule 9): a position, a state or an event is the
    /// trait's, so that every stage serves it.
    ///
    /// A test reaches the fake's faults through the trait object a host holds:
    ///
    /// ```
    /// use std::sync::Arc;
    /// use tetera_core::{ErrorKind, ManualClock};
    /// use tetera_hal::Stage;
    /// use tetera_hal::fake::{FakeStage, Pace, StageFault};
    ///
    /// let stage: Arc<dyn Stage> =
    ///     Arc::new(FakeStage::new(Arc::new(ManualClock::default()), Pace::Instant));
    /// let fake = (stage.as_any())
    ///     .and_then(|any| any.downcast_ref::<FakeStage>())
    ///     .expect("the fake, as its own type");
    /// fake.inject(StageFault::Disconnect);
    /// assert_eq!(stage.reading().unwrap_err().kind(), ErrorKind::Hardware);
    /// ```
    fn as_any(&self) -> Option<&dyn Any> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> StageCapabilities {
        let axis = |axis, max: f64, max_speed| AxisCapabilities {
            axis,
            travel: Span { min: 0.0, max },
            max_speed,
            acceleration: 10.0 * max_speed,
        };
        StageCapabilities {
            model: "a stage".into(),
            axes: vec![
                axis(Axis::X, 100.0, 10.0),
                axis(Axis::Y, 50.0, 10.0),
                axis(Axis::Z, 10.0, 1.0),
            ],
            resolution: Um(0.1),
            home: Some(StagePos::default()),
        }
    }

    fn at(x: f64, y: f64, z: f64) -> StagePos {
        StagePos::new(Um(x), Um(y), Um(z))
    }

    #[test]
    fn each_axis_reads_and_sets_its_own_coordinate() {
        let pos = at(1.0, 2.0, 3.0);
        let read: Vec<f64> = Axis::ALL.iter().map(|a| a.of(&pos).um()).collect();
        assert_eq!(read, [1.0, 2.0, 3.0]);
        assert_eq!(Axis::X.with(pos, Um(9.0)), at(9.0, 2.0, 3.0));
        assert_eq!(Axis::Y.with(pos, Um(9.0)), at(1.0, 9.0, 3.0));
        assert_eq!(Axis::Z.with(pos, Um(9.0)), at(1.0, 2.0, 9.0));
        let v = Velocity::along(Axis::Y, -3.0);
        assert_eq!(
            (v.of(Axis::X), v.of(Axis::Y), v.of(Axis::Z)),
            (0.0, -3.0, 0.0)
        );
        let b = Backlash {
            z: Um(-2.0),
            ..Backlash::NONE
        };
        assert_eq!((b.of(Axis::X), b.of(Axis::Z)), (Um(0.0), Um(-2.0)));
    }

    #[test]
    fn targets_beyond_the_travel_speeds_at_or_below_zero_and_still_jogs_are_refused() {
        let caps = caps();
        caps.check_target(&at(0.0, 0.0, 0.0)).unwrap();
        caps.check_target(&at(100.0, 50.0, 10.0)).unwrap();
        for (target, says) in [
            (
                at(100.5, 0.0, 0.0),
                "x: 100.5 µm is beyond the stage's travel, 0 to 100 µm",
            ),
            (at(0.0, -1.0, 0.0), "y: -1 µm"),
            (at(0.0, 0.0, 10.5), "z: 10.5 µm"),
            (at(f64::NAN, 0.0, 0.0), "x: NaN µm"),
            (
                at(-1.0, 0.0, 11.0),
                "x: -1 µm is beyond the stage's travel, 0 to 100 µm; z: 11 µm is beyond",
            ),
        ] {
            let e = caps.check_target(&target).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert!(e.message().contains(says), "{e}");
        }
        let without_z = StageCapabilities {
            axes: caps.axes[..2].to_vec(),
            ..caps.clone()
        };
        let e = without_z.check_target(&at(0.0, 0.0, 0.0)).unwrap_err();
        assert_eq!(e.message(), "z: the stage has no Z axis");
        StageCapabilities::check_speed(0.001).unwrap();
        for speed in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let e = StageCapabilities::check_speed(speed).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert!(e.message().starts_with("speed: "), "{e}");
        }
        StageCapabilities::check_velocity(&Velocity::along(Axis::Z, -0.5)).unwrap();
        for v in [
            Velocity::default(),
            Velocity::along(Axis::X, f64::NAN),
            Velocity::along(Axis::Y, f64::INFINITY),
        ] {
            let e = StageCapabilities::check_velocity(&v).unwrap_err();
            assert!(e.message().starts_with("velocity: a jog moves"), "{e}");
        }
    }

    #[test]
    fn a_jog_is_kept_to_each_axis_fastest_and_ends_at_the_first_end_of_travel() {
        let caps = caps();
        let v = caps.limit(&Velocity {
            x: 40.0,
            y: 0.0,
            z: -2.0,
        });
        assert_eq!((v.x, v.y, v.z), (10.0, 0.0, -0.5), "z is the slower");
        let v = caps.limit(&Velocity::along(Axis::X, 5.0));
        assert_eq!(v.x, 5.0, "slow enough already");
        let from = at(10.0, 10.0, 5.0);
        let end = caps.jog_end(
            &from,
            &Velocity {
                x: 1.0,
                y: 1.0,
                z: 0.0,
            },
        );
        assert_eq!(end, at(50.0, 50.0, 5.0), "y reaches its end first");
        let end = caps.jog_end(&from, &Velocity::along(Axis::Z, -3.0));
        assert_eq!(end, at(10.0, 10.0, 0.0));
        let edge = at(100.0, 10.0, 5.0);
        assert_eq!(caps.jog_end(&edge, &Velocity::along(Axis::X, 1.0)), edge);
    }

    #[test]
    fn a_compensated_move_goes_past_its_target_only_when_it_must() {
        let caps = caps();
        let b = Backlash {
            x: Um(2.0),
            y: Um(0.0),
            z: Um(-1.0),
        };
        let path = |from, to| b.path(&caps, &from, &to);
        // Up in x and down in z, by more than their backlash: straight there.
        assert_eq!(
            path(at(10.0, 0.0, 5.0), at(20.0, 0.0, 3.0)),
            [at(20.0, 0.0, 3.0)]
        );
        // Down in x: 2 µm below, then up to it. Up in z: 1 µm above, then down.
        assert_eq!(
            path(at(20.0, 0.0, 3.0), at(10.0, 0.0, 4.0)),
            [at(8.0, 0.0, 5.0), at(10.0, 0.0, 4.0)]
        );
        // Up in x, but by less than its backlash: back past it first.
        assert_eq!(
            path(at(10.0, 0.0, 5.0), at(11.0, 0.0, 5.0)),
            [at(9.0, 0.0, 5.0), at(11.0, 0.0, 5.0)]
        );
        // y isn't compensated, and an axis that doesn't move stays put.
        assert_eq!(
            path(at(10.0, 30.0, 5.0), at(10.0, 20.0, 5.0)),
            [at(10.0, 20.0, 5.0)]
        );
        // At the bottom of its travel, x can't go below it.
        assert_eq!(
            path(at(20.0, 0.0, 5.0), at(1.0, 0.0, 5.0)),
            [at(0.0, 0.0, 5.0), at(1.0, 0.0, 5.0)]
        );
        assert_eq!(
            path(at(20.0, 0.0, 5.0), at(0.0, 0.0, 5.0)),
            [at(0.0, 0.0, 5.0)]
        );
        assert_eq!(
            Backlash::NONE.path(&caps, &at(20.0, 0.0, 5.0), &at(1.0, 0.0, 5.0)),
            [at(1.0, 0.0, 5.0)]
        );
    }

    #[test]
    fn a_backlash_longer_than_the_travel_or_not_finite_is_refused_naming_each_axis() {
        let caps = caps();
        caps.check(&Backlash::NONE).unwrap();
        let longest = Backlash {
            x: Um(-100.0),
            y: Um(50.0),
            z: Um(10.0),
        };
        caps.check(&longest).unwrap();
        assert!(caps.problems(&longest).is_empty());
        for (b, says) in [
            (
                Backlash {
                    z: Um(10.5),
                    ..Backlash::NONE
                },
                "z: 10.5 µm is longer than the axis's travel, 10 µm",
            ),
            (
                Backlash {
                    x: Um(-100.5),
                    ..Backlash::NONE
                },
                "x: -100.5 µm is longer",
            ),
            (
                Backlash {
                    y: Um(f64::NAN),
                    ..Backlash::NONE
                },
                "y: NaN µm isn't a length",
            ),
        ] {
            let e = caps.check(&b).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert!(e.message().starts_with(says), "{e}");
        }
        // Every problem, each with its axis, in one error.
        let bad = Backlash {
            x: Um(f64::INFINITY),
            y: Um(0.0),
            z: Um(-11.0),
        };
        let problems = caps.problems(&bad);
        let settings: Vec<&str> = problems.iter().map(|p| p.setting.as_str()).collect();
        assert_eq!(settings, ["x", "z"]);
        assert_eq!(
            caps.check(&bad).unwrap_err().message(),
            "x: inf µm isn't a length; z: -11 µm is longer than the axis's travel, 10 µm"
        );
        let without_z = StageCapabilities {
            axes: caps.axes[..2].to_vec(),
            ..caps.clone()
        };
        assert_eq!(
            without_z.problems(&Backlash::NONE),
            [Problem::new("z", "the stage has no Z axis")]
        );
        let json = serde_json::to_string(&problems[0]).unwrap();
        assert_eq!(json, r#"{"setting":"x","message":"inf µm isn't a length"}"#);
        assert_eq!(refuse(&[]).map_err(|e| e.kind()), Ok(()));
    }

    #[test]
    fn only_idle_and_alarm_are_still() {
        use StageState::*;
        let still: Vec<bool> = [Idle, Moving, Jogging, Homing, Alarm]
            .iter()
            .map(|s| s.is_still())
            .collect();
        assert_eq!(still, [true, false, false, false, true]);
    }

    #[test]
    fn capabilities_readings_and_events_round_trip_through_json() {
        let caps = caps();
        let json = serde_json::to_string(&caps).unwrap();
        assert!(json.contains(r#""axis":"z""#) && json.contains(r#""resolution":0.1"#));
        assert_eq!(
            serde_json::from_str::<StageCapabilities>(&json).unwrap(),
            caps
        );
        let reading = StageReading {
            position: at(1.0, 2.0, 3.0),
            state: StageState::Alarm,
            at: Timestamp::default(),
        };
        let json = serde_json::to_string(&reading).unwrap();
        assert!(json.contains(r#""state":"alarm""#), "{json}");
        assert_eq!(
            serde_json::from_str::<StageReading>(&json).unwrap(),
            reading
        );
        for event in [
            StageEvent::State {
                state: StageState::Alarm,
                position: at(1.0, 2.0, 3.0),
            },
            StageEvent::Backlash {
                backlash: Backlash {
                    z: Um(2.0),
                    ..Backlash::NONE
                },
            },
            StageEvent::Disconnected {
                at: Timestamp::default(),
                message: "unplugged".into(),
            },
            StageEvent::Reconnected {
                at: Timestamp::default(),
            },
            StageEvent::Error {
                kind: ErrorKind::Hardware,
                message: "stalled".into(),
            },
        ] {
            let json = serde_json::to_string(&event).unwrap();
            assert_eq!(serde_json::from_str::<StageEvent>(&json).unwrap(), event);
        }
        assert_eq!(
            serde_json::to_string(&StageEvent::Error {
                kind: ErrorKind::Hardware,
                message: "x".into()
            })
            .unwrap(),
            r#"{"event":"error","kind":"hardware","message":"x"}"#
        );
        let schema = serde_json::to_string(&schemars::schema_for!(StageCapabilities)).unwrap();
        assert!(schema.contains("max_speed"), "{schema}");
    }
}
