//! Fakes for testing workflows: [`FakeFrames`], a preview's frames; [`MemoryLog`], a log
//! kept in a list; and [`FakeInstrument`], an instrument of the HAL's fakes, a store and
//! settings in memory, and a job service, all on one [`ManualClock`].

use crate::instrument::{Device, Devices, FrameSource, Instrument, Log, LogEntry};
use crate::run::{self, Request};
use crate::workflow::{Workflow, Workflows};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, Frame, Id, ManualClock, MonoTime, Result, SystemClock};
use tetera_data_api::{MemoryStore, Project, Store};
use tetera_hal::camera::FrameSink;
use tetera_hal::fake::camera::FakeCamera;
use tetera_hal::fake::illumination::FakeIllumination;
use tetera_hal::fake::objective::FakeTurret;
use tetera_hal::fake::stage::{FakeStage, Pace};
use tetera_job_api::{FakeJobService, Job, JobId, JobService};
use tetera_ui_api::MemorySettings;

/// How long [`FakeInstrument::wait`] waits, in real time, for a job to end before it fails.
pub const WAIT: Duration = Duration::from_secs(10);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A preview's frames, as they are pushed to it, or streamed into it by a camera through
/// [`FakeFrames::sink`]: it keeps the newest alone, as a preview does, so that it holds no
/// more of the camera's pool than one buffer. It passes
/// [`contract::all`](crate::contract::all).
#[derive(Debug)]
pub struct FakeFrames {
    clock: Arc<dyn Clock>,
    state: Mutex<FramesState>,
}

#[derive(Debug)]
struct FramesState {
    newest: Option<Frame>,
    /// Cancelled, and replaced, at each frame: what a wait for one waits on.
    wake: Cancel,
}

impl FakeFrames {
    /// No frames yet; time from `clock`.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            state: Mutex::new(FramesState {
                newest: None,
                wake: Cancel::new(),
            }),
        }
    }

    /// Takes `frame`, the newest, and wakes the waits for one.
    pub fn push(&self, frame: Frame) {
        let wake = {
            let mut state = locked(&self.state);
            state.newest = Some(frame);
            std::mem::replace(&mut state.wake, Cancel::new())
        };
        wake.cancel();
    }

    /// A sink for a camera's stream that pushes each frame here.
    pub fn sink(self: &Arc<Self>) -> Arc<dyn FrameSink> {
        let frames = self.clone();
        Arc::new(move |frame: Frame| frames.push(frame))
    }

    /// The newest frame, if it was exposed at or after `since`, and what a wait for the next
    /// waits on.
    fn look(&self, since: MonoTime) -> (Option<Frame>, Cancel) {
        let state = locked(&self.state);
        let found = (state.newest.as_ref())
            .filter(|f| f.meta().exposure_start.mono >= since)
            .cloned();
        (found, state.wake.clone())
    }
}

impl FrameSource for FakeFrames {
    fn latest(&self, since: MonoTime, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        let deadline = self.clock.now().saturating_add(timeout);
        loop {
            let (found, wake) = self.look(since);
            if let Some(frame) = found {
                return Ok(frame);
            }
            if cancel.is_cancelled() {
                return Err(Error::cancelled("the wait for a frame was cancelled"));
            }
            if self.clock.now() >= deadline {
                return Err(Error::timeout(format!(
                    "no frame exposed since {since:?} came in {timeout:?}"
                )));
            }
            let _woken = cancel.on_cancel({
                let wake = wake.clone();
                move || wake.cancel()
            });
            // Ended early by a frame or the cancel, or on time: either way, it looks again.
            let _ = self.clock.wait_until(deadline, &wake);
        }
    }
}

/// A log that keeps every entry, in order.
#[derive(Debug, Default)]
pub struct MemoryLog {
    entries: Mutex<Vec<LogEntry>>,
}

impl MemoryLog {
    /// An empty log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Every entry so far, in order.
    pub fn entries(&self) -> Vec<LogEntry> {
        locked(&self.entries).clone()
    }

    /// What each entry so far says, in order.
    pub fn messages(&self) -> Vec<String> {
        (locked(&self.entries).iter())
            .map(|e| e.message.clone())
            .collect()
    }
}

impl Log for MemoryLog {
    fn log(&self, entry: LogEntry) {
        locked(&self.entries).push(entry);
    }
}

/// The workflows of a [`FakeInstrument`], which a test adds to as it goes.
#[derive(Default)]
struct Added {
    workflows: Mutex<Vec<Arc<dyn Workflow>>>,
}

impl Workflows for Added {
    fn find(&self, id: &str) -> Option<Arc<dyn Workflow>> {
        locked(&self.workflows).find(id)
    }
}

/// An instrument of fakes, for testing workflows: the HAL's fake camera, stage, light and
/// turret, [`FakeFrames`], a [`MemoryStore`] with a project, [`MemorySettings`], a
/// [`MemoryLog`] and a [`FakeJobService`], all on one [`ManualClock`]. Its stage moves at
/// once, and its camera's frames take their exposure on the clock.
pub struct FakeInstrument {
    /// The clock everything's time comes from.
    pub clock: ManualClock,
    /// The camera.
    pub camera: Arc<FakeCamera>,
    /// The stage.
    pub stage: Arc<FakeStage>,
    /// The light.
    pub illumination: Arc<FakeIllumination>,
    /// The turret.
    pub objective: Arc<FakeTurret>,
    /// The preview's frames.
    pub frames: Arc<FakeFrames>,
    /// The store.
    pub store: Arc<MemoryStore>,
    /// The settings.
    pub settings: Arc<MemorySettings>,
    /// The log.
    pub log: Arc<MemoryLog>,
    /// The jobs.
    pub jobs: FakeJobService,
    /// The project datasets go into.
    pub project: Id<Project>,
    added: Arc<Added>,
}

impl FakeInstrument {
    /// An instrument of fakes, at the Unix epoch on its clock, with no workflows yet.
    pub fn new() -> Self {
        let clock = ManualClock::default();
        let time: Arc<dyn Clock> = Arc::new(clock.clone());
        let store = Arc::new(MemoryStore::new(time.clone()));
        let project = store
            .ensure_project("Bench")
            .expect("a store in memory makes a project")
            .id;
        Self {
            camera: Arc::new(FakeCamera::new(time.clone(), 1_000.0)),
            stage: Arc::new(FakeStage::new(time.clone(), Pace::Instant)),
            illumination: Arc::new(FakeIllumination::new(time.clone())),
            objective: Arc::new(FakeTurret::new(time.clone())),
            frames: Arc::new(FakeFrames::new(time.clone())),
            store,
            settings: Arc::new(MemorySettings::new()),
            log: Arc::new(MemoryLog::new()),
            jobs: FakeJobService::new(time),
            project,
            added: Arc::default(),
            clock,
        }
    }

    /// Adds `workflow`, for runs to find by its ID.
    pub fn add(&self, workflow: Arc<dyn Workflow>) {
        locked(&self.added.workflows).push(workflow);
    }

    /// Every device, by role.
    pub fn devices(&self) -> Devices {
        Devices::new()
            .with(Device::Stage(self.stage.clone()))
            .with(Device::Objective(self.objective.clone()))
            .with(Device::Illumination(self.illumination.clone()))
            .with(Device::Camera(self.camera.clone()))
    }

    /// The instrument a workflow runs on: every device, the preview, the store, the
    /// settings, the log, and the workflows added.
    pub fn instrument(&self) -> Instrument {
        Instrument::new(
            self.store.clone(),
            self.settings.clone(),
            self.added.clone(),
            self.log.clone(),
        )
        .with_devices(self.devices())
        .with_frames(self.frames.clone())
    }

    /// A run of the workflow `id`, as it is set, into the project, for `test`.
    pub fn request(&self, id: &str) -> Request {
        Request::new(id, self.project, "test")
    }

    /// Submits `request` as a job, as [`submit`](crate::submit) does.
    pub fn submit(&self, request: Request) -> Result<Job> {
        run::submit(&self.jobs, &self.instrument(), request)
    }

    /// The job `id`, once it has ended: a panic if it hasn't in [`WAIT`], in real time,
    /// since the clock moves only when the test moves it.
    pub fn wait(&self, id: JobId) -> Job {
        let net = Cancel::new();
        let done = Cancel::new();
        let watchdog = std::thread::spawn({
            let (net, done) = (net.clone(), done.clone());
            move || {
                if SystemClock::new().wait_for(WAIT, &done).is_ok() {
                    net.cancel();
                }
            }
        });
        let ended = self.jobs.wait(id, Duration::MAX, &net);
        done.cancel();
        let _ = watchdog.join();
        match ended {
            Ok(job) => job,
            Err(e) => panic!("job {id} didn't end in {WAIT:?}: {e}"),
        }
    }

    /// Submits `request`, and gives its job once it has ended, as [`FakeInstrument::wait`].
    pub fn run(&self, request: Request) -> Result<Job> {
        let job = self.submit(request)?;
        Ok(self.wait(job.id))
    }
}

impl Default for FakeInstrument {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for FakeInstrument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeInstrument")
            .field("now", &self.clock.now())
            .field("project", &self.project)
            .finish_non_exhaustive()
    }
}

impl Drop for FakeInstrument {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}
