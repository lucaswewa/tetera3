//! What a workflow runs on, as its host gives it: the [`Instrument`]'s devices by role, the
//! preview's frames, the store, the settings, the log, and the other workflows.

use crate::workflow::Workflows;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, Error, Frame, MonoTime, Result, Timestamp};
use tetera_data_api::Store;
use tetera_hal::camera::Camera;
use tetera_hal::illumination::Illumination;
use tetera_hal::objective::ObjectiveTurret;
use tetera_hal::stage::Stage;
use tetera_job_api::JobId;
use tetera_ui_api::SettingsStore;

/// A part of the instrument a device fills, by the HAL trait it implements.
///
/// A 1.x may add a role, for a new kind of device, with its [`Device`] (ADR-0035). So a
/// match outside this crate has an arm for one it doesn't know:
///
/// ```
/// use tetera_workflow_api::Role;
///
/// fn said(role: Role) -> &'static str {
///     match role {
///         Role::Stage => "the stage",
///         Role::Objective => "the objective turret",
///         Role::Illumination => "the illumination",
///         Role::Camera => "the camera",
///         _ => "another part",
///     }
/// }
/// assert_eq!(said(Role::Camera), "the camera");
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_workflow_api::Role;
/// # fn said(role: Role) -> &'static str {
/// match role {
///     Role::Stage => "the stage",
///     Role::Objective => "the objective turret",
///     Role::Illumination => "the illumination",
///     Role::Camera => "the camera",
/// }
/// # }
/// ```
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Role {
    /// The stage, a [`Stage`].
    Stage,
    /// The objective turret, an [`ObjectiveTurret`].
    Objective,
    /// The illumination, an [`Illumination`].
    Illumination,
    /// The camera, a [`Camera`].
    Camera,
}

impl Role {
    /// Every role, in the order a host makes their devices: the camera last, so that a
    /// simulated camera can read the stage, the objective and the light it images through.
    /// A slice, so that a 1.x can add a role to it (ADR-0035).
    pub const ORDER: &'static [Role] = &[
        Role::Stage,
        Role::Objective,
        Role::Illumination,
        Role::Camera,
    ];

    /// Its name, as it serialises, and as a frame's record names its device.
    pub fn name(self) -> &'static str {
        match self {
            Role::Stage => "stage",
            Role::Objective => "objective",
            Role::Illumination => "illumination",
            Role::Camera => "camera",
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A device of one role, as its provider made it.
///
/// A 1.x may add a kind, with its [`Role`] (ADR-0035). So a match outside this crate has an
/// arm for one it doesn't know:
///
/// ```
/// use tetera_workflow_api::Device;
///
/// fn said(device: &Device) -> &'static str {
///     match device {
///         Device::Stage(_) => "a stage",
///         Device::Objective(_) => "an objective turret",
///         Device::Illumination(_) => "an illumination",
///         Device::Camera(_) => "a camera",
///         _ => "another device",
///     }
/// }
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_workflow_api::Device;
/// # fn said(device: &Device) -> &'static str {
/// match device {
///     Device::Stage(_) => "a stage",
///     Device::Objective(_) => "an objective turret",
///     Device::Illumination(_) => "an illumination",
///     Device::Camera(_) => "a camera",
/// }
/// # }
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub enum Device {
    /// A stage.
    Stage(Arc<dyn Stage>),
    /// An objective turret.
    Objective(Arc<dyn ObjectiveTurret>),
    /// An illumination.
    Illumination(Arc<dyn Illumination>),
    /// A camera.
    Camera(Arc<dyn Camera>),
}

impl Device {
    /// The role it fills.
    pub fn role(&self) -> Role {
        match self {
            Device::Stage(_) => Role::Stage,
            Device::Objective(_) => Role::Objective,
            Device::Illumination(_) => Role::Illumination,
            Device::Camera(_) => Role::Camera,
        }
    }
}

impl fmt::Debug for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Device::{:?}", self.role())
    }
}

/// The instrument's devices, one for each role it has, as HAL traits.
#[derive(Clone, Default)]
pub struct Devices {
    stage: Option<Arc<dyn Stage>>,
    objective: Option<Arc<dyn ObjectiveTurret>>,
    illumination: Option<Arc<dyn Illumination>>,
    camera: Option<Arc<dyn Camera>>,
}

impl Devices {
    /// No devices.
    pub fn new() -> Self {
        Self::default()
    }

    /// The same, with `device` in its role, in place of any there.
    pub fn with(mut self, device: Device) -> Self {
        self.fit(device);
        self
    }

    /// Puts `device` in its role, in place of any there.
    pub fn fit(&mut self, device: Device) {
        match device {
            Device::Stage(d) => self.stage = Some(d),
            Device::Objective(d) => self.objective = Some(d),
            Device::Illumination(d) => self.illumination = Some(d),
            Device::Camera(d) => self.camera = Some(d),
        }
    }

    /// The roles it has a device for, in [`Role::ORDER`].
    pub fn roles(&self) -> Vec<Role> {
        let has = [
            self.stage.is_some(),
            self.objective.is_some(),
            self.illumination.is_some(),
            self.camera.is_some(),
        ];
        (Role::ORDER.iter().copied().zip(has))
            .filter_map(|(role, has)| has.then_some(role))
            .collect()
    }

    /// The device in `role`, if there is one.
    pub fn get(&self, role: Role) -> Option<Device> {
        match role {
            Role::Stage => self.stage.clone().map(Device::Stage),
            Role::Objective => self.objective.clone().map(Device::Objective),
            Role::Illumination => self.illumination.clone().map(Device::Illumination),
            Role::Camera => self.camera.clone().map(Device::Camera),
        }
    }

    /// The camera: [`ErrorKind::NotFound`](tetera_core::ErrorKind) if there is none.
    pub fn camera(&self) -> Result<&Arc<dyn Camera>> {
        self.camera.as_ref().ok_or_else(|| missing(Role::Camera))
    }

    /// The stage: [`ErrorKind::NotFound`](tetera_core::ErrorKind) if there is none.
    pub fn stage(&self) -> Result<&Arc<dyn Stage>> {
        self.stage.as_ref().ok_or_else(|| missing(Role::Stage))
    }

    /// The illumination: [`ErrorKind::NotFound`](tetera_core::ErrorKind) if there is none.
    pub fn illumination(&self) -> Result<&Arc<dyn Illumination>> {
        (self.illumination.as_ref()).ok_or_else(|| missing(Role::Illumination))
    }

    /// The objective turret: [`ErrorKind::NotFound`](tetera_core::ErrorKind) if there is
    /// none.
    pub fn objective(&self) -> Result<&Arc<dyn ObjectiveTurret>> {
        self.objective
            .as_ref()
            .ok_or_else(|| missing(Role::Objective))
    }
}

impl fmt::Debug for Devices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Devices")
            .field("roles", &self.roles())
            .finish()
    }
}

fn missing(role: Role) -> Error {
    Error::not_found(format!("this instrument has no {role}"))
}

/// The frames of the preview, as the camera streams them: what a workflow takes when a
/// frame of the stream will do, which is quicker than a snap. P1.15's acquisition gives
/// them; [`FakeFrames`](crate::fake::FakeFrames) is a fake.
///
/// Its wait keeps ADR-0008's rules, and [`contract::all`](crate::contract::all) checks
/// them.
pub trait FrameSource: Send + Sync {
    /// The newest frame whose exposure began at or after `since`, on the source's clock,
    /// waiting for one if there is none yet: so a frame taken once the stage has stopped
    /// shows it stopped. Past `timeout`, measured on the clock,
    /// [`ErrorKind::Timeout`](tetera_core::ErrorKind), as while the preview is off;
    /// once `cancel` is cancelled, at once, [`ErrorKind::Cancelled`](tetera_core::ErrorKind).
    fn latest(&self, since: MonoTime, timeout: Duration, cancel: &Cancel) -> Result<Frame>;
}

/// How much a log entry matters.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Detail, for whoever is chasing a problem.
    Debug,
    /// What happened.
    Info,
    /// Something went wrong that the run worked around.
    Warn,
    /// Something went wrong that the run couldn't work around.
    Error,
}

/// What a run says to the log: when, how much it matters, which job and workflow said it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LogEntry {
    /// When it was said.
    pub at: Timestamp,
    /// How much it matters.
    pub level: Level,
    /// The job it was said in.
    pub job: JobId,
    /// The workflow that said it, by ID: the inner one, for a run within another.
    pub workflow: String,
    /// What it says.
    pub message: String,
}

/// Where runs' log entries go: the server's log, through `tracing`; a list, in tests.
pub trait Log: Send + Sync {
    /// Takes `entry`, without blocking for long.
    fn log(&self, entry: LogEntry);
}

/// What a workflow runs on, as its host gives it. Its clock, its cancel and its lock are
/// the job's, from the job's [`JobContext`](tetera_job_api::JobContext).
#[derive(Clone)]
pub struct Instrument {
    /// The devices, by role.
    pub devices: Devices,
    /// The preview's frames, if the instrument has a preview.
    pub frames: Option<Arc<dyn FrameSource>>,
    /// Where datasets are written.
    pub store: Arc<dyn Store>,
    /// Where settings are kept, a workflow's own among them.
    pub settings: Arc<dyn SettingsStore>,
    /// The workflows a run may run within it.
    pub workflows: Arc<dyn Workflows>,
    /// Where runs' log entries go.
    pub log: Arc<dyn Log>,
}

impl Instrument {
    /// An instrument with no devices and no preview yet.
    pub fn new(
        store: Arc<dyn Store>,
        settings: Arc<dyn SettingsStore>,
        workflows: Arc<dyn Workflows>,
        log: Arc<dyn Log>,
    ) -> Self {
        Self {
            devices: Devices::new(),
            frames: None,
            store,
            settings,
            workflows,
            log,
        }
    }

    /// The same, with `devices`.
    pub fn with_devices(mut self, devices: Devices) -> Self {
        self.devices = devices;
        self
    }

    /// The same, with the preview's `frames`.
    pub fn with_frames(mut self, frames: Arc<dyn FrameSource>) -> Self {
        self.frames = Some(frames);
        self
    }
}

impl fmt::Debug for Instrument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Instrument")
            .field("devices", &self.devices)
            .field("frames", &self.frames.is_some())
            .finish_non_exhaustive()
    }
}
