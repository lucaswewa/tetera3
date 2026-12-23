//! The `stage` Thing (ADR-0021), over the host's [`Stage`], whatever stage it is: microscope's
//! `stage` Thing, ported onto the HAL's moves, with Tetera's waits until the stage is still.
//!
//! - **Its frame:** positions are in µm, counted from the point `set_zero_position` set, the
//!   stage's own origin until then, along each axis the other way from the stage where
//!   `axis_inverted` says so. The stage itself, and the workflows that drive it, keep the
//!   stage's own frame.
//! - **Moves** (`move_relative`, `move_absolute`, `move_to_origin`, and `home`) take the
//!   instrument lock and wait until the stage is still: they give where it stopped.
//!   Cancelling one halts the stage. One that a jog or a halt stops ends where it stopped,
//!   and its log says so. `set_zero_position` takes the lock too (ADR-0012).
//! - **Jogs take no lock:** `jog` starts a move by what it is given and returns at once.
//!   The latest wins: a motion under way is halted first. `stop: true` halts, as `halt`
//!   does, which waits until the stage is still.
//! - **Observation:** `position`, `moving` and `state` follow the stage's events, and while it
//!   moves its position is read every 20 ms, as microscope read it; `arrived` says where it
//!   came to rest after each motion.
//! - **Its own settings,** kept for the owner `stage`: the backlash compensation once it is
//!   set here, put back on the stage at start; and the axes' inversions. The origin isn't
//!   kept: the server's start puts it back at the stage's own.

use crate::device::{self, Affordances, Provider, locked};
use crate::extra::{self, Claimed, Extended, Made, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::future::Future;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::Duration;
use teta_wot::PropValue;
use teta_wot::prelude::{
    Action, ActionCtx, ActionError, DataProperty, Event, EventSpec, FromConfig, FunctionalProperty,
    NoInput, Prop, PropertyError, Server, Thing, ThingCtx, ThingDefinition,
};
use tetera_api_core::{Host, error, lock, names, units};
use tetera_core::{Cancel, Error, ErrorKind, Result, StagePos, Um};
use tetera_ext_api::job::{InstrumentLock, LockUse};
use tetera_ext_api::ui::{OwnerId, Panel, Settings, SettingsStore};
use tetera_ext_api::workflow::Role;
use tetera_hal::{Axis, Backlash, Stage, StageCapabilities, StageEvent, StageReading, StageState};

/// How often the position is read while the stage moves and tells nothing, as microscope
/// read it. In real time, as [`LOOK`] is: it is how often the Thing looks, not a time the
/// instrument keeps, and the stage's events are passed on as they come.
const POLL: Duration = Duration::from_millis(20);

/// How often the follower looks whether it is to stop, while the stage is still and tells
/// nothing.
const LOOK: Duration = Duration::from_millis(100);

/// How long a motion is waited for, by the stage's clock, before its action fails as timed
/// out: longer than any move across a stage's travel takes.
const MOTION_WAIT: Duration = Duration::from_secs(600);

/// How long a halt is waited for, by the stage's clock.
const HALT_WAIT: Duration = Duration::from_secs(30);

/// How many times a jog starts again when another motion starts first.
const JOG_TRIES: usize = 3;

/// The owner the stage Thing's own settings are kept for.
const OWNER: &str = "stage";

/// Its properties, as its definition gives them.
const PROPERTIES: &[&str] = &[
    "position",
    "moving",
    "state",
    "axis_names",
    "um_per_step",
    "backlash_steps",
    "axis_inverted",
    "capabilities",
    names::SETTINGS_UI,
];

/// Its actions, as its definition gives them.
const ACTIONS: &[&str] = &[
    "move_relative",
    "move_absolute",
    "move_to_origin",
    "set_zero_position",
    "jog",
    "halt",
    "home",
];

/// Its events, as its definition gives them.
const EVENTS: &[&str] = &["arrived"];

/// A step's length along each axis, in µm.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub(crate) struct AxisScale {
    /// Along x.
    pub(crate) x: f64,
    /// Along y.
    pub(crate) y: f64,
    /// Along z.
    pub(crate) z: f64,
}

/// A number of steps along each axis, signed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AxisSteps {
    /// Along x.
    pub(crate) x: i64,
    /// Along y.
    pub(crate) y: i64,
    /// Along z.
    pub(crate) z: i64,
}

impl AxisSteps {
    /// Its steps along `axis`.
    fn of(&self, axis: Axis) -> i64 {
        match axis {
            Axis::X => self.x,
            Axis::Y => self.y,
            Axis::Z => self.z,
        }
    }
}

/// Whether each axis counts the other way from the stage's own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AxisInverted {
    /// x.
    pub(crate) x: bool,
    /// y.
    pub(crate) y: bool,
    /// z.
    pub(crate) z: bool,
}

impl AxisInverted {
    /// Whether `axis` counts the other way.
    fn of(&self, axis: Axis) -> bool {
        match axis {
            Axis::X => self.x,
            Axis::Y => self.y,
            Axis::Z => self.z,
        }
    }
}

/// How far to move along each axis, in µm.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct MoveRelative {
    /// Along x, in µm: none if not given.
    pub(crate) x: f64,
    /// Along y, in µm: none if not given.
    pub(crate) y: f64,
    /// Along z, in µm: none if not given.
    pub(crate) z: f64,
}

/// Where to move to, in µm.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct MoveAbsolute {
    /// Along x, in µm: where it is, if not given.
    pub(crate) x: Option<f64>,
    /// Along y, in µm: where it is, if not given.
    pub(crate) y: Option<f64>,
    /// Along z, in µm: where it is, if not given.
    pub(crate) z: Option<f64>,
}

/// A jog: how far to move along each axis, in µm, or a stop.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Jog {
    /// Along x, in µm: none if not given.
    pub(crate) x: f64,
    /// Along y, in µm: none if not given.
    pub(crate) y: f64,
    /// Along z, in µm: none if not given.
    pub(crate) z: f64,
    /// Halts the stage, in place of a move.
    pub(crate) stop: bool,
}

/// The stage Thing's own settings, kept for [`OWNER`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Kept {
    /// The backlash compensation, in steps along each axis, in the stage's own frame, once
    /// it has been set here: the stage's own until then.
    backlash_steps: Option<AxisSteps>,
    /// Whether each axis counts the other way from the stage's own.
    axis_inverted: AxisInverted,
}

/// The Thing's frame over the stage's own: the point it counts from, in the stage's own
/// coordinates, and the axes it counts the other way.
#[derive(Debug, Clone, Copy, Default)]
struct Frame {
    origin: StagePos,
    inverted: AxisInverted,
}

impl Frame {
    fn sign(&self, axis: Axis) -> f64 {
        if self.inverted.of(axis) { -1.0 } else { 1.0 }
    }

    /// `at`, in the stage's own coordinates, as the Thing shows it.
    fn shown(&self, at: StagePos) -> StagePos {
        along(|axis| self.sign(axis) * (axis.of(&at).0 - axis.of(&self.origin).0))
    }

    /// `shown`, as the Thing shows it, in the stage's own coordinates.
    fn stage(&self, shown: StagePos) -> StagePos {
        along(|axis| axis.of(&self.origin).0 + self.sign(axis) * axis.of(&shown).0)
    }

    /// The displacement `by`, as the Thing shows it, in the stage's own coordinates.
    fn displacement(&self, by: StagePos) -> StagePos {
        along(|axis| self.sign(axis) * axis.of(&by).0)
    }
}

/// The position whose coordinate along each axis `of` gives, in µm.
fn along(of: impl Fn(Axis) -> f64) -> StagePos {
    StagePos::new(Um(of(Axis::X)), Um(of(Axis::Y)), Um(of(Axis::Z)))
}

/// `a` and `b`, added.
fn plus(a: StagePos, b: StagePos) -> StagePos {
    along(|axis| axis.of(&a).0 + axis.of(&b).0)
}

/// `at`, for a log.
fn said(at: &StagePos) -> String {
    format!("({}, {}, {}) µm", at.x.0, at.y.0, at.z.0)
}

/// Sets `prop` to `value`, if it isn't that already: its observers are told only of changes.
fn put<V: PropValue + PartialEq>(prop: &Prop<V>, value: V) {
    if prop.read(|now| *now != value) {
        // Its properties have no constraints, so nothing is refused.
        let _ = prop.set(value);
    }
}

/// The stage, served as a Thing.
pub(crate) struct StageThing {
    stage: Arc<dyn Stage>,
    /// What it can do, as it said when the Thing was made.
    caps: StageCapabilities,
    lock: Arc<dyn InstrumentLock>,
    store: Arc<dyn SettingsStore>,
    owner: OwnerId,
    settings: Settings,
    frame: Mutex<Frame>,
    provider: Option<Provider>,
    affordances: Affordances,
    position: Prop<StagePos>,
    moving: Prop<bool>,
    state: Prop<StageState>,
    arrived: Event<StagePos>,
    /// Held while what was seen of the stage is put, so that `arrived` is said once.
    seeing: Mutex<()>,
    /// The thread that follows the stage, and what stops it, while the Thing runs.
    follower: Mutex<Option<(Cancel, JoinHandle<()>)>>,
}

impl StageThing {
    /// The Thing of `host`'s stage, `stage`: its own settings, as kept, read now; with its
    /// provider's settings, as the properties its definition is to have.
    pub(crate) fn new(host: &Host, stage: Arc<dyn Stage>) -> Result<Made<Self>> {
        let settings = Settings::typed::<Kept>(1)?;
        let owner = OwnerId::new(OWNER)?;
        let store = host.settings().clone();
        let kept: Kept = settings.read_as(&*store, &owner).unwrap_or_else(|e| {
            tracing::warn!("the stage's own settings don't read, and are taken as unset: {e}");
            Kept::default()
        });
        let provider = Provider::of(host, Role::Stage);
        let mut taken = extra::taken(&[PROPERTIES, ACTIONS, EVENTS]);
        let extras = extra::settings(names::STAGE, provider.as_ref(), &mut taken);
        let affordances = Affordances::new(names::STAGE, PROPERTIES, ACTIONS).with(&extras);
        let thing = Self {
            caps: stage.capabilities(),
            stage,
            lock: host.jobs().lock(),
            store,
            owner,
            settings,
            frame: Mutex::new(Frame {
                origin: StagePos::default(),
                inverted: kept.axis_inverted,
            }),
            provider,
            affordances,
            position: Prop::new(StagePos::default()),
            moving: Prop::new(false),
            state: Prop::new(StageState::Idle),
            arrived: Event::new(),
            seeing: Mutex::new(()),
            follower: Mutex::new(None),
        };
        Ok(Made::new(thing, extras))
    }

    fn frame(&self) -> Frame {
        *locked(&self.frame)
    }

    /// The provider's panel: an empty one, for a stage no provider made.
    fn panel(&self) -> Panel {
        (self.provider.as_ref()).map_or_else(Panel::default, |p| p.panel.clone())
    }

    /// The length of a step: the stage's resolution, its coarsest axis's step (P1.01).
    fn step(&self) -> f64 {
        let step = self.caps.resolution.0;
        if step > 0.0 { step } else { 1.0 }
    }

    /// `backlash`, in steps.
    fn steps(&self, backlash: Backlash) -> AxisSteps {
        let steps = |axis| {
            let steps = (backlash.of(axis).0 / self.step()).round();
            // Within the travel, which the stage keeps it to, it fits.
            steps as i64
        };
        AxisSteps {
            x: steps(Axis::X),
            y: steps(Axis::Y),
            z: steps(Axis::Z),
        }
    }

    /// `steps` of backlash, in µm.
    fn backlash(&self, steps: AxisSteps) -> Backlash {
        let um = |axis| Um(steps.of(axis) as f64 * self.step());
        Backlash {
            x: um(Axis::X),
            y: um(Axis::Y),
            z: um(Axis::Z),
        }
    }

    /// `target`, kept within each axis's travel, as a jog is.
    fn within_travel(&self, target: StagePos) -> StagePos {
        (self.caps.axes.iter()).fold(target, |at, a| {
            let to = a.axis.of(&at).0.max(a.travel.min).min(a.travel.max);
            a.axis.with(at, Um(to))
        })
    }

    /// Whether `at` is where a move to `target` ends: within a step of it along each axis.
    fn reached(&self, at: &StagePos, target: &StagePos) -> bool {
        let near = self.step() * (1.0 + 1e-9);
        (self.caps.axes.iter()).all(|a| (a.axis.of(at).0 - a.axis.of(target).0).abs() <= near)
    }

    /// Puts what was seen of the stage, `at` in its own coordinates and in `state`: its
    /// position, whether it moves, and, once it has come to rest, that it arrived.
    fn saw(&self, at: StagePos, state: StageState) {
        let _seeing = locked(&self.seeing);
        let shown = self.frame().shown(at);
        let was_moving = self.moving.get();
        put(&self.position, shown);
        put(&self.state, state);
        put(&self.moving, !state.is_still());
        if was_moving && state.is_still() {
            self.arrived.emit(shown);
        }
    }

    /// Reads the stage, and puts what it says. One that can't be read keeps what was seen,
    /// until it tells otherwise.
    fn refresh(&self) {
        match self.stage.reading() {
            Ok(reading) => self.saw(reading.position, reading.state),
            Err(e) => tracing::debug!("the stage can't be read: {e}"),
        }
    }

    /// Takes the stage as stopped, in alarm, while it is gone, as a stage is once it is back:
    /// where it was seen last, and not read again until it says it moves.
    fn gone(&self) {
        let _seeing = locked(&self.seeing);
        put(&self.state, StageState::Alarm);
        put(&self.moving, false);
    }

    /// What the stage told.
    fn told(&self, event: StageEvent) {
        match event {
            StageEvent::State { state, position } => self.saw(position, state),
            StageEvent::Backlash { .. } => {}
            StageEvent::Disconnected { message, .. } => {
                tracing::warn!("the stage has gone: {message}");
                self.gone();
            }
            StageEvent::Reconnected { .. } => tracing::info!("the stage is back"),
            StageEvent::Error { kind, message } => {
                tracing::warn!("the stage failed: {}: {message}", kind.name());
            }
        }
    }

    /// What starting needs: the panel's bindings checked, the backlash kept put back on the
    /// stage, what it is now read, and the follower started.
    fn begin(self: &Arc<Self>, server: &Server) {
        let panel = self.panel();
        self.affordances.started(server, &[("panel", &panel)]);
        match self.settings.read_as::<Kept>(&*self.store, &self.owner) {
            Ok(Kept {
                backlash_steps: Some(steps),
                ..
            }) => {
                if let Err(e) = self.stage.set_backlash(self.backlash(steps)) {
                    tracing::warn!("the stage refused the backlash kept for it: {e}");
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("the stage's own settings don't read: {e}"),
        }
        // Told from before it is read, so that nothing between is missed.
        let events = self.stage.subscribe();
        self.refresh();
        let stop = Cancel::new();
        let (thing, stopping) = (Arc::downgrade(self), stop.clone());
        let spawned = std::thread::Builder::new()
            .name("stage thing".into())
            .spawn(move || follow(&thing, &events, &stopping));
        match spawned {
            Ok(thread) => *locked(&self.follower) = Some((stop, thread)),
            Err(e) => tracing::error!("the stage's position won't be followed: {e}"),
        }
    }

    /// Takes the instrument lock for `kind`, titled `title`, starts the motion `start`
    /// starts, which gives its target in the stage's own coordinates if it has one, and
    /// waits until the stage is still: where it is then, as the Thing shows it.
    async fn motion<F>(
        self: Arc<Self>,
        ctx: ActionCtx,
        kind: &str,
        title: &str,
        start: F,
    ) -> std::result::Result<StagePos, ActionError>
    where
        F: FnOnce(&StageThing) -> Result<Option<StagePos>> + Send + 'static,
    {
        let claim = lock::claim(&ctx, kind, title, &device::owner(&ctx));
        let _held = lock::hold(self.lock.clone(), LockUse::Exclusive, claim).await?;
        let thing = self.clone();
        let ended = device::blocking(&ctx, move |cancel| -> Result<StagePos> {
            let target = start(&thing)?;
            let reading = thing.until_still(cancel)?;
            if let Some(target) = target
                && !thing.reached(&reading.position, &target)
            {
                tracing::info!(
                    "the stage stopped short of {}, at {}",
                    said(&thing.frame().shown(target)),
                    said(&thing.frame().shown(reading.position))
                );
            }
            Ok(thing.frame().shown(reading.position))
        });
        ended.await.map_err(error::action)
    }

    /// Waits until the stage is still: its reading then. Cancelled, it halts the stage, and
    /// waits for that.
    fn until_still(&self, cancel: &Cancel) -> Result<StageReading> {
        match self.stage.wait(MOTION_WAIT, cancel) {
            Err(e) if e.kind() == ErrorKind::Cancelled => {
                tracing::info!("cancelled: the stage is halted");
                let halted = (self.stage.halt())
                    .and_then(|()| self.stage.wait(HALT_WAIT, &Cancel::new()).map(drop));
                if let Err(halt) = halted {
                    tracing::warn!("the stage didn't halt: {halt}");
                }
                Err(e)
            }
            other => other,
        }
    }

    async fn move_relative(
        self: Arc<Self>,
        ctx: ActionCtx,
        by: MoveRelative,
    ) -> std::result::Result<StagePos, ActionError> {
        let title = "Moving the stage";
        self.motion(ctx, "stage.move_relative", title, move |t| {
            let by = t.frame().displacement(along(|axis| match axis {
                Axis::X => by.x,
                Axis::Y => by.y,
                Axis::Z => by.z,
            }));
            let target = plus(t.stage.reading()?.position, by);
            t.stage.move_to(target, None)?;
            Ok(Some(target))
        })
        .await
    }

    async fn move_absolute(
        self: Arc<Self>,
        ctx: ActionCtx,
        to: MoveAbsolute,
    ) -> std::result::Result<StagePos, ActionError> {
        let title = "Moving the stage";
        self.motion(ctx, "stage.move_absolute", title, move |t| {
            let frame = t.frame();
            let here = frame.shown(t.stage.reading()?.position);
            let shown = along(|axis| {
                let given = match axis {
                    Axis::X => to.x,
                    Axis::Y => to.y,
                    Axis::Z => to.z,
                };
                given.unwrap_or(axis.of(&here).0)
            });
            let target = frame.stage(shown);
            t.stage.move_to(target, None)?;
            Ok(Some(target))
        })
        .await
    }

    async fn move_to_origin(
        self: Arc<Self>,
        ctx: ActionCtx,
    ) -> std::result::Result<StagePos, ActionError> {
        let title = "Moving the stage to its origin";
        self.motion(ctx, "stage.move_to_origin", title, |t| {
            let target = t.frame().stage(StagePos::default());
            t.stage.move_to(target, None)?;
            Ok(Some(target))
        })
        .await
    }

    async fn home(self: Arc<Self>, ctx: ActionCtx) -> std::result::Result<StagePos, ActionError> {
        self.motion(ctx, "stage.home", "Homing the stage", |t| {
            t.stage.home()?;
            Ok(t.caps.home)
        })
        .await
    }

    async fn set_zero_position(
        self: Arc<Self>,
        ctx: ActionCtx,
    ) -> std::result::Result<StagePos, ActionError> {
        let title = "Setting the stage's origin";
        let claim = lock::claim(&ctx, "stage.set_zero_position", title, &device::owner(&ctx));
        let _held = lock::hold(self.lock.clone(), LockUse::Exclusive, claim).await?;
        let thing = self.clone();
        let set = device::blocking(&ctx, move |_| -> Result<StagePos> {
            let reading = thing.stage.reading()?;
            locked(&thing.frame).origin = reading.position;
            thing.saw(reading.position, reading.state);
            tracing::info!("the stage's origin is now its {}", said(&reading.position));
            Ok(thing.frame().shown(reading.position))
        });
        set.await.map_err(error::action)
    }

    async fn jog(
        self: Arc<Self>,
        ctx: ActionCtx,
        jog: Jog,
    ) -> std::result::Result<StagePos, ActionError> {
        let thing = self.clone();
        let started = device::blocking(&ctx, move |cancel| thing.jog_now(jog, cancel));
        started.await.map_err(error::action)
    }

    /// Starts `jog`, halting what is under way first: where the stage is then, as the Thing
    /// shows it.
    fn jog_now(&self, jog: Jog, cancel: &Cancel) -> Result<StagePos> {
        let frame = self.frame();
        if jog.stop {
            self.stage.halt()?;
            return Ok(frame.shown(self.stage.reading()?.position));
        }
        let by = frame.displacement(along(|axis| match axis {
            Axis::X => jog.x,
            Axis::Y => jog.y,
            Axis::Z => jog.z,
        }));
        if by == StagePos::default() {
            return Ok(frame.shown(self.stage.reading()?.position));
        }
        for _ in 0..JOG_TRIES {
            let mut reading = self.stage.reading()?;
            if reading.state == StageState::Homing {
                // A homing halted leaves the stage in alarm: a jog doesn't.
                return Err(Error::busy("the stage is homing: halt it to jog"));
            }
            if !reading.state.is_still() {
                // The latest jog wins: what is under way stops first.
                self.stage.halt()?;
                reading = self.stage.wait(HALT_WAIT, cancel)?;
            }
            let target = self.within_travel(plus(reading.position, by));
            match self.stage.move_to(target, None) {
                // Another motion started meanwhile: it is halted in turn.
                Err(e) if e.kind() == ErrorKind::Busy => {}
                Err(e) => return Err(e),
                Ok(()) => return Ok(frame.shown(self.stage.reading()?.position)),
            }
        }
        Err(Error::busy(
            "the stage kept starting other motions, and the jog didn't start",
        ))
    }

    async fn halt(self: Arc<Self>, ctx: ActionCtx) -> std::result::Result<StagePos, ActionError> {
        let thing = self.clone();
        let halted = device::blocking(&ctx, move |cancel| thing.halt_now(cancel));
        halted.await.map_err(error::action)
    }

    /// Halts the stage, and waits until it is still: where it is then, as the Thing shows it.
    fn halt_now(&self, cancel: &Cancel) -> Result<StagePos> {
        self.stage.halt()?;
        let at = match self.stage.wait(HALT_WAIT, cancel) {
            Ok(reading) => reading.position,
            // A homing halted is left in alarm, still, where it stopped.
            Err(e) if e.kind() == ErrorKind::Hardware => self.stage.reading()?.position,
            Err(e) => return Err(e),
        };
        Ok(self.frame().shown(at))
    }

    /// Sets the stage's backlash compensation to `steps`, and keeps it for the next start.
    fn set_backlash_steps(&self, steps: AxisSteps) -> std::result::Result<(), PropertyError> {
        let value = json!(steps);
        let refused = |e: Error| error::property(e, Some(&value));
        self.stage
            .set_backlash(self.backlash(steps))
            .map_err(refused)?;
        let kept = self
            .settings
            .set(&*self.store, &self.owner, "backlash_steps", value.clone());
        kept.map(drop).map_err(refused)
    }

    /// Counts each axis as `inverted` says, from now on, and keeps it.
    fn set_axis_inverted(&self, inverted: AxisInverted) -> std::result::Result<(), PropertyError> {
        let value: Value = json!(inverted);
        let kept = self
            .settings
            .set(&*self.store, &self.owner, "axis_inverted", value.clone());
        kept.map_err(|e| error::property(e, Some(&value)))?;
        locked(&self.frame).inverted = inverted;
        self.refresh();
        Ok(())
    }

    /// Stops following the stage, and waits for the follower to end.
    async fn end(&self) {
        let following = locked(&self.follower).take();
        if let Some((stop, thread)) = following {
            stop.cancel();
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }
}

/// Follows the stage for `thing` until `stop`: what `events` tells, as it is told, and, while
/// the stage moves, its position, read each [`POLL`] that it tells nothing.
fn follow(thing: &Weak<StageThing>, events: &Receiver<StageEvent>, stop: &Cancel) {
    while !stop.is_cancelled() {
        let Some(moving) = thing.upgrade().map(|t| t.moving.get()) else {
            return;
        };
        let told = events.recv_timeout(if moving { POLL } else { LOOK });
        let Some(thing) = thing.upgrade() else {
            return;
        };
        match told {
            Ok(event) => thing.told(event),
            Err(RecvTimeoutError::Timeout) if moving => thing.refresh(),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl FromConfig for StageThing {
    type Config = Claimed<Self>;

    fn from_config(config: Claimed<Self>) -> Self {
        config.thing()
    }
}

impl Extended for StageThing {
    fn read_extra(&self, source: Source, name: &str) -> std::result::Result<Value, PropertyError> {
        extra::provider(self.provider.as_ref(), source, name)?.read(name)
    }

    fn write_extra(
        &self,
        source: Source,
        name: &str,
        value: Value,
    ) -> std::result::Result<(), PropertyError> {
        extra::provider(self.provider.as_ref(), source, name)?.write(name, value)
    }
}

impl Thing for StageThing {
    fn definition() -> ThingDefinition<Self> {
        let position = DataProperty::new(|t: &StageThing| &t.position)
            .read_only()
            .unit(units::UM)
            .doc(
                "Where the stage is.\n\nIn µm, from the origin `set_zero_position` set, along \
                 each axis the other way from the stage where `axis_inverted` says so; read \
                 every 20 ms while it moves.",
            );
        let moving = DataProperty::new(|t: &StageThing| &t.moving)
            .read_only()
            .doc("Whether the stage moves.\n\nMoving, jogging or homing.");
        let state = DataProperty::new(|t: &StageThing| &t.state)
            .read_only()
            .doc(
                "What the stage is doing.\n\nIdle, moving, jogging, homing, or in alarm, \
                 which only homing leaves: after a homing halted, or a limit, and while the \
                 stage is gone, as it is once it is back.",
            );
        let axis_names = device::read_only(|t: &StageThing| {
            (t.caps.axes.iter())
                .map(|a| a.axis.name().to_owned())
                .collect::<Vec<String>>()
        })
        .doc("The stage's axes.\n\nIn order: `x`, `y` and `z`, those it has.");
        let um_per_step = device::read_only(|t: &StageThing| {
            let step = t.step();
            AxisScale {
                x: step,
                y: step,
                z: step,
            }
        })
        .unit(units::UM)
        .doc(
            "How far a step moves each axis.\n\nIn µm: the stage's resolution, its coarsest \
             axis's step, along every axis.",
        );
        let backlash_steps = FunctionalProperty::<StageThing, AxisSteps>::blocking_getter(|t| {
            Ok(t.steps(t.stage.backlash()))
        })
        .blocking_setter(|t, steps| t.set_backlash_steps(steps))
        .doc(
            "The stage's backlash compensation.\n\nIn steps along each axis, in the stage's \
             own frame: each axis reaches its targets moving the way its sign says, going \
             this far past them first when it must; 0 for none. Set here, it is kept, and \
             put back on the stage when the server starts.",
        );
        let axis_inverted = FunctionalProperty::<StageThing, AxisInverted>::blocking_getter(|t| {
            Ok(t.frame().inverted)
        })
        .blocking_setter(|t, inverted| t.set_axis_inverted(inverted))
        .doc(
            "Whether each axis counts the other way from the stage's own.\n\nKept, and used \
             for every position and move here; the stage's own frame is unchanged.",
        );
        let capabilities = device::read_only(|t: &StageThing| t.caps.clone()).doc(
            "What the stage can do.\n\nIts model, each axis's travel, fastest speed and \
             acceleration, its resolution, and where homing takes it, in its own frame, in \
             µm.",
        );
        let settings_ui = device::settings_ui(|t: &StageThing| &t.affordances, |t| t.panel());
        let move_relative =
            Action::new(|t: Arc<StageThing>, ctx, by: MoveRelative| t.move_relative(ctx, by)).doc(
                "Moves the stage by `x`, `y` and `z`.\n\nIn µm, an axis not given staying where it \
             is. It takes the instrument lock, and ends where the stage stopped, once it is \
             still; cancelled, it halts the stage.",
            );
        let move_absolute =
            Action::new(|t: Arc<StageThing>, ctx, to: MoveAbsolute| t.move_absolute(ctx, to)).doc(
                "Moves the stage to `x`, `y` and `z`.\n\nIn µm, an axis not given staying where it \
             is. It takes the instrument lock, and ends where the stage stopped, once it is \
             still; cancelled, it halts the stage.",
            );
        let move_to_origin =
            Action::new(|t: Arc<StageThing>, ctx, _: NoInput| t.move_to_origin(ctx)).doc(
                "Moves the stage to its origin.\n\nThe point `set_zero_position` set, or the \
             stage's own origin. It takes the instrument lock, and ends where the stage \
             stopped.",
            );
        let set_zero_position =
            Action::new(|t: Arc<StageThing>, ctx, _: NoInput| t.set_zero_position(ctx)).doc(
                "Makes where the stage is the origin, without moving it.\n\nFor the positions \
             here until the server stops. It takes the instrument lock.",
            );
        let jog = Action::new(|t: Arc<StageThing>, ctx, jog: Jog| t.jog(ctx, jog))
            .global_lock(false)
            .doc(
                "Starts moving the stage by `x`, `y` and `z`, and returns at once.\n\nIn µm, \
                 kept within the travel; with `stop`, halts it instead. It takes no lock, and \
                 the latest jog wins: a motion under way is halted first, whoever started \
                 it, except a homing, which isn't. It gives where the stage is as it \
                 starts.",
            );
        let halt = Action::new(|t: Arc<StageThing>, ctx, _: NoInput| t.halt(ctx))
            .global_lock(false)
            .doc(
                "Stops the stage where it is.\n\nWhatever it is doing, and whoever started it: \
                 it takes no lock. It ends once the stage is still, where it stopped. A homing \
                 halted leaves the stage in alarm until it is homed again.",
            );
        let home = Action::new(|t: Arc<StageThing>, ctx, _: NoInput| t.home(ctx)).doc(
            "Homes the stage.\n\nThe one way out of alarm. It takes the instrument lock, and \
             ends where the stage stopped; a stage that doesn't home refuses.",
        );
        let arrived = EventSpec::new(|t: &StageThing| &t.arrived).doc(
            "The stage has come to rest.\n\nWhere it is, as `position` gives it, after each \
             move, jog or homing, whether it reached its target or was stopped.",
        );
        let definition = ThingDefinition::new("Stage")
            .description(
                "The stage, whatever stage fills the role: its position, its moves and jogs, \
                 and its backlash compensation.",
            )
            .property("position", position)
            .property("moving", moving)
            .property("state", state)
            .property("axis_names", axis_names)
            .property("um_per_step", um_per_step)
            .property("backlash_steps", backlash_steps)
            .property("axis_inverted", axis_inverted)
            .property("capabilities", capabilities)
            .property(names::SETTINGS_UI, settings_ui)
            .action("move_relative", move_relative)
            .action("move_absolute", move_absolute)
            .action("move_to_origin", move_to_origin)
            .action("set_zero_position", set_zero_position)
            .action("jog", jog)
            .action("halt", halt)
            .action("home", home)
            .event("arrived", arrived);
        extra::extended(definition)
    }

    fn start(self: Arc<Self>, ctx: ThingCtx) -> impl Future<Output = anyhow::Result<()>> + Send {
        let server = ctx.server().clone();
        async move {
            tokio::task::spawn_blocking(move || self.begin(&server)).await?;
            Ok(())
        }
    }

    async fn stop(self: Arc<Self>, _ctx: ThingCtx) {
        self.end().await;
    }
}

impl Drop for StageThing {
    fn drop(&mut self) {
        // Told to stop, the follower ends by itself; it isn't waited for here.
        let following = self
            .follower
            .get_mut()
            .map_or_else(|e| e.into_inner().take(), Option::take);
        if let Some((stop, _)) = following {
            stop.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_counts_from_its_origin_each_axis_the_way_it_is_told() {
        let frame = Frame {
            origin: StagePos::new(Um(100.0), Um(200.0), Um(10.0)),
            inverted: AxisInverted {
                x: false,
                y: true,
                z: false,
            },
        };
        let at = StagePos::new(Um(150.0), Um(150.0), Um(10.0));
        let shown = frame.shown(at);
        assert_eq!(shown, StagePos::new(Um(50.0), Um(50.0), Um(0.0)));
        assert_eq!(frame.stage(shown), at);
        let by = StagePos::new(Um(1.0), Um(1.0), Um(-1.0));
        assert_eq!(
            frame.displacement(by),
            StagePos::new(Um(1.0), Um(-1.0), Um(-1.0))
        );
        // With no origin set and nothing inverted, it is the stage's own.
        assert_eq!(Frame::default().shown(at), at);
    }
}
