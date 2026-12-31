//! A workflow's run, in its library (ADR-0029, P2.12): what it runs on, each a proxy whose
//! calls go to the host through ABI 1's `call`, as the [`crate::calls`] they make.
//!
//! - **The run is the workflow API's own:** [`job`] makes its work, which runs as the job the
//!   host gives, on an [`Instrument`] of proxies. So its settings are read and checked, its
//!   outcome judged, and its datasets begun, as a run's are in the server.
//! - **The devices** the host has are lent, each by its role, as a proxy that knows what it
//!   can do; its every other call goes to the host, which refuses them all without the
//!   `instrument` permission. The camera asks the host again what it can do, at each call,
//!   as setting a vendor feature can change it (ADR-0038), which needs no permission. A
//!   device's events don't cross: a proxy has none.
//! - **An artifact in parts** is the host's, by its number, as a dataset begun is, and its
//!   proxy tells the host as it drops, which abandons it unless it finished (ADR-0047).
//! - **A wait** goes to the host, which ends it as the job is cancelled. A cancel given to
//!   it ends it at once if it is cancelled already, but isn't watched while it waits: the
//!   job's is.
//! - **The calls go one at a time,** from any of the run's threads, through one lend of the
//!   host, which ends before `work` returns: a proxy kept past its run is refused.
//! - **A call that can't fail as the API has it,** as a camera's configuration, panics if the
//!   host refuses it, saying why: the run then ends as one that panicked.

use crate::abi::{Kind, Status, Str, Value};
use crate::calls::{
    About, Begun, Holding, Lent, Opened, Parting, Reply, Request, Start, Swapped, Wrote, frame,
};
use crate::glue::{Current, Host, Lend};
use crate::json::Failure;
use serde::de::DeserializeOwned;
use std::fmt;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{
    Cancel, Cancelled, Clock, Error, ErrorKind, Frame, Id, MonoTime, Result, StagePos, UtcTime,
};
use tetera_ext_api::data::{
    Artifact, Change, Dataset, DatasetReader, DatasetSpec, DatasetWriter, FrameEntry, FrameRecord,
    NewArtifact, Page, Part, Parts, PartsWriter, Project, Query, Store,
};
use tetera_ext_api::hal::{
    Backlash, Camera, CameraCapabilities, CameraConfig, CameraEvent, Feature, FrameSink,
    Illumination, IlluminationCapabilities, IlluminationEvent, LightState, ObjectiveTurret, Stage,
    StageCapabilities, StageEvent, StageReading, TurretCapabilities, TurretEvent, TurretReading,
    Velocity,
};
use tetera_ext_api::job::{
    CancelToken, Claim, InstrumentLock, JobContext, LockEvent, LockGuard, LockStatus, Update,
};
use tetera_ext_api::ui::{OwnerId, SettingsStore, Stored};
use tetera_ext_api::workflow::{
    Device, Devices, FrameSource, Instrument, Log, LogEntry, Workflows, job,
};

/// How many times settings are changed again when they changed as they were changed.
const TRIES: usize = 16;

/// A run's way to the host: the lend of the host the call to `work` gives, and the run's
/// cancel, which the host's replies cancel as its job is.
pub(crate) struct Session {
    lend: Arc<Lend>,
    token: CancelToken,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("cancelled", &self.token.is_cancelled())
            .finish_non_exhaustive()
    }
}

impl Session {
    /// The answer to `request`.
    fn ask<T: DeserializeOwned>(&self, request: Request) -> Result<T> {
        Ok(self.asked(request, None)?.0)
    }

    /// The answer to `request`, giving `given`.
    fn ask_given<T: DeserializeOwned>(&self, request: Request, given: &[u8]) -> Result<T> {
        Ok(self.asked(request, Some(given))?.0)
    }

    /// The answer to `request`, and a copy of the bytes the host lends with it: none, if it
    /// lends none.
    fn ask_lent<T: DeserializeOwned>(&self, request: Request) -> Result<(T, Vec<u8>)> {
        let (answer, bytes) = self.asked(request, None)?;
        Ok((answer, bytes.unwrap_or_default()))
    }

    /// Makes `request`, whatever comes of it: for what answers nothing the run acts on, as
    /// its progress.
    fn tell(&self, request: Request) {
        let _ = self.ask::<serde_json::Value>(request);
    }

    /// The frame the host answers `request` with: its layout and metadata, and its samples,
    /// copied.
    fn frame(&self, request: Request) -> Result<Frame> {
        let (about, samples) = self.ask_lent::<About>(request)?;
        frame(about, &samples)
    }

    /// The answer to `request`, giving `given`, and the bytes lent with it: as the host
    /// replies, its cancel told to the run first.
    #[allow(unsafe_code)]
    fn asked<T: DeserializeOwned>(
        &self,
        request: Request,
        given: Option<&[u8]>,
    ) -> Result<(T, Option<Vec<u8>>)> {
        let json = serde_json::to_string(&request)
            .map_err(|e| Error::internal(format!("a call of the host won't serialise: {e}")))?;
        let given = given.map(|bytes| Value {
            kind: Kind::BYTES,
            data: bytes.as_ptr().cast_mut(),
            len: bytes.len(),
            ..Value::NONE
        });
        let answered = self.lend.with(|table, ctx| {
            let (mut reply, mut lent) = (Str::EMPTY, Value::NONE);
            let given = given.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
            // SAFETY: the host lends its table and context while the run lasts, and the lend
            // is held, so calls go one at a time; the request, what it gives and both places
            // outlive the call to `call`.
            let status =
                unsafe { (table.call)(ctx, Str::of(&json), given, &raw mut reply, &raw mut lent) };
            // SAFETY: the reply, and what is lent with it, stay the host's and unchanged until
            // its next call, which can't come while the lend is held.
            let (reply, bytes) = unsafe { (reply.as_str().map(str::to_owned), lent_bytes(&lent)) };
            (status, reply, bytes)
        });
        let Some((status, reply, bytes)) = answered else {
            return Err(Error::internal(
                "a call of the host after its run ended: a proxy kept past its run is refused",
            ));
        };
        let reply = reply.ok_or_else(|| Error::internal("the host's reply isn't UTF-8"))?;
        let reply: Reply = serde_json::from_str(&reply)
            .map_err(|e| Error::internal(format!("the host's reply isn't ABI 1's: {e}")))?;
        if reply.cancelled {
            // Before the answer is given, so that a wait the cancel ended finds the run told.
            self.token.as_cancel().cancel();
        }
        let bytes = bytes.map_err(Error::internal)?;
        match status {
            Status::OK => {
                let answer = reply.answer.unwrap_or(serde_json::Value::Null);
                let answer = serde_json::from_value(answer).map_err(|e| {
                    Error::internal(format!("the host's answer isn't ABI 1's: {e}"))
                })?;
                Ok((answer, bytes))
            }
            Status::FAILED => Err((reply.failure).map_or_else(
                || Error::internal("the host's call failed, and said nothing of why"),
                Failure::into_error,
            )),
            Status(other) => Err(Error::internal(format!(
                "the host answered a call with {other}, which ABI 1 has no status for"
            ))),
        }
    }
}

/// The bytes `lent`, copied: none if it is [`Value::NONE`].
///
/// # Safety
///
/// `lent` must be as the host's `call` set it: bytes of its own, unchanged while this reads
/// them, or nothing.
#[allow(unsafe_code)]
unsafe fn lent_bytes(lent: &Value) -> std::result::Result<Option<Vec<u8>>, String> {
    match lent.kind {
        Kind::NONE => Ok(None),
        Kind::BYTES if lent.len == 0 => Ok(Some(Vec::new())),
        Kind::BYTES if lent.data.is_null() => Err("the host lent bytes at no address".into()),
        // SAFETY: the host lends `len` bytes at `data`, unchanged until its next call.
        Kind::BYTES => Ok(Some(unsafe {
            std::slice::from_raw_parts(lent.data.cast_const(), lent.len).to_vec()
        })),
        Kind(other) => Err(format!(
            "the host lent a value of kind {other} with a reply, not bytes"
        )),
    }
}

/// Panics, saying `why`, for a call that can't fail as the API has it: the run then ends
/// as one that panicked, with these words.
fn refused<T>(why: Error) -> T {
    panic!("{why}")
}

/// Events that never come: a proxy's, as a device's events don't cross.
fn none<T>() -> Receiver<T> {
    std::sync::mpsc::channel().1
}

/// The error of a wait given a cancel already cancelled.
fn cancelled() -> Error {
    Error::cancelled("the wait was cancelled")
}

/// Runs the workflow `start` names, from `installed`, as the job it gives, through `host`,
/// with `token` as the job's cancel: its result, as JSON, or why not. The host's lend ends
/// before it returns.
pub(crate) fn work(
    installed: Option<&std::result::Result<Registrar, Failure>>,
    host: &Host<'_>,
    token: CancelToken,
    start: &str,
) -> std::result::Result<String, Failure> {
    let Some(Ok(registrar)) = installed else {
        return Err(Failure::internal(
            "`work` was called before the extension described itself",
        ));
    };
    let start: Start = serde_json::from_str(start)
        .map_err(|e| Failure::internal(format!("the run's start isn't ABI 1's: {e}")))?;
    let session = Arc::new(Session {
        lend: host.lend(),
        token: token.clone(),
    });
    // The lend ends as this drops, last, once every proxy has dropped.
    let _current = Current::of(session.lend.clone());
    if start.cancelled {
        token.as_cancel().cancel();
    }
    let Start {
        workflow,
        settings,
        job: id,
        claim,
        project,
        devices,
        cancelled: _,
    } = start;
    let instrument = instrument(&session, registrar, devices);
    let told = session.clone();
    let update = move |update: Update| {
        // What it makes is the host's job's already: it begins its datasets.
        if let Update::Progress(progress) = update {
            told.tell(Request::Progress { progress });
        }
    };
    let clock: Arc<dyn Clock> = Arc::new(RemoteClock(session.clone()));
    let lock: Arc<dyn InstrumentLock> = Arc::new(RemoteLock(session.clone()));
    let owner = claim.owner.clone();
    let job_ctx = JobContext::new(id, claim, token, clock, lock, Arc::new(update));
    let request =
        tetera_ext_api::workflow::Request::new(workflow, project, owner).with_settings(settings);
    let ran = job(&instrument, request).and_then(|(_, work)| work(&job_ctx));
    let result = ran.map_err(|e| Failure::of(&e))?;
    serde_json::to_string(&result)
        .map_err(|e| Failure::internal(format!("its result won't serialise: {e}")))
}

/// What a run runs on: the devices `lent`, the host's preview, store, settings and log, and
/// the workflows of `registrar`, each a proxy of `session`'s but the workflows.
fn instrument(session: &Arc<Session>, registrar: &Registrar, lent: Vec<Lent>) -> Instrument {
    let mut devices = Devices::new();
    for device in lent {
        let session = session.clone();
        devices = devices.with(match device {
            Lent::Stage { capabilities } => Device::Stage(Arc::new(RemoteStage {
                session,
                capabilities,
            })),
            Lent::Objective { capabilities } => Device::Objective(Arc::new(RemoteTurret {
                session,
                capabilities,
            })),
            Lent::Illumination { capabilities } => Device::Illumination(Arc::new(RemoteLight {
                session,
                capabilities,
            })),
            Lent::Camera { capabilities } => Device::Camera(Arc::new(RemoteCamera {
                session,
                capabilities: Mutex::new(capabilities),
            })),
        });
    }
    let workflows: Arc<dyn Workflows> = Arc::new(registrar.workflows().clone());
    Instrument::new(
        Arc::new(RemoteStore(session.clone())),
        Arc::new(RemoteSettings(session.clone())),
        workflows,
        Arc::new(RemoteLog(session.clone())),
    )
    .with_devices(devices)
    .with_frames(Arc::new(RemotePreview(session.clone())))
}

/// The job's clock, the host's.
#[derive(Debug)]
struct RemoteClock(Arc<Session>);

impl Clock for RemoteClock {
    fn now(&self) -> MonoTime {
        self.0.ask(Request::Now).unwrap_or_else(refused)
    }

    fn utc(&self) -> UtcTime {
        self.0.ask(Request::Utc).unwrap_or_else(refused)
    }

    fn wait_until(
        &self,
        deadline: MonoTime,
        cancel: &Cancel,
    ) -> std::result::Result<MonoTime, Cancelled> {
        if cancel.is_cancelled() {
            return Err(Cancelled);
        }
        match self.0.ask(Request::WaitUntil { deadline }) {
            Ok(woke) => Ok(woke),
            Err(e) if e.kind() == ErrorKind::Cancelled => Err(Cancelled),
            Err(e) => refused(e),
        }
    }
}

/// The instrument lock, as the host's job takes it.
#[derive(Debug)]
struct RemoteLock(Arc<Session>);

impl InstrumentLock for RemoteLock {
    fn acquire(&self, _: &Claim, timeout: Duration, cancel: &Cancel) -> Result<LockGuard> {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let Holding { hold } = self.0.ask(Request::Hold { timeout })?;
        let session = self.0.clone();
        Ok(LockGuard::new(move || {
            session.tell(Request::LetGo { hold });
        }))
    }

    /// Nothing: a run can't reach the lock's status through its context.
    fn status(&self) -> LockStatus {
        LockStatus::default()
    }

    fn subscribe(&self) -> Receiver<LockEvent> {
        none()
    }
}

/// The stage, the host's.
struct RemoteStage {
    session: Arc<Session>,
    capabilities: StageCapabilities,
}

impl Stage for RemoteStage {
    fn capabilities(&self) -> StageCapabilities {
        self.capabilities.clone()
    }

    fn reading(&self) -> Result<StageReading> {
        self.session.ask(Request::StageReading)
    }

    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        self.session.ask(Request::StageMoveTo { target, speed })
    }

    fn move_by(&self, delta: StagePos, speed: Option<f64>) -> Result<()> {
        self.session.ask(Request::StageMoveBy { delta, speed })
    }

    fn jog(&self, velocity: Velocity) -> Result<()> {
        self.session.ask(Request::StageJog { velocity })
    }

    fn stop_jog(&self) -> Result<()> {
        self.session.ask(Request::StageStopJog)
    }

    fn halt(&self) -> Result<()> {
        self.session.ask(Request::StageHalt)
    }

    fn home(&self) -> Result<()> {
        self.session.ask(Request::StageHome)
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        self.session.ask(Request::StageWait { timeout })
    }

    fn backlash(&self) -> Backlash {
        self.session
            .ask(Request::StageBacklash)
            .unwrap_or_else(refused)
    }

    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        self.session.ask(Request::StageSetBacklash { backlash })
    }

    fn subscribe(&self) -> Receiver<StageEvent> {
        none()
    }
}

/// The camera, the host's. It doesn't stream to a run: a run takes the preview's frames, or
/// snaps. It asks the host what the camera can do at each call, as setting a vendor feature
/// can change it (ADR-0038).
struct RemoteCamera {
    session: Arc<Session>,
    /// What the camera can do, as the host lent it at the run's start, or answered last.
    capabilities: Mutex<CameraCapabilities>,
}

impl Camera for RemoteCamera {
    /// What the camera can do now, as the host answers. If the host doesn't, as it refuses
    /// a proxy kept past its run, it is what the host answered last, or lent at the start.
    fn capabilities(&self) -> CameraCapabilities {
        let now = self.session.ask(Request::CameraCapabilities);
        let mut last = (self.capabilities.lock()).unwrap_or_else(PoisonError::into_inner);
        if let Ok(now) = now {
            *last = now;
        }
        last.clone()
    }

    fn config(&self) -> CameraConfig {
        self.session
            .ask(Request::CameraConfig)
            .unwrap_or_else(refused)
    }

    fn configure(&self, config: &CameraConfig) -> Result<()> {
        let config = config.clone();
        self.session.ask(Request::CameraConfigure { config })
    }

    fn start(&self, _: Arc<dyn FrameSink>) -> Result<()> {
        Err(Error::invalid_argument(
            "a library's workflow can't stream the camera: it takes the preview's frames, or \
             snaps",
        ))
    }

    fn stop(&self) -> Result<()> {
        self.session.ask(Request::CameraStop)
    }

    fn is_streaming(&self) -> bool {
        self.session
            .ask(Request::CameraIsStreaming)
            .unwrap_or_else(refused)
    }

    fn snap(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        self.session.frame(Request::CameraSnap { timeout })
    }

    fn trigger(&self) -> Result<()> {
        self.session.ask(Request::CameraTrigger)
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<CameraConfig> {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        self.session.ask(Request::CameraWait { timeout })
    }

    fn features(&self) -> Vec<Feature> {
        self.session
            .ask(Request::CameraFeatures)
            .unwrap_or_else(refused)
    }

    fn feature(&self, name: &str) -> Result<serde_json::Value> {
        let name = name.to_owned();
        self.session.ask(Request::CameraFeature { name })
    }

    fn set_feature(&self, name: &str, value: &serde_json::Value) -> Result<()> {
        let (name, value) = (name.to_owned(), value.clone());
        self.session.ask(Request::CameraSetFeature { name, value })
    }

    fn subscribe(&self) -> Receiver<CameraEvent> {
        none()
    }
}

/// The illumination, the host's.
struct RemoteLight {
    session: Arc<Session>,
    capabilities: IlluminationCapabilities,
}

impl Illumination for RemoteLight {
    fn capabilities(&self) -> IlluminationCapabilities {
        self.capabilities.clone()
    }

    fn state(&self, channel: &str) -> Result<LightState> {
        let channel = channel.to_owned();
        self.session.ask(Request::LightState { channel })
    }

    fn set(&self, channel: &str, state: LightState) -> Result<()> {
        let channel = channel.to_owned();
        self.session.ask(Request::LightSet { channel, state })
    }

    fn on(&self, channel: &str) -> Result<()> {
        let channel = channel.to_owned();
        self.session.ask(Request::LightOn { channel })
    }

    fn off(&self, channel: &str) -> Result<()> {
        let channel = channel.to_owned();
        self.session.ask(Request::LightOff { channel })
    }

    fn set_level(&self, channel: &str, level: f64) -> Result<()> {
        let channel = channel.to_owned();
        self.session.ask(Request::LightSetLevel { channel, level })
    }

    fn flash(&self, channel: &str, level: f64, duration: Duration) -> Result<()> {
        let channel = channel.to_owned();
        let request = Request::LightFlash {
            channel,
            level,
            duration,
        };
        self.session.ask(request)
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<Vec<LightState>> {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        self.session.ask(Request::LightWait { timeout })
    }

    fn subscribe(&self) -> Receiver<IlluminationEvent> {
        none()
    }
}

/// The objective turret, the host's.
struct RemoteTurret {
    session: Arc<Session>,
    capabilities: TurretCapabilities,
}

impl ObjectiveTurret for RemoteTurret {
    fn capabilities(&self) -> TurretCapabilities {
        self.capabilities.clone()
    }

    fn reading(&self) -> Result<TurretReading> {
        self.session.ask(Request::ObjectiveReading)
    }

    fn select(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        self.session.ask(Request::ObjectiveSelect { name })
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<TurretReading> {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        self.session.ask(Request::ObjectiveWait { timeout })
    }

    fn subscribe(&self) -> Receiver<TurretEvent> {
        none()
    }
}

/// The preview's frames, the host's.
struct RemotePreview(Arc<Session>);

impl FrameSource for RemotePreview {
    fn latest(&self, since: MonoTime, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        self.0.frame(Request::Latest { since, timeout })
    }
}

/// The store, the host's.
struct RemoteStore(Arc<Session>);

impl Store for RemoteStore {
    fn create_project(&self, name: &str) -> Result<Project> {
        let name = name.to_owned();
        self.0.ask(Request::CreateProject { name })
    }

    fn ensure_project(&self, name: &str) -> Result<Project> {
        let name = name.to_owned();
        self.0.ask(Request::EnsureProject { name })
    }

    fn projects(&self) -> Result<Vec<Project>> {
        self.0.ask(Request::Projects)
    }

    fn begin(&self, project: Id<Project>, spec: DatasetSpec) -> Result<Box<dyn DatasetWriter>> {
        let Begun {
            writer,
            id,
            written,
        } = self.0.ask(Request::Begin { project, spec })?;
        Ok(Box::new(RemoteWriter {
            session: self.0.clone(),
            writer,
            id,
            written,
        }))
    }

    fn list(&self, query: &Query) -> Result<Page> {
        let query = query.clone();
        self.0.ask(Request::List { query })
    }

    fn get(&self, id: Id<Dataset>) -> Result<Dataset> {
        self.0.ask(Request::Get { id })
    }

    fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
        let Opened {
            reader,
            dataset,
            spec,
        } = self.0.ask(Request::Read { id })?;
        Ok(Box::new(RemoteReader {
            session: self.0.clone(),
            reader,
            dataset,
            spec,
        }))
    }

    fn delete(&self, id: Id<Dataset>) -> Result<()> {
        self.0.ask(Request::Delete { id })
    }

    fn subscribe(&self) -> Receiver<Change> {
        none()
    }
}

/// A dataset begun, the host's, dropped there as this drops.
struct RemoteWriter {
    session: Arc<Session>,
    writer: u64,
    id: Id<Dataset>,
    written: u64,
}

impl DatasetWriter for RemoteWriter {
    fn id(&self) -> Id<Dataset> {
        self.id
    }

    fn written(&self) -> u64 {
        self.written
    }

    fn write(&mut self, frame: &Frame, record: FrameRecord) -> Result<u64> {
        let About { layout, meta } = About::of(frame);
        let request = Request::Write {
            writer: self.writer,
            layout,
            meta,
            record,
        };
        let Wrote { index, written } = self.session.ask_given(request, frame.data())?;
        self.written = written;
        Ok(index)
    }

    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact> {
        let writer = self.writer;
        (self.session).ask_given(Request::Attach { writer, artifact }, bytes)
    }

    fn finish(&mut self) -> Result<Dataset> {
        self.session.ask(Request::Finish {
            writer: self.writer,
        })
    }

    fn abandon(&mut self, reason: &str) -> Result<Dataset> {
        let (writer, reason) = (self.writer, reason.to_owned());
        self.session.ask(Request::Abandon { writer, reason })
    }

    fn attach_parts<'w>(&mut self, artifact: NewArtifact) -> Result<Box<dyn PartsWriter + 'w>>
    where
        Self: 'w,
    {
        let writer = self.writer;
        let Parting { parts } = self
            .session
            .ask(Request::AttachParts { writer, artifact })?;
        Ok(Box::new(RemoteParts {
            session: self.session.clone(),
            parts,
            written: 0,
        }))
    }
}

impl Drop for RemoteWriter {
    fn drop(&mut self) {
        let writer = self.writer;
        self.session.tell(Request::DropWriter { writer });
    }
}

/// An artifact in parts begun, the host's, dropped there as this drops: abandoned, unless it
/// finished.
struct RemoteParts {
    session: Arc<Session>,
    parts: u64,
    written: u64,
}

impl PartsWriter for RemoteParts {
    fn written(&self) -> u64 {
        self.written
    }

    fn part(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        let (parts, name) = (self.parts, name.to_owned());
        (self.session).ask_given::<()>(Request::WritePart { parts, name }, bytes)?;
        self.written += 1;
        Ok(())
    }

    fn finish(&mut self, bytes: &[u8]) -> Result<Parts> {
        let parts = self.parts;
        (self.session).ask_given(Request::FinishParts { parts }, bytes)
    }

    fn abandon(&mut self) -> Result<()> {
        let parts = self.parts;
        self.session.ask(Request::AbandonParts { parts })
    }
}

impl Drop for RemoteParts {
    fn drop(&mut self) {
        let parts = self.parts;
        self.session.tell(Request::DropParts { parts });
    }
}

/// A dataset opened, the host's, dropped there as this drops.
struct RemoteReader {
    session: Arc<Session>,
    reader: u64,
    dataset: Dataset,
    spec: DatasetSpec,
}

impl DatasetReader for RemoteReader {
    fn dataset(&self) -> &Dataset {
        &self.dataset
    }

    fn spec(&self) -> &DatasetSpec {
        &self.spec
    }

    fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>> {
        let reader = self.reader;
        self.session.ask(Request::Frames {
            reader,
            from,
            count,
        })
    }

    fn pixels(&self, index: u64) -> Result<Vec<u8>> {
        let reader = self.reader;
        let ((), pixels) = self.session.ask_lent(Request::Pixels { reader, index })?;
        Ok(pixels)
    }

    fn artifacts(&self) -> Result<Vec<Artifact>> {
        let reader = self.reader;
        self.session.ask(Request::Artifacts { reader })
    }

    fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>> {
        let reader = self.reader;
        let ((), bytes) = self
            .session
            .ask_lent(Request::ArtifactBytes { reader, id })?;
        Ok(bytes)
    }

    fn parts(&self) -> Result<Vec<Parts>> {
        let reader = self.reader;
        self.session.ask(Request::PartsOf { reader })
    }

    fn artifact_parts(&self, id: Id<Artifact>, from: u64, count: usize) -> Result<Vec<Part>> {
        let reader = self.reader;
        self.session.ask(Request::ArtifactParts {
            reader,
            id,
            from,
            count,
        })
    }

    fn artifact_part(&self, id: Id<Artifact>, name: &str) -> Result<Vec<u8>> {
        let (reader, name) = (self.reader, name.to_owned());
        let request = Request::ArtifactPart { reader, id, name };
        let ((), bytes) = self.session.ask_lent(request)?;
        Ok(bytes)
    }
}

impl Drop for RemoteReader {
    fn drop(&mut self) {
        let reader = self.reader;
        self.session.tell(Request::DropReader { reader });
    }
}

/// The settings kept, the host's. A change is made as the host's store makes it, in one
/// step: what the run found kept is swapped for what it makes of it, and made again if what
/// is kept changed meanwhile.
struct RemoteSettings(Arc<Session>);

impl SettingsStore for RemoteSettings {
    fn load(&self, owner: &OwnerId) -> Result<Option<Stored>> {
        let owner = owner.as_str().to_owned();
        self.0.ask(Request::LoadSettings { owner })
    }

    fn update(
        &self,
        owner: &OwnerId,
        change: &mut dyn FnMut(Option<Stored>) -> Result<Option<Stored>>,
    ) -> Result<Option<Stored>> {
        for _ in 0..TRIES {
            let was = self.load(owner)?;
            let now = change(was.clone())?;
            let owner = owner.as_str().to_owned();
            let swapped: Swapped = self.0.ask(Request::SwapSettings { owner, was, now })?;
            if swapped.swapped {
                return Ok(swapped.kept);
            }
        }
        Err(Error::busy(format!(
            "{owner}'s settings changed each time they were changed, {TRIES} times"
        )))
    }

    fn owners(&self) -> Result<Vec<OwnerId>> {
        let owners: Vec<String> = self.0.ask(Request::SettingsOwners)?;
        owners.iter().map(|owner| OwnerId::new(owner)).collect()
    }
}

/// The run's log, the host's.
struct RemoteLog(Arc<Session>);

impl Log for RemoteLog {
    fn log(&self, entry: LogEntry) {
        let LogEntry { level, message, .. } = entry;
        self.0.tell(Request::Log { level, message });
    }
}
