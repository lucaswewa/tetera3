//! What the capture workflow's tests share: `capture` installed as the server installs it,
//! on an acquisition of the tests' own; the simulator on the system's clock; the HAL's fakes
//! on a manual clock; and a store that refuses to write, to break a save on purpose.

#![allow(dead_code)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_acquire::Acquisition;
use tetera_compute::Compute;
use tetera_ext_api::core::{Cancel, Clock, Error, Frame, Id, Result, SystemClock};
use tetera_ext_api::data::store::{DatasetReader, Page, Query};
use tetera_ext_api::data::{
    Artifact, Change, Dataset, DatasetSpec, DatasetWriter, FrameEntry, FrameRecord, MemoryStore,
    NewArtifact, Project, Store,
};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{Job, JobEvent, JobId, JobService};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{MemorySettings, Values};
use tetera_ext_api::workflow::fake::{FakeInstrument, MemoryLog};
use tetera_ext_api::workflow::{Device, Devices, Instrument, Request, run};
use tetera_ext_api::{About, Registrar, extension};
use tetera_pipeline::Engine;
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_stage::{VirtualStage, VirtualStageConfig};
use tetera_wf_capture::{CaptureOutput, EXTENSION, ID};

/// How long a test waits for a thread or a job, in real time, before it fails: long, for a
/// machine that builds while it tests.
pub const SAFETY: Duration = Duration::from_secs(120);

/// `n` ms.
pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// `json`, an object, as settings.
pub fn values(json: serde_json::Value) -> Values {
    match json {
        serde_json::Value::Object(values) => values,
        other => panic!("settings are an object, not {other}"),
    }
}

/// An engine of no nodes, on the CPU: no preview session runs in these tests.
pub fn engine() -> Arc<Engine> {
    let compute = Arc::new(Compute::cpu_only().unwrap());
    Arc::new(Engine::new(Registrar::new().nodes().clone(), compute))
}

/// An acquisition of `camera`, on `clock`: streaming, as the server starts it.
pub fn acquisition(camera: Arc<dyn Camera>, clock: Arc<dyn Clock>) -> Arc<Acquisition> {
    Arc::new(Acquisition::start(Some(camera), engine(), clock).unwrap())
}

/// A registrar with `capture` installed on `acquisition`, as the server installs it once
/// the acquisition has started.
pub fn installed(acquisition: &Arc<Acquisition>) -> Registrar {
    let mut registrar = Registrar::new();
    let about = About::new(EXTENSION, "The capture workflow", Version::new(0, 1, 0));
    let register = tetera_wf_capture::register_with(acquisition.clone());
    registrar
        .install(&extension::from_fn(about, register))
        .unwrap();
    registrar
}

/// A run's output, as its job left it.
pub fn output(job: &Job) -> CaptureOutput {
    let result = job.result.as_ref().expect("a result");
    serde_json::from_value(result.output.clone()).expect("a capture's output")
}

/// What `store` holds of `dataset`: the dataset, its frames, and its artifacts.
pub fn read(store: &dyn Store, dataset: Id<Dataset>) -> (Dataset, Vec<FrameEntry>, Vec<Artifact>) {
    let reader = store.read(dataset).unwrap();
    let frames = reader.frames(0, 10_000).unwrap();
    (
        reader.dataset().clone(),
        frames,
        reader.artifacts().unwrap(),
    )
}

/// Artifact `name`'s bytes in `dataset`.
pub fn bytes(store: &dyn Store, dataset: Id<Dataset>, name: &str) -> Vec<u8> {
    let reader = store.read(dataset).unwrap();
    let artifacts = reader.artifacts().unwrap();
    let artifact =
        (artifacts.iter().find(|a| a.name == name)).unwrap_or_else(|| panic!("no artifact {name}"));
    reader.artifact_bytes(artifact.id).unwrap()
}

/// A JPEG's size, decoded.
pub fn jpeg_size(jpeg: &[u8]) -> (u32, u32) {
    let decoded = tetera_jpeg::decode(jpeg, 256 << 20).unwrap();
    (decoded.width(), decoded.height())
}

/// The simulator on the system's clock, as the server makes it for `sim-stage` and
/// `sim-camera`: its stage and its camera at their defaults, the camera streaming into an
/// acquisition, with `capture` installed on it; a store, settings and a log in memory; and
/// jobs.
pub struct Sim {
    pub clock: Arc<dyn Clock>,
    pub stage: Arc<VirtualStage>,
    pub camera: Arc<VirtualCamera>,
    pub acquisition: Arc<Acquisition>,
    pub registrar: Registrar,
    pub store: Arc<MemoryStore>,
    pub project: Id<Project>,
    pub log: Arc<MemoryLog>,
    pub jobs: FakeJobService,
    pub instrument: Instrument,
}

impl Sim {
    /// The simulator, its camera streaming.
    pub fn new() -> Sim {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let stage = VirtualStage::new(clock.clone(), VirtualStageConfig::default()).unwrap();
        let stage = Arc::new(stage);
        let settings = SimCameraSettings::default();
        let camera = VirtualCamera::new(clock.clone(), Rig::stage(stage.clone()), &settings);
        let camera = Arc::new(camera.unwrap());
        let acquisition = acquisition(camera.clone(), clock.clone());
        assert!(
            acquisition.is_streaming(),
            "{:?}",
            acquisition.stream_error()
        );
        let registrar = installed(&acquisition);
        let store = Arc::new(MemoryStore::new(clock.clone()));
        let project = store.ensure_project("Bench").unwrap().id;
        let log = Arc::new(MemoryLog::new());
        let devices = Devices::new()
            .with(Device::Stage(stage.clone()))
            .with(Device::Camera(camera.clone()));
        let instrument = Instrument::new(
            store.clone(),
            Arc::new(MemorySettings::new()),
            Arc::new(registrar.workflows().clone()),
            log.clone(),
        )
        .with_devices(devices)
        .with_frames(acquisition.frames().unwrap());
        Sim {
            jobs: FakeJobService::new(clock.clone()),
            clock,
            stage,
            camera,
            acquisition,
            registrar,
            store,
            project,
            log,
            instrument,
        }
    }

    /// Submits a run of `capture` with `settings`.
    pub fn submit(&self, settings: serde_json::Value) -> Result<Job> {
        let request = Request::new(ID, self.project, "test").with_settings(values(settings));
        run::submit(&self.jobs, &self.instrument, request)
    }

    /// The job `id`, once it has ended: a panic if it hasn't in [`SAFETY`].
    pub fn wait(&self, id: JobId) -> Job {
        match self.jobs.wait(id, SAFETY, &Cancel::new()) {
            Ok(job) => job,
            Err(e) => panic!("job {id} didn't end: {e}"),
        }
    }
}

/// The HAL's fakes on a manual clock, from [`FakeInstrument`], with an acquisition of its
/// camera, `capture` installed on it and added to the instrument. Each frame takes its
/// exposure on the clock.
pub struct Bench {
    pub bench: FakeInstrument,
    pub acquisition: Arc<Acquisition>,
    pub registrar: Registrar,
}

impl Bench {
    /// The fakes, the camera exposing each frame for `exposure`, and its stream off, so a
    /// capture snaps.
    pub fn new(exposure: Duration) -> Bench {
        let bench = Bench::streaming(exposure);
        bench.acquisition.stop_stream().unwrap();
        bench
    }

    /// The same, the camera streaming into the acquisition, as it starts: its first frame
    /// exposed from the clock's start, the next straight after.
    pub fn streaming(exposure: Duration) -> Bench {
        let bench = FakeInstrument::new();
        let mut config = bench.camera.config();
        config.exposure = exposure;
        bench.camera.configure(&config).unwrap();
        let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
        let acquisition = acquisition(bench.camera.clone(), clock);
        let registrar = installed(&acquisition);
        let workflows = registrar.workflows();
        bench.add(workflows.get(ID).expect("installed").item.clone());
        Bench {
            bench,
            acquisition,
            registrar,
        }
    }

    /// A request for a run of `capture` with `settings`.
    pub fn request(&self, settings: serde_json::Value) -> Request {
        self.bench.request(ID).with_settings(values(settings))
    }

    /// Submits a run of `capture` with `settings`.
    pub fn submit(&self, settings: serde_json::Value) -> Result<Job> {
        self.bench.submit(self.request(settings))
    }

    /// The instrument, its store `store` and its devices `devices`, with no preview.
    pub fn instrument(&self, store: Arc<dyn Store>, devices: Devices) -> Instrument {
        Instrument::new(
            store,
            self.bench.settings.clone(),
            Arc::new(self.registrar.workflows().clone()),
            self.bench.log.clone(),
        )
        .with_devices(devices)
    }

    /// The job `id`, once it has ended: a panic if it hasn't in [`SAFETY`], in real time, as
    /// the clock moves only when the test moves it.
    pub fn wait(&self, id: JobId) -> Job {
        let (net, done) = (Cancel::new(), Cancel::new());
        let watchdog = std::thread::spawn({
            let (net, done) = (net.clone(), done.clone());
            move || {
                if SystemClock::new().wait_for(SAFETY, &done).is_ok() {
                    net.cancel();
                }
            }
        });
        let ended = self.bench.jobs.wait(id, Duration::MAX, &net);
        done.cancel();
        let _ = watchdog.join();
        ended.unwrap_or_else(|e| panic!("job {id} didn't end in {SAFETY:?}: {e}"))
    }

    /// Steps the clock `by` once `n` waits are on it.
    pub fn step(&self, n: usize, by: Duration) {
        assert!(
            self.bench.clock.wait_for_waiters(n, SAFETY),
            "{n} waits on the clock, not {}",
            self.bench.clock.waiting()
        );
        self.bench.clock.advance(by);
    }
}

/// Waits for job `id` to say `said` as its progress, of the jobs' `events`.
pub fn said(events: &Receiver<JobEvent>, id: JobId, said: &str) {
    loop {
        match events.recv_timeout(SAFETY) {
            Ok(JobEvent::Progress { id: of, progress }) if of == id && progress.message == said => {
                return;
            }
            Ok(JobEvent::Ended { job }) if job.id == id => {
                panic!("job {id} ended before it said {said:?}: {:?}", job.error)
            }
            Ok(_) => {}
            Err(e) => panic!("job {id} didn't say {said:?}: {e}"),
        }
    }
}

/// A folder of the test's own, taken away when it is dropped.
pub struct Scratch(pub std::path::PathBuf);

impl Scratch {
    /// A new, empty folder.
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("tetera-wf-capture-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A store in memory that writes `frames` frames, then refuses every write after them,
/// as a full disk would.
pub struct Refusing {
    pub inner: Arc<MemoryStore>,
    left: Arc<Mutex<u64>>,
}

impl Refusing {
    /// `inner`, writing `frames` frames before it refuses.
    pub fn new(inner: Arc<MemoryStore>, frames: u64) -> Self {
        Self {
            inner,
            left: Arc::new(Mutex::new(frames)),
        }
    }
}

impl Store for Refusing {
    fn create_project(&self, name: &str) -> Result<Project> {
        self.inner.create_project(name)
    }

    fn ensure_project(&self, name: &str) -> Result<Project> {
        self.inner.ensure_project(name)
    }

    fn projects(&self) -> Result<Vec<Project>> {
        self.inner.projects()
    }

    fn begin(&self, project: Id<Project>, spec: DatasetSpec) -> Result<Box<dyn DatasetWriter>> {
        Ok(Box::new(RefusingWriter {
            inner: self.inner.begin(project, spec)?,
            left: self.left.clone(),
        }))
    }

    fn list(&self, query: &Query) -> Result<Page> {
        self.inner.list(query)
    }

    fn get(&self, id: Id<Dataset>) -> Result<Dataset> {
        self.inner.get(id)
    }

    fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
        self.inner.read(id)
    }

    fn delete(&self, id: Id<Dataset>) -> Result<()> {
        self.inner.delete(id)
    }

    fn subscribe(&self) -> Receiver<Change> {
        self.inner.subscribe()
    }
}

/// [`Refusing`]'s writer.
struct RefusingWriter {
    inner: Box<dyn DatasetWriter>,
    left: Arc<Mutex<u64>>,
}

impl DatasetWriter for RefusingWriter {
    fn id(&self) -> Id<Dataset> {
        self.inner.id()
    }

    fn written(&self) -> u64 {
        self.inner.written()
    }

    fn write(&mut self, frame: &Frame, record: FrameRecord) -> Result<u64> {
        let mut left = self.left.lock().unwrap();
        match left.checked_sub(1) {
            Some(fewer) => {
                *left = fewer;
                self.inner.write(frame, record)
            }
            None => Err(Error::hardware("the disk is full")),
        }
    }

    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact> {
        self.inner.attach(artifact, bytes)
    }

    fn finish(&mut self) -> Result<Dataset> {
        self.inner.finish()
    }

    fn abandon(&mut self, reason: &str) -> Result<Dataset> {
        self.inner.abandon(reason)
    }
}
