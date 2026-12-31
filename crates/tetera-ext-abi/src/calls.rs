//! What crosses ABI 1 in a workflow's run, as JSON (ADR-0029, P2.12): the [`Start`] that
//! `work` is given, each [`Request`] the run makes through the host's `call`, and the
//! [`Reply`] to it. Both sides build them from these types, so that they can't drift apart.
//!
//! - **A request** names its call, `"call": "stage.move_to"`, and gives its arguments by name.
//!   A field the host doesn't know refuses it.
//! - **What the host sends,** a run's start, a reply and its answers, a library reads letting
//!   through a field it doesn't know: one a later 1.x adds, which a library built for 1.0
//!   needn't know (ADR-0035). A call or a role it doesn't know is refused all the same.
//! - **A reply** gives the call's answer, or why it failed, an error's kind and words as a
//!   [`Failure`] keeps them; and whether the run's job is cancelled, as the host found it
//!   once it had answered, so that the run is told of its cancel with the answer whose wait
//!   the cancel ended.
//! - **A frame** crosses as its layout and metadata, in the request or the reply, and its
//!   samples as bytes, lent for the call: the host's, lent with a reply until the library's
//!   next call; or the library's, given with a request for the call alone. Each side copies
//!   them into a frame of its own ([`frame`]).
//! - **An artifact in parts** (ADR-0047) is written by the calls that the extension API's
//!   1.1 added, `writer.attach_parts` and `parts.*`, and read by `reader.parts`,
//!   `reader.artifact_parts` and `reader.artifact_part`. Only a library built against 1.1's
//!   glue makes them, and it asks for `^1.1`; one built against 1.0 never does, and the
//!   host answers its calls as it did. A part's bytes cross as an artifact's do.

use crate::json::Failure;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tetera_ext_api::core::{
    Error, Frame, FrameLayout, FrameMeta, FramePool, Id, MonoTime, Result, StagePos,
    frame::HostAllocator,
};
use tetera_ext_api::data::{
    Artifact, Dataset, DatasetSpec, FrameRecord, NewArtifact, Project, Query,
};
use tetera_ext_api::hal::{
    Backlash, CameraCapabilities, CameraConfig, IlluminationCapabilities, LightState,
    StageCapabilities, TurretCapabilities, Velocity,
};
use tetera_ext_api::job::{Claim, JobId, Progress};
use tetera_ext_api::ui::{Stored, Values};
use tetera_ext_api::workflow::Level;

/// What a run is given as `work` begins it: its workflow, its settings, its job, and the
/// devices the host has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Start {
    /// The workflow, by ID.
    pub workflow: String,
    /// Its settings, checked.
    pub settings: Values,
    /// The job it runs as.
    pub job: JobId,
    /// How the job claims the lock.
    pub claim: Claim,
    /// The project its datasets are written into.
    pub project: Id<Project>,
    /// The devices the host has, each by its role, with what it can do.
    pub devices: Vec<Lent>,
    /// Whether the job is cancelled already.
    pub cancelled: bool,
}

/// A device the host has, by its role, and what it can do: lent as a proxy whose calls go
/// to the host.
// Each is read once, as a run starts, and kept as its proxy: never many at a time.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub(crate) enum Lent {
    /// The stage.
    Stage {
        /// What it can do.
        capabilities: StageCapabilities,
    },
    /// The objective turret.
    Objective {
        /// What it can do.
        capabilities: TurretCapabilities,
    },
    /// The illumination.
    Illumination {
        /// What it can do.
        capabilities: IlluminationCapabilities,
    },
    /// The camera.
    Camera {
        /// What it can do.
        capabilities: CameraCapabilities,
    },
}

/// One call a run makes of the host, as the workflow API's call would be made in the
/// server. Those of a device, and of the preview's frames, need the `instrument` permission.
// Each is made, and read, once: never kept, nor many at a time.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "call", deny_unknown_fields)]
pub(crate) enum Request {
    /// Says how far the run has got, as the job's progress.
    #[serde(rename = "progress")]
    Progress {
        /// How far.
        progress: Progress,
    },
    /// Writes into the run's log.
    #[serde(rename = "log")]
    Log {
        /// How much it matters.
        level: Level,
        /// What it says.
        message: String,
    },
    /// Now, on the job's clock: a [`MonoTime`].
    #[serde(rename = "clock.now")]
    Now,
    /// Now, in UTC.
    #[serde(rename = "clock.utc")]
    Utc,
    /// Waits on the job's clock until `deadline`, unless the job is cancelled: the time it
    /// woke at.
    #[serde(rename = "clock.wait_until")]
    WaitUntil {
        /// When to wake.
        deadline: MonoTime,
    },
    /// Takes the instrument lock as the job, waiting up to `timeout`: a [`Holding`].
    #[serde(rename = "lock.hold")]
    Hold {
        /// How long to wait for it.
        timeout: Duration,
    },
    /// Lets go of a hold on the lock that [`Request::Hold`] took.
    #[serde(rename = "lock.let_go")]
    LetGo {
        /// Which.
        hold: u64,
    },
    /// The stage's reading.
    #[serde(rename = "stage.reading")]
    StageReading,
    /// Moves the stage to `target`.
    #[serde(rename = "stage.move_to")]
    StageMoveTo {
        /// Where to.
        target: StagePos,
        /// How fast, if not as fast as it goes.
        speed: Option<f64>,
    },
    /// Moves the stage by `delta`.
    #[serde(rename = "stage.move_by")]
    StageMoveBy {
        /// How far.
        delta: StagePos,
        /// How fast, if not as fast as it goes.
        speed: Option<f64>,
    },
    /// Jogs the stage.
    #[serde(rename = "stage.jog")]
    StageJog {
        /// How fast, along each axis.
        velocity: Velocity,
    },
    /// Stops the stage's jog.
    #[serde(rename = "stage.stop_jog")]
    StageStopJog,
    /// Halts the stage.
    #[serde(rename = "stage.halt")]
    StageHalt,
    /// Homes the stage.
    #[serde(rename = "stage.home")]
    StageHome,
    /// Waits until the stage is still, or `timeout`.
    #[serde(rename = "stage.wait")]
    StageWait {
        /// How long.
        timeout: Duration,
    },
    /// The stage's backlash compensation.
    #[serde(rename = "stage.backlash")]
    StageBacklash,
    /// Sets the stage's backlash compensation.
    #[serde(rename = "stage.set_backlash")]
    StageSetBacklash {
        /// To what.
        backlash: Backlash,
    },
    /// What the camera can do now, which setting a vendor feature can change (ADR-0038). It
    /// needs no permission, as what each device can do is lent at the run's start without one.
    #[serde(rename = "camera.capabilities")]
    CameraCapabilities,
    /// How the camera is configured.
    #[serde(rename = "camera.config")]
    CameraConfig,
    /// Configures the camera.
    #[serde(rename = "camera.configure")]
    CameraConfigure {
        /// As what.
        config: CameraConfig,
    },
    /// Stops the camera's stream.
    #[serde(rename = "camera.stop")]
    CameraStop,
    /// Whether the camera streams.
    #[serde(rename = "camera.is_streaming")]
    CameraIsStreaming,
    /// Takes one frame from the camera: an [`About`], its samples lent.
    #[serde(rename = "camera.snap")]
    CameraSnap {
        /// How long to wait for it.
        timeout: Duration,
    },
    /// Triggers the camera.
    #[serde(rename = "camera.trigger")]
    CameraTrigger,
    /// Waits until the camera has taken its configuration, or `timeout`.
    #[serde(rename = "camera.wait")]
    CameraWait {
        /// How long.
        timeout: Duration,
    },
    /// The camera's features.
    #[serde(rename = "camera.features")]
    CameraFeatures,
    /// One of the camera's features' values.
    #[serde(rename = "camera.feature")]
    CameraFeature {
        /// Which.
        name: String,
    },
    /// Sets one of the camera's features.
    #[serde(rename = "camera.set_feature")]
    CameraSetFeature {
        /// Which.
        name: String,
        /// To what.
        value: serde_json::Value,
    },
    /// A light channel's state.
    #[serde(rename = "light.state")]
    LightState {
        /// Which channel.
        channel: String,
    },
    /// Sets a light channel's state.
    #[serde(rename = "light.set")]
    LightSet {
        /// Which channel.
        channel: String,
        /// To what.
        state: LightState,
    },
    /// Turns a light channel on.
    #[serde(rename = "light.on")]
    LightOn {
        /// Which channel.
        channel: String,
    },
    /// Turns a light channel off.
    #[serde(rename = "light.off")]
    LightOff {
        /// Which channel.
        channel: String,
    },
    /// Sets a light channel's level.
    #[serde(rename = "light.set_level")]
    LightSetLevel {
        /// Which channel.
        channel: String,
        /// To what.
        level: f64,
    },
    /// Flashes a light channel.
    #[serde(rename = "light.flash")]
    LightFlash {
        /// Which channel.
        channel: String,
        /// How bright.
        level: f64,
        /// How long.
        duration: Duration,
    },
    /// Waits until the light has taken its states, or `timeout`.
    #[serde(rename = "light.wait")]
    LightWait {
        /// How long.
        timeout: Duration,
    },
    /// The objective turret's reading.
    #[serde(rename = "objective.reading")]
    ObjectiveReading,
    /// Selects an objective.
    #[serde(rename = "objective.select")]
    ObjectiveSelect {
        /// Which.
        name: String,
    },
    /// Waits until the turret is still, or `timeout`.
    #[serde(rename = "objective.wait")]
    ObjectiveWait {
        /// How long.
        timeout: Duration,
    },
    /// The newest frame of the preview exposed at or after `since`: an [`About`], its
    /// samples lent.
    #[serde(rename = "preview.latest")]
    Latest {
        /// From when.
        since: MonoTime,
        /// How long to wait for one.
        timeout: Duration,
    },
    /// Makes a project.
    #[serde(rename = "store.create_project")]
    CreateProject {
        /// Its name.
        name: String,
    },
    /// The project named `name`, made if there is none.
    #[serde(rename = "store.ensure_project")]
    EnsureProject {
        /// Its name.
        name: String,
    },
    /// Every project.
    #[serde(rename = "store.projects")]
    Projects,
    /// Begins a dataset in `project`: a [`Begun`]. In the run's project, it is the job's.
    #[serde(rename = "store.begin")]
    Begin {
        /// Where.
        project: Id<Project>,
        /// As what.
        spec: DatasetSpec,
    },
    /// A page of datasets.
    #[serde(rename = "store.list")]
    List {
        /// Which.
        query: Query,
    },
    /// A dataset.
    #[serde(rename = "store.get")]
    Get {
        /// Which.
        id: Id<Dataset>,
    },
    /// Opens a dataset to read: an [`Opened`].
    #[serde(rename = "store.read")]
    Read {
        /// Which.
        id: Id<Dataset>,
    },
    /// Deletes a dataset.
    #[serde(rename = "store.delete")]
    Delete {
        /// Which.
        id: Id<Dataset>,
    },
    /// Writes a frame into a dataset begun, its samples given: a [`Wrote`].
    #[serde(rename = "writer.write")]
    Write {
        /// Which dataset begun.
        writer: u64,
        /// The frame's layout.
        layout: FrameLayout,
        /// The frame's metadata.
        meta: FrameMeta,
        /// What is recorded of it.
        record: FrameRecord,
    },
    /// Attaches an artifact to a dataset begun, its bytes given.
    #[serde(rename = "writer.attach")]
    Attach {
        /// Which dataset begun.
        writer: u64,
        /// What the artifact is.
        artifact: NewArtifact,
    },
    /// Finishes a dataset begun.
    #[serde(rename = "writer.finish")]
    Finish {
        /// Which.
        writer: u64,
    },
    /// Abandons a dataset begun.
    #[serde(rename = "writer.abandon")]
    Abandon {
        /// Which.
        writer: u64,
        /// Why.
        reason: String,
    },
    /// Drops a dataset begun, as its writer drops.
    #[serde(rename = "writer.drop")]
    DropWriter {
        /// Which.
        writer: u64,
    },
    /// Begins an artifact in parts of a dataset begun: a [`Parting`] (since 1.1).
    #[serde(rename = "writer.attach_parts")]
    AttachParts {
        /// Which dataset begun.
        writer: u64,
        /// What the artifact is.
        artifact: NewArtifact,
    },
    /// Writes a part of an artifact in parts, its bytes given.
    #[serde(rename = "parts.part")]
    WritePart {
        /// Which artifact in parts.
        parts: u64,
        /// The part's name, as `mosaic_files/12/3_4.jpeg`.
        name: String,
    },
    /// Finishes an artifact in parts, its own bytes given: its
    /// [`Parts`](tetera_ext_api::data::Parts).
    #[serde(rename = "parts.finish")]
    FinishParts {
        /// Which.
        parts: u64,
    },
    /// Abandons an artifact in parts.
    #[serde(rename = "parts.abandon")]
    AbandonParts {
        /// Which.
        parts: u64,
    },
    /// Drops an artifact in parts, as its writer drops: abandoned, unless it finished.
    #[serde(rename = "parts.drop")]
    DropParts {
        /// Which.
        parts: u64,
    },
    /// Frames of a dataset opened.
    #[serde(rename = "reader.frames")]
    Frames {
        /// Which dataset opened.
        reader: u64,
        /// From which frame.
        from: u64,
        /// At most how many.
        count: usize,
    },
    /// A frame's pixels, of a dataset opened: lent.
    #[serde(rename = "reader.pixels")]
    Pixels {
        /// Which dataset opened.
        reader: u64,
        /// Which frame.
        index: u64,
    },
    /// The artifacts of a dataset opened.
    #[serde(rename = "reader.artifacts")]
    Artifacts {
        /// Which dataset opened.
        reader: u64,
    },
    /// An artifact's bytes, of a dataset opened: lent.
    #[serde(rename = "reader.artifact_bytes")]
    ArtifactBytes {
        /// Which dataset opened.
        reader: u64,
        /// Which artifact.
        id: Id<Artifact>,
    },
    /// The artifacts in parts of a dataset opened, each with its parts' folder, count and
    /// bytes (since 1.1).
    #[serde(rename = "reader.parts")]
    PartsOf {
        /// Which dataset opened.
        reader: u64,
    },
    /// A page of an artifact's parts, of a dataset opened, in the order they were written.
    #[serde(rename = "reader.artifact_parts")]
    ArtifactParts {
        /// Which dataset opened.
        reader: u64,
        /// Which artifact.
        id: Id<Artifact>,
        /// From which part.
        from: u64,
        /// At most how many.
        count: usize,
    },
    /// A part's bytes, of an artifact of a dataset opened: lent.
    #[serde(rename = "reader.artifact_part")]
    ArtifactPart {
        /// Which dataset opened.
        reader: u64,
        /// Which artifact.
        id: Id<Artifact>,
        /// Which part, by its name.
        name: String,
    },
    /// Drops a dataset opened, as its reader drops.
    #[serde(rename = "reader.drop")]
    DropReader {
        /// Which.
        reader: u64,
    },
    /// The settings kept for `owner`.
    #[serde(rename = "settings.load")]
    LoadSettings {
        /// Whose.
        owner: String,
    },
    /// Keeps `now` for `owner` in place of `was`, if `was` is what is kept: a [`Swapped`].
    #[serde(rename = "settings.swap")]
    SwapSettings {
        /// Whose.
        owner: String,
        /// What the run found kept.
        was: Option<Stored>,
        /// What to keep: nothing, if none.
        now: Option<Stored>,
    },
    /// Every owner with settings kept.
    #[serde(rename = "settings.owners")]
    SettingsOwners,
}

impl Request {
    /// Whether it is a call of a device's, or of the preview's: one the `instrument`
    /// permission lends.
    pub fn uses_instrument(&self) -> bool {
        use Request::*;
        matches!(
            self,
            StageReading
                | StageMoveTo { .. }
                | StageMoveBy { .. }
                | StageJog { .. }
                | StageStopJog
                | StageHalt
                | StageHome
                | StageWait { .. }
                | StageBacklash
                | StageSetBacklash { .. }
                | CameraConfig
                | CameraConfigure { .. }
                | CameraStop
                | CameraIsStreaming
                | CameraSnap { .. }
                | CameraTrigger
                | CameraWait { .. }
                | CameraFeatures
                | CameraFeature { .. }
                | CameraSetFeature { .. }
                | LightState { .. }
                | LightSet { .. }
                | LightOn { .. }
                | LightOff { .. }
                | LightSetLevel { .. }
                | LightFlash { .. }
                | LightWait { .. }
                | ObjectiveReading
                | ObjectiveSelect { .. }
                | ObjectiveWait { .. }
                | Latest { .. }
        )
    }
}

/// The host's reply to a call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Reply {
    /// The answer, if the call did what it was asked: none for a call that answers nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<serde_json::Value>,
    /// Why it failed, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// Whether the run's job is cancelled, as the host found it once it had answered.
    #[serde(default)]
    pub cancelled: bool,
}

impl Reply {
    /// A reply that fails, for `failure`.
    pub fn failed(failure: Failure, cancelled: bool) -> Self {
        Self {
            answer: None,
            failure: Some(failure),
            cancelled,
        }
    }

    /// As JSON: it always serialises, as its parts do.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|e| {
            let failure = Failure::internal(format!("the host's reply won't serialise: {e}"));
            format!("{{\"failure\":{}}}", failure.to_json())
        })
    }
}

/// A frame, as it crosses: its layout and metadata, its samples lent beside.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct About {
    /// Its layout.
    pub layout: FrameLayout,
    /// Its metadata.
    pub meta: FrameMeta,
}

impl About {
    /// What crosses of `frame`, beside its samples.
    pub fn of(frame: &Frame) -> Self {
        Self {
            layout: *frame.layout(),
            meta: frame.meta().clone(),
        }
    }
}

/// A hold on the lock, by its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Holding {
    /// Its number, to let go of it by.
    pub hold: u64,
}

/// A dataset begun.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Begun {
    /// Its number, to write into it by.
    pub writer: u64,
    /// Its ID.
    pub id: Id<Dataset>,
    /// The frames written into it so far.
    pub written: u64,
}

/// An artifact in parts begun.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Parting {
    /// Its number, to write its parts by.
    pub parts: u64,
}

/// A frame written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Wrote {
    /// Its number in the dataset.
    pub index: u64,
    /// The frames written into it so far.
    pub written: u64,
}

/// A dataset opened, to read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Opened {
    /// Its number, to read it by.
    pub reader: u64,
    /// The dataset.
    pub dataset: Dataset,
    /// What it was begun with.
    pub spec: DatasetSpec,
}

/// What came of a swap of settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Swapped {
    /// Whether they were kept: not, if what is kept was no longer what the run found.
    pub swapped: bool,
    /// What is kept after.
    pub kept: Option<Stored>,
}

/// A frame of its own, laid out as `about` says, with a copy of `samples`, which must be as
/// many bytes as it holds.
pub(crate) fn frame(about: About, samples: &[u8]) -> Result<Frame> {
    let pool = FramePool::new(about.layout, 1, &HostAllocator)?;
    let mut frame =
        (pool.take()).map_err(|e| Error::internal(format!("no frame to copy into: {e}")))?;
    let data = frame.data_mut();
    if data.len() != samples.len() {
        return Err(Error::invalid_argument(format!(
            "a frame of {} bytes, given {} bytes of samples",
            data.len(),
            samples.len()
        )));
    }
    data.copy_from_slice(samples);
    *frame.meta_mut() = about.meta;
    Ok(frame.freeze())
}
