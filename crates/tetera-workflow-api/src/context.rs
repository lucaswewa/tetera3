//! The [`Context`] a workflow runs with: its devices by role, its frames, its datasets, its
//! progress, its cancel, the lock, settings, the clock, the log, and the other workflows.
//!
//! Its blocking calls keep ADR-0008's rules: each wait is measured on the job's clock,
//! ends in [`ErrorKind::Timeout`] past its timeout, and ends at once in
//! [`ErrorKind::Cancelled`] once the job is cancelled, with the reason it was.

use crate::instrument::{Devices, Instrument, Level, LogEntry};
use crate::record;
use crate::run;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, ErrorKind, Frame, Id, MonoTime, Result};
use tetera_data_api::{
    Artifact, Dataset, DatasetSpec, DatasetWriter, FrameRecord, NewArtifact, Parts, PartsWriter,
    Place, Project, Store,
};
use tetera_hal::camera::Camera;
use tetera_hal::illumination::Illumination;
use tetera_hal::objective::ObjectiveTurret;
use tetera_hal::stage::Stage;
use tetera_job_api::{Claim, JobContext, JobId, JobResult, LockGuard, LockUse, Progress};
use tetera_ui_api::{SettingsStore, Values};

/// What a workflow runs with: the job it runs as, and the instrument it runs on.
///
/// A run within another, through [`Context::run`], is part of the same job: it has the
/// job's claim on the lock, so it takes the lock again at once, the job's cancel, so a
/// cancel reaches it, and the job's progress and datasets.
///
/// The context also notes whether it has told its run of a cancel: through
/// [`Context::check`] or [`Context::is_cancelled`], or a wait of its own that the cancel
/// ended. A run that was told, and then says all is well, counts as cancelled ([`run`]).
/// A wait of a device's, given [`Context::cancel`], ends in `Cancelled` too: give that
/// error back.
///
/// [`run`]: crate::run
pub struct Context<'a> {
    job: &'a JobContext,
    instrument: &'a Instrument,
    project: Id<Project>,
    chain: Vec<String>,
    told: AtomicBool,
}

impl<'a> Context<'a> {
    /// The context of a run of the last of `chain`, within the others, outermost first, as
    /// the job `job` on `instrument`, writing its datasets into `project`.
    pub(crate) fn new(
        job: &'a JobContext,
        instrument: &'a Instrument,
        project: Id<Project>,
        chain: Vec<String>,
    ) -> Self {
        Self {
            job,
            instrument,
            project,
            chain,
            told: AtomicBool::new(false),
        }
    }

    /// The workflow running, by ID: the inner one, for a run within another.
    pub fn workflow(&self) -> &str {
        self.chain.last().map_or("", String::as_str)
    }

    /// The workflows this run is within, outermost first, ending with its own.
    pub fn chain(&self) -> &[String] {
        &self.chain
    }

    /// The job it runs as.
    pub fn job(&self) -> JobId {
        self.job.id()
    }

    /// How the job claims the lock: every run within it claims it the same way.
    pub fn claim(&self) -> &Claim {
        self.job.claim()
    }

    /// The project its datasets are written into.
    pub fn project(&self) -> Id<Project> {
        self.project
    }

    /// The clock all its time comes from: the job's.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        self.job.clock()
    }

    /// The time now, on the clock.
    pub fn now(&self) -> MonoTime {
        self.job.clock().now()
    }

    /// The job's cancel, for a device's waits: `stage.wait(timeout, ctx.cancel())`.
    pub fn cancel(&self) -> &Cancel {
        self.job.cancel().as_cancel()
    }

    /// Whether the job has been asked to stop: if it has, the run is told.
    pub fn is_cancelled(&self) -> bool {
        let cancelled = self.job.is_cancelled();
        if cancelled {
            self.told.store(true, Ordering::SeqCst);
        }
        cancelled
    }

    /// An error of kind `Cancelled`, saying why, once the job has been asked to stop: `?` it
    /// between steps.
    pub fn check(&self) -> Result<()> {
        self.waited(self.job.check())
    }

    /// Waits `d` on the clock, unless the job is asked to stop first.
    pub fn sleep(&self, d: Duration) -> Result<()> {
        self.waited(self.job.sleep(d))
    }

    /// Whether the run has been told of its cancel.
    pub(crate) fn was_told(&self) -> bool {
        self.told.load(Ordering::SeqCst)
    }

    /// The job's cancel, as an error saying why.
    pub(crate) fn cancelled(&self) -> Error {
        self.job.cancel().error()
    }

    /// Says how far it has got, as the job's progress.
    pub fn progress(&self, progress: Progress) {
        self.job.progress(progress);
    }

    /// Says `message` to the log, at `level`, as this job and workflow.
    pub fn log(&self, level: Level, message: impl Into<String>) {
        self.instrument.log.log(LogEntry {
            at: self.job.clock().stamp(),
            level,
            job: self.job.id(),
            workflow: self.workflow().to_owned(),
            message: message.into(),
        });
    }

    /// Says what happened, to the log.
    pub fn info(&self, message: impl Into<String>) {
        self.log(Level::Info, message);
    }

    /// Says what went wrong, that the run worked around, to the log.
    pub fn warn(&self, message: impl Into<String>) {
        self.log(Level::Warn, message);
    }

    /// The instrument's devices.
    pub fn devices(&self) -> &Devices {
        &self.instrument.devices
    }

    /// The camera: [`ErrorKind::NotFound`] if the instrument has none.
    pub fn camera(&self) -> Result<&Arc<dyn Camera>> {
        self.instrument.devices.camera()
    }

    /// The stage: [`ErrorKind::NotFound`] if the instrument has none.
    pub fn stage(&self) -> Result<&Arc<dyn Stage>> {
        self.instrument.devices.stage()
    }

    /// The illumination: [`ErrorKind::NotFound`] if the instrument has none.
    pub fn illumination(&self) -> Result<&Arc<dyn Illumination>> {
        self.instrument.devices.illumination()
    }

    /// The objective turret: [`ErrorKind::NotFound`] if the instrument has none.
    pub fn objective(&self) -> Result<&Arc<dyn ObjectiveTurret>> {
        self.instrument.devices.objective()
    }

    /// One frame from the camera, as it is configured, within `timeout`, unless the job is
    /// asked to stop: as [`Camera::snap`] gives it. `Busy` while the camera streams for the
    /// preview: take [`Context::latest_frame`] instead.
    pub fn snap(&self, timeout: Duration) -> Result<Frame> {
        let camera = self.camera()?;
        self.waited(camera.snap(timeout, self.cancel()))
    }

    /// The newest frame of the preview exposed at or after `since`, waiting up to
    /// `timeout` for one, unless the job is asked to stop: as
    /// [`FrameSource::latest`](crate::FrameSource::latest) gives it.
    /// [`ErrorKind::NotFound`] if the instrument has no preview.
    pub fn latest_frame(&self, since: MonoTime, timeout: Duration) -> Result<Frame> {
        let frames = (self.instrument.frames.as_ref())
            .ok_or_else(|| Error::not_found("this instrument has no preview"))?;
        self.waited(frames.latest(since, timeout, self.cancel()))
    }

    /// What is recorded of `frame` as it is written at `place`: the camera, the stage's
    /// position, the objective and the lights, as they are now. See [`record::of`].
    pub fn record(&self, frame: &Frame, place: Place) -> Result<FrameRecord> {
        record::of(&self.instrument.devices, frame, place)
    }

    /// The store, to read what is there.
    pub fn store(&self) -> &Arc<dyn Store> {
        &self.instrument.store
    }

    /// Begins a dataset in the run's project, as `spec` says, made by this workflow unless
    /// `spec` names another: recorded at once as the job's, so that it is kept, marked
    /// incomplete, however the run ends. Each artifact attached through the writer is
    /// recorded as the job's too, and each in parts once it finishes (ADR-0047).
    pub fn begin(&self, mut spec: DatasetSpec) -> Result<Box<dyn DatasetWriter + 'a>> {
        if spec.workflow.is_none() {
            spec.workflow = Some(self.workflow().to_owned());
        }
        let inner = self.instrument.store.begin(self.project, spec)?;
        self.job.dataset(inner.id().uuid());
        Ok(Box::new(Recording {
            inner,
            job: self.job,
        }))
    }

    /// Where settings are kept, by owner, to read with a [`Settings`](tetera_ui_api::Settings):
    /// a calibration's results, a device's settings.
    pub fn settings(&self) -> &Arc<dyn SettingsStore> {
        &self.instrument.settings
    }

    /// Takes the instrument lock as the job, waiting up to `timeout`, unless the job is
    /// asked to stop: at once, if the job holds it already. For a workflow that doesn't hold
    /// the lock for all of its run, but must for a part of it, as to move.
    pub fn hold(&self, timeout: Duration) -> Result<LockGuard> {
        self.waited(self.job.hold(timeout))
    }

    /// Runs the workflow `id` within this run, with `settings` in place of those kept for
    /// it: as part of this job, so with its claim on the lock and its cancel. It takes the
    /// lock if its descriptor says so, which is at once if the job holds it, and waits for
    /// it, unless the job is asked to stop, if not. Gives what it gives back, once it ends.
    ///
    /// Refused, before it runs, as [`ErrorKind::NotFound`] if there is no workflow `id`;
    /// as [`ErrorKind::InvalidArgument`] if it is one this run is within, or its settings
    /// don't pass its checks. Its outcome is judged as a job's is ([`run`]).
    pub fn run(&self, id: &str, settings: Values) -> Result<JobResult> {
        self.check()?;
        let workflow = (self.instrument.workflows.find(id))
            .ok_or_else(|| Error::not_found(format!("no workflow `{id}` is registered")))?;
        if self.chain.iter().any(|within| within == id) {
            return Err(Error::invalid_argument(format!(
                "`{id}` can't run within itself: {} → {id}",
                self.chain.join(" → ")
            )));
        }
        let settings = run::prepare(&*workflow, &*self.instrument.settings, settings)?;
        let _held = match workflow.descriptor().lock {
            LockUse::Exclusive => Some(self.hold(Duration::MAX)?),
            LockUse::OptOut => None,
        };
        let mut chain = self.chain.clone();
        chain.push(id.to_owned());
        let inner = Context::new(self.job, self.instrument, self.project, chain);
        self.waited(run::outcome(&*workflow, &inner, settings))
    }

    /// `result`, as a wait of this context's gave it: if the job's cancel ended it, the run
    /// is told, and the error is the cancel's, saying why.
    fn waited<T>(&self, result: Result<T>) -> Result<T> {
        match result {
            Err(e) if e.kind() == ErrorKind::Cancelled && self.job.is_cancelled() => {
                self.told.store(true, Ordering::SeqCst);
                Err(self.job.cancel().error())
            }
            result => result,
        }
    }
}

impl std::fmt::Debug for Context<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("job", &self.job.id())
            .field("chain", &self.chain)
            .field("project", &self.project)
            .field("told", &self.was_told())
            .finish_non_exhaustive()
    }
}

/// A dataset's writer that records, as the job's, each artifact it attaches.
struct Recording<'a> {
    inner: Box<dyn DatasetWriter>,
    job: &'a JobContext,
}

impl DatasetWriter for Recording<'_> {
    fn id(&self) -> Id<Dataset> {
        self.inner.id()
    }

    fn written(&self) -> u64 {
        self.inner.written()
    }

    fn write(&mut self, frame: &Frame, record: FrameRecord) -> Result<u64> {
        self.inner.write(frame, record)
    }

    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact> {
        let attached = self.inner.attach(artifact, bytes)?;
        self.job.artifact(attached.id.uuid());
        Ok(attached)
    }

    fn finish(&mut self) -> Result<Dataset> {
        self.inner.finish()
    }

    fn abandon(&mut self, reason: &str) -> Result<Dataset> {
        self.inner.abandon(reason)
    }

    fn attach_parts<'w>(&mut self, artifact: NewArtifact) -> Result<Box<dyn PartsWriter + 'w>>
    where
        Self: 'w,
    {
        let inner = self.inner.attach_parts(artifact)?;
        Ok(Box::new(RecordingParts {
            inner,
            job: self.job,
        }))
    }
}

/// The writer of an artifact in parts that records it, as the job's, once it finishes: an
/// artifact abandoned is none of the job's.
struct RecordingParts<'w> {
    inner: Box<dyn PartsWriter + 'w>,
    job: &'w JobContext,
}

impl PartsWriter for RecordingParts<'_> {
    fn written(&self) -> u64 {
        self.inner.written()
    }

    fn part(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.inner.part(name, bytes)
    }

    fn finish(&mut self, bytes: &[u8]) -> Result<Parts> {
        let finished = self.inner.finish(bytes)?;
        self.job.artifact(finished.artifact.id.uuid());
        Ok(finished)
    }

    fn abandon(&mut self) -> Result<()> {
        self.inner.abandon()
    }
}
