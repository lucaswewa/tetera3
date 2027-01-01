//! The four scans on the simulator, in the tests' own process (P4.02): the simulated camera
//! streaming its slide on the simulated stage, as the preview's frames, on a `ManualClock`
//! that the test steps a millisecond at a time once every thread that waits on it waits, as
//! P3.03's bench does. Autofocus and the smart stack are P3.03's own; `stitch` is the tests'
//! fake, which stitches, fails, or isn't there.
//!
//! Each scan's dataset, its frames' places, its log and its record; every frame taken where
//! it was recorded, reached from below, so that the stage's play is taken up on the same
//! side; glass passed by and tissue imaged; the refusals before any move; a cancel keeping
//! what was taken, incomplete, and the stage back where the scan began; a halt leaving the
//! stage where it stopped; and the stitching run, skipped and failing. No time taken is
//! asserted.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_calibration::Setup;
use tetera_calibration::background::{Background, Detection};
use tetera_calibration::mapping::{CameraStageMapping, Geometry};
use tetera_ext_api::core::{
    Clock, ErrorKind, Frame, Id, ManualClock, MonoTime, Result, StagePos, SystemClock, Um, UtcTime,
};
use tetera_ext_api::data::{
    Artifact, Dataset, DatasetKind, DatasetSpec, DatasetState, FrameEntry, MemoryStore, Project,
    Query, Store,
};
use tetera_ext_api::hal::camera::{Camera, FrameSink};
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{CancelReason, Job, JobId, JobResult, JobService, JobState};
use tetera_ext_api::ui::{MemorySettings, Settings, Values};
use tetera_ext_api::workflow::fake::{FakeFrames, MemoryLog};
use tetera_ext_api::workflow::{
    Category, Context, Device, Devices, Instrument, Request, Workflow, WorkflowDescriptor, parse,
    run,
};
use tetera_ext_api::{About, Registrar, extension};
use tetera_imaging::focus::sharpness;
use tetera_sim_camera::{CameraFault, Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_sample::{Options, Piece, Specimen, Tissue, TissueConfig};
use tetera_sim_stage::{GrblState, VirtualStage, VirtualStageConfig};
use tetera_wf_autofocus::SmartStackSettings;
use tetera_wf_autofocus::judge::Counts;
use tetera_wf_autofocus::smart::{MAX_EXTRA, START_BELOW};
use tetera_wf_capture::preview::Packed;
use tetera_wf_scan::record::{ScanOutput, ScanRecord, Stitching};
use tetera_wf_scan::settings::Scan;
use tetera_wf_scan::{HISTO, POSITIONS, RASTER, SCAN_JSON, SCAN_LOG, SNAKE, STITCH};

/// How long, in real time, a test waits for the threads to settle, at any one step of the
/// clock, before it fails: long, for a machine that builds while it tests. A run may take
/// far longer in all.
const SAFETY: Duration = Duration::from_secs(120);

/// How long, in real time, a bench that is dropped with a run still going, as when its test
/// failed part-way, steps the clock for the run to end once cancelled.
const WIND_DOWN: Duration = Duration::from_secs(60);

/// How near its target the simulated stage ends a move, µm: its step.
const STEP: f64 = 0.3125;

/// What the camera's sink saw of each frame as it came: where the stage truly was at the
/// middle of its middle row's exposure, as the stage's plan says.
#[derive(Debug, Clone, Copy)]
struct Seen {
    /// When the frame's exposure began: which frame it was.
    start: MonoTime,
    /// Where the stage said it was.
    reported: StagePos,
    /// Where its carriage, and the slide, truly was.
    carriage: StagePos,
}

/// A background to measure from the first frame exposed from a time, as the camera's sink
/// sees it.
#[derive(Debug, Default)]
struct Glass {
    wanted: Mutex<Option<(MonoTime, Setup)>>,
    measured: Mutex<Option<Result<Background>>>,
}

impl Glass {
    /// Measures the background from `frame`, if one is wanted from before it was exposed.
    fn see(&self, frame: &Frame) {
        let mut wanted = self.wanted.lock().unwrap();
        let Some((since, setup)) = wanted.as_ref() else {
            return;
        };
        if frame.meta().exposure_start.mono < *since {
            return;
        }
        let made = Background::measure(
            frame,
            setup.clone(),
            UtcTime::UNIX_EPOCH,
            Detection::default(),
        );
        *self.measured.lock().unwrap() = Some(made);
        *wanted = None;
    }
}

/// How the tests' `stitch` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stitch {
    /// There is none.
    Absent,
    /// It says it stitched what it is given.
    Runs,
    /// It fails.
    Fails,
}

/// The tests' `stitch`'s settings: the dataset it is given.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
struct StitchSettings {
    /// The scan to stitch.
    dataset: Option<String>,
}

/// A `stitch` of the tests' own, in place of P4.04's: it keeps what it is given, and says it
/// stitched it, or fails.
struct FakeStitch {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    fails: bool,
    given: Arc<Mutex<Vec<Option<String>>>>,
}

impl Workflow for FakeStitch {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn run(&self, _ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: StitchSettings = parse(settings)?;
        self.given.lock().unwrap().push(settings.dataset.clone());
        match self.fails {
            true => Err(tetera_ext_api::core::Error::internal(
                "the fake stitch fails",
            )),
            false => Ok(JobResult::summary(format!(
                "Stitched {}",
                settings.dataset.unwrap_or_default()
            ))),
        }
    }
}

/// How a bench is made.
struct Rigging {
    stage: VirtualStageConfig,
    camera: SimCameraSettings,
    /// What is on the slide, if not the camera's own.
    specimen: Option<Arc<dyn Specimen>>,
    /// Whether the camera–stage mapping is kept.
    mapped: bool,
    stitch: Stitch,
}

impl Default for Rigging {
    /// The stage idle at the origin with no play, the smaller camera on its own slide, the
    /// mapping kept, and no `stitch`.
    fn default() -> Self {
        Self {
            stage: starting(0.0),
            camera: small(),
            specimen: None,
            mapped: true,
            stitch: Stitch::Absent,
        }
    }
}

/// The simulator on a ManualClock, autofocus and the scans installed.
struct Bench {
    clock: ManualClock,
    stage: Arc<VirtualStage>,
    camera: Arc<VirtualCamera>,
    seen: Arc<Mutex<Vec<Seen>>>,
    glass: Arc<Glass>,
    store: Arc<MemoryStore>,
    project: Id<Project>,
    settings: Arc<MemorySettings>,
    /// Taken as the bench drops: dropped once every run has ended, or left, if one won't.
    jobs: Option<FakeJobService>,
    /// The runs submitted.
    submitted: Mutex<Vec<JobId>>,
    instrument: Instrument,
    log: Arc<MemoryLog>,
    /// What the tests' `stitch` was given, each time it ran.
    stitched: Arc<Mutex<Vec<Option<String>>>>,
}

impl Bench {
    /// The bench `rigging` says.
    fn new(rigging: Rigging) -> Bench {
        let clock = ManualClock::default();
        let time: Arc<dyn Clock> = Arc::new(clock.clone());
        let stage = Arc::new(VirtualStage::new(time.clone(), rigging.stage).unwrap());
        let camera = VirtualCamera::new(time.clone(), Rig::stage(stage.clone()), &rigging.camera);
        let camera = Arc::new(camera.unwrap());
        if let Some(specimen) = rigging.specimen {
            camera.set_specimen(Some(specimen));
        }
        let frames = Arc::new(FakeFrames::new(time.clone()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let glass = Arc::new(Glass::default());
        camera
            .start(recorder(&stage, &frames, &seen, &glass))
            .unwrap();
        let settings = Arc::new(MemorySettings::new());
        if rigging.mapped {
            tetera_calibration::save(&*settings, &mapping(&camera, &stage)).unwrap();
        }
        let stitched = Arc::new(Mutex::new(Vec::new()));
        let registrar = installed(&settings, &time, rigging.stitch, &stitched);
        let store = Arc::new(MemoryStore::new(time.clone()));
        let project = store.ensure_project("Bench").unwrap().id;
        let devices = Devices::new()
            .with(Device::Stage(stage.clone()))
            .with(Device::Camera(camera.clone()));
        let log = Arc::new(MemoryLog::new());
        let instrument = Instrument::new(
            store.clone(),
            settings.clone(),
            Arc::new(registrar.workflows().clone()),
            log.clone(),
        )
        .with_devices(devices)
        .with_frames(frames);
        Bench {
            jobs: Some(FakeJobService::new(time)),
            submitted: Mutex::new(Vec::new()),
            clock,
            stage,
            camera,
            seen,
            glass,
            store,
            project,
            settings,
            instrument,
            log,
            stitched,
        }
    }

    /// Where the stage says it is.
    fn position(&self) -> StagePos {
        self.stage.reading().unwrap().position
    }

    /// Submits workflow `id` with `settings`.
    fn submit(&self, id: &str, settings: Json) -> JobId {
        let Json::Object(values) = settings else {
            panic!("settings are an object")
        };
        let request = Request::new(id, self.project, "test").with_settings(values as Values);
        let id = run::submit(self.jobs(), &self.instrument, request)
            .unwrap()
            .id;
        self.submitted.lock().unwrap().push(id);
        id
    }

    /// The job service.
    fn jobs(&self) -> &FakeJobService {
        self.jobs
            .as_ref()
            .expect("the job service, until the bench drops")
    }

    /// Workflow `id` with `settings`, run to its end.
    fn run(&self, id: &str, settings: Json) -> Job {
        let job = self.submit(id, settings);
        self.drive(job, |_| false)
    }

    /// A run of `id` that succeeded: its output.
    fn output(&self, id: &str, settings: Json) -> ScanOutput {
        let job = self.run(id, settings);
        assert_eq!(
            job.state,
            JobState::Succeeded,
            "{id}: {:?}\n{}",
            job.error,
            self.said()
        );
        serde_json::from_value(job.result.unwrap().output).unwrap()
    }

    /// A run of `id` that failed, before it moved the stage and keeping no dataset: why.
    fn refused(&self, id: &str, settings: Json) -> String {
        let before = self.position();
        let scans = self.scans().len();
        let job = self.run(id, settings);
        assert_eq!(job.state, JobState::Failed, "{id}: {job:?}");
        assert_eq!(self.position(), before, "{id} moved the stage");
        assert_eq!(self.scans().len(), scans, "{id} kept a dataset");
        let error = job.error.unwrap();
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{id}: {error:?}");
        error.message
    }

    /// The threads that wait on the clock while nothing happens: the camera's stream, job
    /// `id` while it runs, and the stage's motion while it moves. None of `id` once it has
    /// ended, and its end.
    fn waits(&self, id: JobId) -> (usize, Option<Job>) {
        let job = self.jobs().get(id).unwrap();
        if job.state.is_ended() {
            return (0, Some(job));
        }
        let n = self.idle_waits() + usize::from(job.state == JobState::Running);
        (n, None)
    }

    /// The threads that wait on the clock with no run going: the camera's stream, and the
    /// stage's motion while it moves.
    fn idle_waits(&self) -> usize {
        let moving = !matches!(self.stage.grbl_state(), GrblState::Idle | GrblState::Alarm);
        usize::from(self.camera.is_streaming()) + usize::from(moving)
    }

    /// Steps the clock a millisecond at a time, each step once every thread that waits on it
    /// waits, until job `id` ends: its end. `meanwhile` is asked at each step, and stops
    /// asking once it says it is done.
    fn drive(&self, id: JobId, mut meanwhile: impl FnMut(&Bench) -> bool) -> Job {
        let net = SystemClock::new();
        let mut asking = true;
        loop {
            let deadline = net.now().saturating_add(SAFETY);
            if let Some(job) = self.settle(id, &net, deadline) {
                return job;
            }
            if asking {
                asking = !meanwhile(self);
            }
            self.clock.advance(Duration::from_millis(1));
        }
    }

    /// Waits until every thread that waits on the clock while nothing happens waits, failing
    /// past the real time `deadline` on `net`; or until job `id` has ended: then its end.
    fn settle(&self, id: JobId, net: &SystemClock, deadline: MonoTime) -> Option<Job> {
        loop {
            let (n, ended) = self.waits(id);
            if ended.is_some() {
                return ended;
            }
            let waiting = self.clock.waiting();
            if waiting == n {
                return None;
            }
            assert!(
                net.now() < deadline,
                "{n} waits on the clock, not {waiting}, at {:?}",
                self.clock.now()
            );
            if waiting < n {
                // Until another waits; and at least every 5 ms of real time, to see whether
                // the job has ended, which no wait tells.
                self.clock.wait_for_waiters(n, Duration::from_millis(5));
            } else {
                std::thread::yield_now();
            }
        }
    }

    /// Steps the clock, as [`Bench::drive`] does, with no run going, until `done`.
    fn step_until(&self, what: &str, mut done: impl FnMut(&Bench) -> bool) {
        let net = SystemClock::new();
        loop {
            if done(self) {
                return;
            }
            let deadline = net.now().saturating_add(SAFETY);
            loop {
                let (n, waiting) = (self.idle_waits(), self.clock.waiting());
                if waiting >= n {
                    break;
                }
                assert!(
                    net.now() < deadline,
                    "{what}: {n} wait on the clock, not {waiting}"
                );
                self.clock.wait_for_waiters(n, Duration::from_millis(5));
            }
            self.clock.advance(Duration::from_millis(1));
        }
    }

    /// Cancels job `id` if it hasn't ended, and steps the clock until it has, by the real
    /// time `deadline` on `net`, as [`Bench::drive`] does, but never failing: whether it
    /// ended.
    fn wind_down(&self, id: JobId, net: &SystemClock, deadline: MonoTime) -> bool {
        let jobs = self.jobs();
        match jobs.get(id) {
            Ok(job) if !job.state.is_ended() => {
                let _ = jobs.cancel(id, CancelReason::requested("the test's end"));
            }
            _ => return true,
        }
        loop {
            let (n, ended) = self.waits(id);
            if ended.is_some() {
                return true;
            }
            if net.now() >= deadline {
                return false;
            }
            let waiting = self.clock.waiting();
            if waiting == n {
                self.clock.advance(Duration::from_millis(1));
            } else if waiting < n {
                self.clock.wait_for_waiters(n, Duration::from_millis(5));
            } else {
                std::thread::yield_now();
            }
        }
    }

    /// Measures the background from a field of the empty slide, as P3.04's workflow would,
    /// and keeps it; then puts the slide back.
    fn measure_background(&self) {
        let sample = self.camera.specimen();
        self.camera.set_specimen(None);
        let setup = Setup::of(&*self.camera, None).unwrap();
        *self.glass.wanted.lock().unwrap() = Some((self.clock.now(), setup));
        self.step_until("a field of glass", |b| {
            b.glass.measured.lock().unwrap().is_some()
        });
        let measured = self.glass.measured.lock().unwrap().take().unwrap();
        tetera_calibration::save(&*self.settings, &measured.unwrap()).unwrap();
        self.camera.set_specimen(sample);
    }

    /// Moves the stage to `to` with no run going, and waits until it is still there.
    fn move_to(&self, to: StagePos) {
        self.stage.move_to(to, None).unwrap();
        self.step_until("the move", |b| {
            matches!(b.stage.grbl_state(), GrblState::Idle) && b.position().distance(&to).0 < STEP
        });
    }

    /// The project's scans, the newest first.
    fn scans(&self) -> Vec<Dataset> {
        let query = Query {
            project: Some(self.project),
            kinds: vec![DatasetKind::Scan],
            ..Query::default()
        };
        self.store.list(&query).unwrap().datasets
    }

    /// The frames written into the project's scans so far.
    fn frames_written(&self) -> u64 {
        self.scans().iter().map(|d| d.frames).sum()
    }

    /// A scan: its record, spec, frames and artifacts.
    fn scan(&self, id: Id<Dataset>) -> Scanned {
        let reader = self.store.read(id).unwrap();
        Scanned {
            dataset: reader.dataset().clone(),
            spec: reader.spec().clone(),
            frames: reader.frames(0, 10_000).unwrap(),
            artifacts: reader.artifacts().unwrap(),
            log: text(&*reader, SCAN_LOG),
            record: serde_json::from_str(&text(&*reader, SCAN_JSON)).unwrap(),
        }
    }

    /// Where the stage truly was as `frame` was exposed.
    fn truth(&self, frame: &FrameEntry) -> Seen {
        let start = frame.meta.exposure_start.mono;
        let seen = self.seen.lock().unwrap();
        *(seen.iter().find(|s| s.start == start))
            .unwrap_or_else(|| panic!("frame {} wasn't seen as it came", frame.index))
    }

    /// What the log says, as one text.
    fn said(&self) -> String {
        self.log.messages().join("\n")
    }
}

impl Drop for Bench {
    /// A run still going, as when its test failed part-way, is cancelled and stepped to its
    /// end, so that it puts the stage back and its thread ends: the job service waits for
    /// its threads as it drops, and a run waiting on a clock that nobody steps would never
    /// end. One that won't end within [`WIND_DOWN`] is left, with the service, so that the
    /// test fails rather than hangs.
    fn drop(&mut self) {
        let ids = match self.submitted.lock() {
            Ok(ids) => ids.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let net = SystemClock::new();
        let deadline = net.now().saturating_add(WIND_DOWN);
        // Each run wound down, even after one that won't end.
        let mut ended = true;
        for id in ids {
            ended &= self.wind_down(id, &net, deadline);
        }
        if !ended {
            std::mem::forget(self.jobs.take());
        }
    }
}

/// A frame's place, as a test reads it: its site's index, column and row, and its plane's
/// index and offset, µm.
type PlaceSaid = (u32, Option<u32>, Option<u32>, Option<(u32, f64)>);

/// A scan, read back.
struct Scanned {
    dataset: Dataset,
    spec: DatasetSpec,
    frames: Vec<FrameEntry>,
    artifacts: Vec<Artifact>,
    log: String,
    record: ScanRecord,
}

impl Scanned {
    /// Its artifacts' names.
    fn names(&self) -> Vec<&str> {
        self.artifacts.iter().map(|a| a.name.as_str()).collect()
    }

    /// Each frame's site, by its index, column and row, and its plane's index and offset.
    fn places(&self) -> Vec<PlaceSaid> {
        (self.frames.iter())
            .map(|f| {
                let site = f.record.place.site.expect("a scan's frame has its site");
                let plane = (f.record.place.plane).map(|p| (p.index, p.offset.um()));
                (site.index, site.column, site.row, plane)
            })
            .collect()
    }
}

/// The text of `reader`'s artifact `name`.
fn text(reader: &dyn tetera_ext_api::data::DatasetReader, name: &str) -> String {
    let artifacts = reader.artifacts().unwrap();
    let artifact = (artifacts.iter().find(|a| a.name == name))
        .unwrap_or_else(|| panic!("no {name} among {artifacts:?}"));
    String::from_utf8(reader.artifact_bytes(artifact.id).unwrap()).unwrap()
}

/// Autofocus, the scans and, as `stitch` says, the tests' `stitch`, installed as the server
/// installs them, the scans naming the calibration sets of `settings`.
fn installed(
    settings: &Arc<MemorySettings>,
    clock: &Arc<dyn Clock>,
    stitch: Stitch,
    given: &Arc<Mutex<Vec<Option<String>>>>,
) -> Registrar {
    let mut registrar = Registrar::new();
    let version = tetera_ext_api::version::version();
    let about = About::new(tetera_wf_autofocus::EXTENSION, "Autofocus", version.clone());
    registrar
        .install(&extension::from_fn(about, tetera_wf_autofocus::register))
        .unwrap();
    // No set is kept, so none is ever read from the folder, which needn't be.
    let folder = std::env::temp_dir().join("tetera-wf-scan-bench-sets");
    let sets = tetera_store::calibration::open(&folder, settings.clone(), clock.clone()).unwrap();
    let about = About::new(tetera_wf_scan::EXTENSION, "Scans", version.clone());
    registrar
        .install(&extension::from_fn(
            about,
            tetera_wf_scan::register_with(sets),
        ))
        .unwrap();
    if stitch != Stitch::Absent {
        let given = given.clone();
        let register = move |r: &mut Registrar| {
            let settings = Settings::typed::<StitchSettings>(1)?;
            let descriptor = WorkflowDescriptor::new(
                STITCH,
                "Stitch",
                Category::Scan,
                settings.schema().clone(),
            )
            .blurb("Stands in for P4.04's stitching: says what it was given");
            r.workflow(Arc::new(FakeStitch {
                descriptor,
                settings,
                fails: stitch == Stitch::Fails,
                given: given.clone(),
            }))
        };
        let about = About::new("tests.stitch", "The tests' stitch", version);
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
    }
    registrar
}

/// The camera–stage mapping the simulator's truth is, P3.08's: how far the stage moves, µm as
/// it reads, for the image to move a pixel rightwards (its first column) and down (its
/// second), for the camera as it is set.
fn mapping(camera: &VirtualCamera, stage: &VirtualStage) -> CameraStageMapping {
    let pixel = camera.truth().unwrap().view.pixel;
    let m = camera.conditions().mount.matrix();
    let axes = &stage.config().axes;
    let along = |r: usize| if axes[r].reversed { -1.0 } else { 1.0 };
    let image_to_stage = [0, 1].map(|r| [0, 1].map(|c| -pixel * along(r) * m[r][c]));
    CameraStageMapping {
        setup: Setup::of(camera, None).unwrap(),
        made: UtcTime::UNIX_EPOCH,
        image_to_stage,
        step_um: STEP,
        geometry: Geometry::of(&image_to_stage),
        residual: 0.0,
        axes: Vec::new(),
        moves: Vec::new(),
    }
}

/// The camera's sink: where the stage truly was as each frame was exposed, reckoned from the
/// frame's own timing and the stage's plan; the background from a frame of glass, where one
/// is wanted; then the frame on to the preview's frames.
fn recorder(
    stage: &Arc<VirtualStage>,
    frames: &Arc<FakeFrames>,
    seen: &Arc<Mutex<Vec<Seen>>>,
    glass: &Arc<Glass>,
) -> Arc<dyn FrameSink> {
    let (stage, frames, seen, glass) = (stage.clone(), frames.clone(), seen.clone(), glass.clone());
    Arc::new(move |frame: Frame| {
        let meta = frame.meta();
        let rows = frame.layout().height;
        // The middle row's exposure, the middle of it, from the first row's start.
        let line = meta.line_time.unwrap_or_default().as_secs_f64();
        let middle = line * f64::from(rows - 1) / 2.0 + meta.exposure.as_secs_f64() / 2.0;
        let t: MonoTime =
            (meta.exposure_start.mono).saturating_add(Duration::from_secs_f64(middle));
        let truth = stage.truth_at(t);
        seen.lock().unwrap().push(Seen {
            start: meta.exposure_start.mono,
            reported: truth.reported,
            carriage: truth.position,
        });
        glass.see(&frame);
        frames.push(frame);
    })
}

/// The simulated stage as it is made, idle at the origin with z at `z`, µm: on one of its
/// whole steps, as it would snap it to one.
fn starting(z: f64) -> VirtualStageConfig {
    assert_eq!((z / STEP).fract(), 0.0, "{z} µm isn't on a whole step");
    VirtualStageConfig {
        start: StagePos {
            x: Um(0.0),
            y: Um(0.0),
            z: Um(z),
        },
        starts_in_alarm: false,
        ..VirtualStageConfig::default()
    }
}

/// The same stage with `play` µm of play on each axis.
fn with_play(play: f64) -> VirtualStageConfig {
    let mut config = starting(0.0);
    for axis in &mut config.axes {
        axis.play_um = play;
    }
    config
}

/// A smaller camera, of the same sites and optics, for the tests whose point isn't the
/// defaults: a sixth of the pixels to draw.
fn small() -> SimCameraSettings {
    SimCameraSettings {
        width: 640,
        height: 480,
        ..SimCameraSettings::default()
    }
}

/// A piece of the simulator's section, seed 7: `radii` µm about `centre`.
fn piece(centre: [f64; 2], radii: [f64; 2]) -> Arc<dyn Specimen> {
    let config = TissueConfig {
        pieces: vec![Piece { centre, radii }],
        ..TissueConfig::default()
    };
    Arc::new(Tissue::with(config, &Options::cpu()).unwrap())
}

/// Asserts that `a` and `b` are within `within` µm on each axis.
fn near(a: StagePos, b: StagePos, within: f64, said: &str) {
    let off = [a.x - b.x, a.y - b.y, a.z - b.z].map(|d| d.um());
    assert!(
        off.iter().all(|d| d.abs() <= within),
        "{said}: {a:?} and {b:?}, {off:?} apart"
    );
}

#[test]
fn a_snake_on_the_defaults_takes_a_smart_stack_at_each_site_keeps_one_scan_and_goes_back() {
    let bench = Bench::new(Rigging {
        camera: SimCameraSettings::default(),
        stitch: Stitch::Runs,
        ..Rigging::default()
    });
    let start = bench.position();
    let output = bench.output(SNAKE, json!({}));
    let said = bench.said();
    // 3 × 2 on the defaults, the plane in focus kept at each.
    assert_eq!((output.sites, output.images), (6, 6), "{output:?}\n{said}");
    assert_eq!(
        (output.glass, output.failures),
        (0, 0),
        "{output:?}\n{said}"
    );
    assert_eq!(output.ended, Some(tetera_wf_scan::plan::End::AllVisited));
    near(bench.position(), start, STEP, "back where it began");

    let id = output.dataset.expect("the scan's dataset");
    let scan = bench.scan(id);
    assert_eq!(scan.dataset.kind, DatasetKind::Scan);
    assert_eq!(scan.dataset.state, DatasetState::Complete);
    assert_eq!((scan.dataset.frames, scan.dataset.planned), (6, Some(6)));
    assert_eq!(scan.dataset.workflow.as_deref(), Some(SNAKE));
    assert!(
        scan.dataset.name.starts_with("Snake scan "),
        "{}",
        scan.dataset.name
    );
    let pixel = scan.dataset.pixel_size.unwrap().um();
    assert!((pixel - 0.24).abs() < 1e-3, "{pixel}");
    assert!(scan.spec.camera_to_stage.is_some());
    assert_eq!(scan.spec.metadata["calibration"], Json::Null);
    assert_eq!(scan.spec.metadata["settings"]["columns"], 3);
    // The sites in the snake's order, each a stack of one plane, in focus.
    let places = scan.places();
    let order = [(0, 0), (1, 0), (2, 0), (2, 1), (1, 1), (0, 1)];
    for (i, (place, (column, row))) in places.iter().zip(order).enumerate() {
        assert_eq!(place.0, i as u32);
        assert_eq!((place.1, place.2), (Some(column), Some(row)), "{places:?}");
        let (index, offset) = place.3.expect("a smart stack's plane");
        assert_eq!(index, 0);
        assert!(offset.abs() < 1e-9, "{places:?}");
    }
    assert!(
        scan.record.visits.iter().all(|v| v.imaged && v.focused),
        "{:?}",
        scan.record.visits
    );
    // Its log, record, previews and thumbnail.
    let names = scan.names();
    for name in [
        SCAN_LOG,
        SCAN_JSON,
        "thumbnail.jpg",
        "preview-00000.jpg",
        "preview-00005.jpg",
    ] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    assert_eq!(
        scan.log.lines().filter(|l| l.contains("  Site ")).count(),
        6,
        "{}",
        scan.log
    );
    assert!(scan.log.contains("every site was visited"), "{}", scan.log);
    assert!(
        scan.log.contains("The stage is back where the scan began"),
        "{}",
        scan.log
    );
    assert_eq!(scan.record.workflow, SNAKE);
    assert_eq!(scan.record.counts.images, 6);
    // Stitched in the same job, given the scan.
    assert_eq!(*bench.stitched.lock().unwrap(), vec![Some(id.to_string())]);
    assert!(
        matches!(output.stitching, Stitching::Stitched { .. }),
        "{output:?}"
    );
}

#[test]
fn a_raster_runs_each_row_the_same_way_and_a_list_names_each_frame_for_its_place() {
    let bench = Bench::new(Rigging::default());
    let raster = bench.output(
        RASTER,
        json!({"columns": 2, "rows": 2, "at_each_site": "capture"}),
    );
    let scan = bench.scan(raster.dataset.unwrap());
    let sites: Vec<_> = scan.places().iter().map(|p| (p.1, p.2, p.3)).collect();
    assert_eq!(
        sites,
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(c, r)| (Some(c), Some(r), None)),
        "one capture at each, each row left to right"
    );
    // No `stitch` is registered: skipped, and said.
    assert!(
        matches!(raster.stitching, Stitching::Skipped { .. }),
        "{raster:?}"
    );
    assert!(
        bench.said().contains("no `stitch` workflow is registered"),
        "{}",
        bench.said()
    );

    let places = json!([
        {"name": "Well A1", "x_um": 0.0, "y_um": 0.0},
        {"name": "Well A2", "x_um": 300.0, "y_um": -200.0},
        {"name": "Well B1", "x_um": -250.0, "y_um": 150.0},
    ]);
    let settings = json!({"places": places, "at_each_site": "capture", "name": "Wells"});
    let list = bench.output(POSITIONS, settings);
    let scan = bench.scan(list.dataset.unwrap());
    assert_eq!(scan.dataset.name, "Wells");
    let named: Vec<_> = (scan.frames.iter())
        .map(|f| f.record.name.clone().unwrap())
        .collect();
    assert_eq!(named, ["Well A1", "Well A2", "Well B1"]);
    for (frame, place) in scan.frames.iter().zip(places.as_array().unwrap()) {
        let at = frame.record.stage.unwrap();
        let (x, y) = (
            place["x_um"].as_f64().unwrap(),
            place["y_um"].as_f64().unwrap(),
        );
        assert!(
            (at.x.um() - x).abs() <= STEP && (at.y.um() - y).abs() <= STEP,
            "{at:?}"
        );
    }
    let sites = scan
        .record
        .sites
        .expect("a list's sites are known before the first");
    assert_eq!(sites[1].name.as_deref(), Some("Well A2"));
}

#[test]
fn every_site_is_reached_from_below_and_each_frame_is_where_it_was_recorded() {
    let play = 6.0;
    let bench = Bench::new(Rigging {
        stage: with_play(play),
        ..Rigging::default()
    });
    let settings = json!({"columns": 3, "rows": 2, "at_each_site": "capture"});
    let output = bench.output(SNAKE, settings);
    let scan = bench.scan(output.dataset.unwrap());
    assert_eq!(scan.frames.len(), 6);
    for frame in &scan.frames {
        let recorded = frame.record.stage.unwrap();
        let truth = bench.truth(frame);
        // The stage still where it was recorded, as the frame was exposed...
        near(
            truth.reported,
            recorded,
            1e-6,
            "where the stage said it was",
        );
        // ...and its play taken up from below on every axis: the carriage half its play
        // short of where its motors are.
        let lag = StagePos {
            x: recorded.x - Um(play / 2.0),
            y: recorded.y - Um(play / 2.0),
            z: recorded.z - Um(play / 2.0),
        };
        near(
            truth.carriage,
            lag,
            0.05,
            "the carriage, taken up from below",
        );
    }
}

#[test]
fn the_histo_scan_passes_glass_by_and_images_the_tissue_and_is_refused_on_glass() {
    let radii = [300.0, 220.0];
    let bench = Bench::new(Rigging {
        specimen: Some(piece([0.0, 0.0], radii)),
        ..Rigging::default()
    });
    bench.measure_background();
    let output = bench.output(
        HISTO,
        json!({"at_each_site": "capture", "range_um": 1_500.0}),
    );
    let said = bench.said();
    assert!(output.images > 0 && output.glass > 0, "{output:?}\n{said}");
    assert_eq!(
        output.ended,
        Some(tetera_wf_scan::plan::End::Surrounded),
        "{said}"
    );
    let scan = bench.scan(output.dataset.unwrap());
    assert_eq!(scan.dataset.frames, output.images);
    assert_eq!(scan.dataset.planned, None, "the spiral finds its own sites");
    // A field wholly off the piece is glass, passed by; one wholly on it is imaged. A field
    // reaches from its middle to its corners.
    let pixel = bench.camera.truth().unwrap().view.pixel;
    let setup = Setup::of(&*bench.camera, None).unwrap();
    let (w, h) = (
        f64::from(setup.width) * pixel / 2.0,
        f64::from(setup.height) * pixel / 2.0,
    );
    let reach = (w * w + h * h).sqrt();
    let within = |x: f64, y: f64, grow: f64| {
        let (a, b) = (radii[0] + grow, radii[1] + grow);
        (x / a).powi(2) + (y / b).powi(2) <= 1.0
    };
    for visit in &scan.record.visits {
        let (x, y) = (visit.site.at.x, visit.site.at.y);
        // The piece's edge wanders by noise: a margin of 40 µm for it.
        if !within(x, y, reach + 40.0) {
            assert!(!visit.imaged, "imaged off the tissue: {visit:?}\n{said}");
        }
        if within(x, y, -(reach + 40.0)) {
            assert!(visit.imaged, "passed by on the tissue: {visit:?}\n{said}");
        }
    }
    assert!(scan.log.contains("glass, passed by"), "{}", scan.log);

    // From glass, it is refused before it moves.
    bench.move_to(StagePos {
        x: Um(1_500.0),
        y: Um(0.0),
        z: Um(0.0),
    });
    let why = bench.refused(HISTO, json!({"at_each_site": "capture"}));
    assert!(why.contains("move to the sample first"), "{why}");
}

#[test]
fn a_scan_is_refused_before_it_moves_without_a_mapping_and_the_histo_scan_without_a_background() {
    let unmapped = Bench::new(Rigging {
        mapped: false,
        ..Rigging::default()
    });
    for id in [SNAKE, RASTER, HISTO] {
        let why = unmapped.refused(id, json!({}));
        assert!(
            why.contains("map the camera to the stage first"),
            "{id}: {why}"
        );
    }
    let places = json!({"places": [{"name": "A", "x_um": 0.0, "y_um": 0.0}]});
    let why = unmapped.refused(POSITIONS, places);
    assert!(why.contains("map the camera to the stage first"), "{why}");
    let mapped = Bench::new(Rigging::default());
    let why = mapped.refused(HISTO, json!({}));
    assert!(why.contains("measure the background first"), "{why}");
}

#[test]
fn a_cancelled_scan_keeps_what_it_took_incomplete_and_the_stage_goes_back() {
    let bench = Bench::new(Rigging {
        stage: with_play(4.0),
        ..Rigging::default()
    });
    let start = bench.position();
    // Checkpoint D's 4 × 3 snake, cancelled after a few fields.
    let settings = json!({"columns": 4, "rows": 3, "at_each_site": "capture"});
    let job = bench.submit(SNAKE, settings);
    // Cancelled on its way to its fourth site, after three were taken: none is taken there.
    let ended = bench.drive(job, |b| {
        let moving = !matches!(b.stage.grbl_state(), GrblState::Idle | GrblState::Alarm);
        if b.frames_written() < 3 || !moving {
            return false;
        }
        b.jobs()
            .cancel(job, CancelReason::requested("the test"))
            .unwrap();
        true
    });
    assert_eq!(
        ended.state,
        JobState::Cancelled,
        "{ended:?}\n{}",
        bench.said()
    );
    let error = ended.error.unwrap();
    assert!(error.message.contains("kept incomplete"), "{error:?}");
    near(bench.position(), start, STEP, "back where it began");
    let scans = bench.scans();
    assert_eq!(scans.len(), 1);
    let scan = bench.scan(scans[0].id);
    assert_eq!(scan.dataset.state, DatasetState::Incomplete);
    assert_eq!(scan.dataset.frames, 3, "{:?}", scan.dataset);
    assert_eq!(scan.dataset.planned, Some(12));
    assert_eq!(scan.record.counts.images, scan.dataset.frames);
    assert_eq!(
        scan.record.result,
        tetera_wf_scan::record::Ending::Cancelled
    );
    assert!(scan.log.contains("was cancelled"), "{}", scan.log);
    assert!(scan.log.contains("The stage is back"), "{}", scan.log);

    // Cancelled before its first frame, it keeps no dataset.
    let job = bench.submit(SNAKE, json!({"at_each_site": "capture"}));
    let ended = bench.drive(job, |b| {
        b.jobs()
            .cancel(job, CancelReason::requested("the test"))
            .unwrap();
        true
    });
    assert_eq!(ended.state, JobState::Cancelled, "{ended:?}");
    assert_eq!(bench.scans().len(), 1, "no second scan");
    near(bench.position(), start, STEP, "back where it began");
}

#[test]
fn a_scan_that_fails_keeps_what_it_took_and_goes_back_to_where_it_began() {
    let bench = Bench::new(Rigging::default());
    let start = bench.position();
    let settings = json!({"columns": 3, "rows": 1, "at_each_site": "capture"});
    let job = bench.submit(SNAKE, settings);
    // The camera stalls as the stage moves to the second site, so no frame comes there.
    let ended = bench.drive(job, |b| {
        let moving = !matches!(b.stage.grbl_state(), GrblState::Idle | GrblState::Alarm);
        if b.frames_written() < 1 || !moving {
            return false;
        }
        b.camera.inject(CameraFault::Stall);
        true
    });
    assert_eq!(ended.state, JobState::Failed, "{ended:?}\n{}", bench.said());
    let error = ended.error.unwrap();
    assert_eq!(error.kind, ErrorKind::Timeout, "{error:?}");
    assert!(error.message.contains("kept incomplete"), "{error:?}");
    near(bench.position(), start, STEP, "back where it began");
    let scans = bench.scans();
    assert_eq!(scans.len(), 1);
    let scan = bench.scan(scans[0].id);
    assert_eq!(scan.dataset.state, DatasetState::Incomplete);
    assert_eq!(scan.dataset.frames, 1, "{:?}", scan.dataset);
    assert_eq!(scan.record.result, tetera_wf_scan::record::Ending::Failed);
    assert!(scan.log.contains("The scan failed"), "{}", scan.log);
    assert!(scan.log.contains("The stage is back"), "{}", scan.log);
}

#[test]
fn a_stage_moved_as_a_frame_is_taken_fails_the_scan_rather_than_keep_the_frame_there() {
    let bench = Bench::new(Rigging::default());
    let start = bench.position();
    let settings = json!({"columns": 2, "rows": 1, "at_each_site": "capture"});
    let job = bench.submit(SNAKE, settings);
    // The camera stalls on the way to the second site. Once the stage is still there, it is
    // moved 50 µm aside, as by a hand on the stage, and the camera goes on: the frame comes
    // with the stage where it wasn't still.
    let mut step = 0;
    let mut there = None;
    let ended = bench.drive(job, |b| {
        let idle = matches!(b.stage.grbl_state(), GrblState::Idle);
        let at = b.position();
        match step {
            0 if b.frames_written() >= 1 && !idle => {
                b.camera.inject(CameraFault::Stall);
                step = 1;
            }
            // Still at the site, not at the point below it: level with the start in y and z.
            1 if idle
                && at.distance(&start).0 > 5.0
                && (at.y - start.y).um().abs() < 0.5
                && (at.z - start.z).um().abs() < 0.5 =>
            {
                let aside = StagePos {
                    x: at.x + Um(50.0),
                    ..at
                };
                b.stage.move_to(aside, None).unwrap();
                there = Some(at);
                step = 2;
            }
            2 if idle && there.is_some_and(|t| at.distance(&t).0 > 40.0) => {
                b.camera.inject(CameraFault::Resume);
                step = 3;
            }
            _ => {}
        }
        step == 3
    });
    assert_eq!(ended.state, JobState::Failed, "{ended:?}\n{}", bench.said());
    let error = ended.error.unwrap();
    assert_eq!(error.kind, ErrorKind::Hardware, "{error:?}");
    assert!(error.message.contains("the stage moved from"), "{error:?}");
    assert!(
        error.message.contains("isn't kept where it wasn't taken"),
        "{error:?}"
    );
    near(bench.position(), start, STEP, "back where it began");
    let scan = bench.scan(bench.scans()[0].id);
    assert_eq!(scan.dataset.frames, 1, "the second site's frame isn't kept");
    assert_eq!(scan.dataset.state, DatasetState::Incomplete);
}

#[test]
fn a_halt_stops_a_scan_and_leaves_the_stage_where_it_stopped() {
    let bench = Bench::new(Rigging::default());
    let start = bench.position();
    let settings = json!({"columns": 3, "rows": 1, "at_each_site": "capture"});
    let job = bench.submit(SNAKE, settings);
    let mut halted = None;
    let ended = bench.drive(job, |b| {
        // Halted as it moves to its second site, once it has left the first.
        let moving = !matches!(b.stage.grbl_state(), GrblState::Idle | GrblState::Alarm);
        if b.frames_written() < 1 || !moving || b.position().distance(&start).0 < 5.0 {
            return false;
        }
        b.stage.halt().unwrap();
        halted = Some(b.clock.now());
        true
    });
    assert!(halted.is_some());
    assert_eq!(ended.state, JobState::Failed, "{ended:?}\n{}", bench.said());
    let error = ended.error.unwrap();
    assert_eq!(error.kind, ErrorKind::Hardware, "{error:?}");
    assert!(error.message.contains("short of its target"), "{error:?}");
    let left = bench.position();
    assert!(
        left.distance(&start).0 > 1.0,
        "left where it stopped, not put back: {left:?}"
    );
    let scans = bench.scans();
    assert_eq!(scans.len(), 1);
    assert_eq!(scans[0].state, DatasetState::Incomplete);
    let scan = bench.scan(scans[0].id);
    assert!(
        scan.log.contains("isn't back where the scan began"),
        "{}",
        scan.log
    );
}

#[test]
fn the_stitch_runs_by_its_id_is_skipped_without_one_and_failing_keeps_the_scan() {
    let settings = json!({"columns": 2, "rows": 1, "at_each_site": "capture"});
    let failing = Bench::new(Rigging {
        stitch: Stitch::Fails,
        ..Rigging::default()
    });
    let output = failing.output(SNAKE, settings.clone());
    assert!(
        matches!(output.stitching, Stitching::Failed { .. }),
        "{output:?}"
    );
    let scan = failing.scan(output.dataset.unwrap());
    assert_eq!(scan.dataset.state, DatasetState::Complete);
    assert!(
        failing.said().contains("stitching failed"),
        "{}",
        failing.said()
    );
    assert_eq!(failing.stitched.lock().unwrap().len(), 1);

    let asked_not = Bench::new(Rigging {
        stitch: Stitch::Runs,
        ..Rigging::default()
    });
    let mut settings = settings;
    settings["stitch_automatically"] = json!(false);
    let output = asked_not.output(SNAKE, settings);
    assert_eq!(output.stitching, Stitching::NotAsked);
    assert!(asked_not.stitched.lock().unwrap().is_empty());
}

#[test]
fn autofocus_at_each_site_focuses_then_takes_one_capture() {
    let bench = Bench::new(Rigging {
        stage: starting(12.5),
        ..Rigging::default()
    });
    let settings = json!({"columns": 2, "rows": 1, "at_each_site": "autofocus"});
    let output = bench.output(SNAKE, settings);
    assert_eq!(
        (output.sites, output.images, output.failures),
        (2, 2, 0),
        "{output:?}"
    );
    let scan = bench.scan(output.dataset.unwrap());
    assert!(
        scan.places().iter().all(|p| p.3.is_none()),
        "one capture, no planes"
    );
    for (visit, frame) in scan.record.visits.iter().zip(&scan.frames) {
        assert!(visit.focused, "{visit:?}");
        let z = frame.record.stage.unwrap().z.um();
        assert!(z.abs() < 3.0, "in focus near 0 µm, not {z}");
    }
}

#[test]
fn on_an_empty_slide_a_failed_autofocus_still_takes_its_image_and_a_stack_keeps_its_planes() {
    // Autofocus then a capture: autofocus finds nothing, and the capture is taken all the
    // same, where autofocus left the stage, and said.
    let bench = Bench::new(Rigging::default());
    bench.camera.set_specimen(None);
    let settings = json!({"columns": 2, "rows": 1, "at_each_site": "autofocus"});
    let output = bench.output(SNAKE, settings);
    assert_eq!(
        (output.sites, output.images, output.failures),
        (2, 2, 2),
        "{output:?}"
    );
    let scan = bench.scan(output.dataset.unwrap());
    assert!(
        (scan.record.visits.iter()).all(|v| v.imaged && !v.focused),
        "{:?}",
        scan.record.visits
    );
    assert_eq!(
        scan.log.matches("autofocus failed").count(),
        2,
        "{}",
        scan.log
    );

    // A smart stack that finds no focus keeps its planes about the sharpest, as a scan
    // keeps them, and counts a failure. With no specimen, the sharpest is the plane whose
    // frame's noise measured highest, so it depends on which frames the stream gave the
    // stack: it can be any of the planes the stack held. The stack keeps it and one plane
    // each side, or one side alone where it was the lowest or the highest held.
    let here = bench.position().z.um();
    let stack = Scan {
        stack_planes: 3,
        ..Scan::default()
    }
    .stack();
    let settings = json!({"columns": 1, "rows": 1, "stack_planes": stack.planes});
    let output = bench.output(SNAKE, settings);
    assert_eq!((output.sites, output.failures), (1, 1), "{output:?}");
    let id = output.dataset.unwrap();
    let scan = bench.scan(id);
    assert_eq!(scan.dataset.state, DatasetState::Complete);
    let shape = scan.spec.shape.expect("a scan's frames have their shape");
    let reader = bench.store.read(id).unwrap();
    let planes: Vec<Kept> = (scan.frames.iter())
        .map(|f| {
            let plane = f.record.place.plane.expect("a stack's frame has its plane");
            let pixels = Packed::new(&shape, reader.pixels(f.index).unwrap()).unwrap();
            Kept {
                z: f.record.stage.unwrap().z.um(),
                index: plane.index,
                offset: plane.offset.um(),
                sharpness: sharpness(&pixels, stack.measure).unwrap(),
            }
        })
        .collect();
    // The plane at the centre is the sharpest of those kept, measured again from the pixels
    // stored as the stack measured them, to within the sums' rounding.
    let centre = (planes.iter())
        .find(|p| p.offset.abs() < 1e-9)
        .unwrap_or_else(|| panic!("no plane kept at the centre: {planes:?}"));
    assert!(
        (planes.iter()).all(|p| p.sharpness <= centre.sharpness * (1.0 + 1e-9)),
        "the plane at the centre, at {} µm, the sharpest of those kept: {planes:?}",
        centre.z
    );
    for (index, p) in planes.iter().enumerate() {
        assert_eq!(p.index, index as u32, "the planes in order: {planes:?}");
        assert!(
            (p.z - centre.z - p.offset).abs() < 1e-6,
            "each plane's offset its z from the centre's: {planes:?}"
        );
    }
    // And the planes kept are those about it, of those the stack held.
    let climbed = Climbed::of(here, &stack);
    let kept: Vec<usize> = planes.iter().map(|p| climbed.number(p.z)).collect();
    assert_eq!(
        kept,
        climbed.about(climbed.number(centre.z)),
        "the planes kept, by their number in the climb, about the sharpest at {} µm, of those \
         held, {:?}: {planes:?}\n{}",
        centre.z,
        climbed.held,
        scan.log
    );
    assert_eq!(output.images, kept.len() as u64, "{output:?}");
    let said = format!(
        "no focus found, {} images kept about the sharpest",
        kept.len()
    );
    assert!(scan.log.contains(&said), "{said:?} in\n{}", scan.log);
}

/// A plane a smart stack kept, as its scan stored it.
#[derive(Debug)]
struct Kept {
    /// Where the stage said it was, µm.
    z: f64,
    /// Its index in the stack.
    index: u32,
    /// Its offset from the stack's centre, µm.
    offset: f64,
    /// Its frame's sharpness, by the stack's measure.
    sharpness: f64,
}

/// P3.03's smart stack as it climbs from where a site's stage stood, when it finds no
/// focus (`tetera_wf_autofocus::smart`). Its one attempt takes `window + MAX_EXTRA` planes
/// a step apart, upwards from `START_BELOW` steps below its window's middle, and ends holding
/// the latest `window` of them with the planes below them it might keep.
struct Climbed {
    /// The first plane's z, µm.
    from: f64,
    /// The step between planes, µm.
    step: f64,
    /// The planes it holds as it ends, by their number in the climb, from 0.
    held: Range<usize>,
    /// How many planes it keeps each side of the sharpest.
    side: usize,
}

impl Climbed {
    /// The climb `settings` make from `here`, µm.
    fn of(here: f64, settings: &SmartStackSettings) -> Climbed {
        let counts = Counts::new(settings.window, settings.planes);
        let (window, side) = (counts.window, counts.each_side());
        let middle = START_BELOW as f64 + (window - 1) as f64 / 2.0;
        let taken = window + MAX_EXTRA;
        Climbed {
            from: here - middle * settings.step_um,
            step: settings.step_um,
            held: (taken - window - side)..taken,
            side,
        }
    }

    /// The number of the plane at `z`, µm, in the climb, from 0: the stage ends each move
    /// within its own step of the plane, far less than half the climb's.
    fn number(&self, z: f64) -> usize {
        let k = ((z - self.from) / self.step).round();
        assert!(k >= 0.0, "{z} µm is below the climb, from {} µm", self.from);
        k as usize
    }

    /// The planes kept about the sharpest, numbered `sharpest`: it and those within `side`
    /// of it, of those held.
    fn about(&self, sharpest: usize) -> Vec<usize> {
        assert!(
            self.held.contains(&sharpest),
            "the sharpest, plane {sharpest}, isn't among those held, {:?}",
            self.held
        );
        let lowest = sharpest.saturating_sub(self.side).max(self.held.start);
        let highest = (sharpest + self.side).min(self.held.end - 1);
        (lowest..=highest).collect()
    }
}

#[test]
fn a_smart_stack_at_each_site_keeps_its_planes_about_the_focus() {
    let bench = Bench::new(Rigging::default());
    let settings = json!({"columns": 2, "rows": 1, "stack_planes": 3, "stack_window": 5});
    let output = bench.output(SNAKE, settings);
    assert_eq!(
        (output.sites, output.images),
        (2, 6),
        "{output:?}\n{}",
        bench.said()
    );
    let scan = bench.scan(output.dataset.unwrap());
    assert_eq!(scan.dataset.planned, Some(6));
    let planes: Vec<_> = scan.places().iter().map(|p| (p.0, p.3.unwrap())).collect();
    for (site, chunk) in planes.chunks(3).enumerate() {
        let got: Vec<_> = chunk
            .iter()
            .map(|(s, (i, o))| (*s, *i, o.round()))
            .collect();
        let site = site as u32;
        assert_eq!(
            got,
            [(site, 0, -2.0), (site, 1, 0.0), (site, 2, 2.0)],
            "{planes:?}"
        );
    }
    // Each plane recorded where the stage stood as it was taken, and the offsets are the
    // planes' own z about the one in focus.
    for frame in &scan.frames {
        let recorded = frame.record.stage.unwrap();
        let seen = bench.truth(frame);
        near(
            seen.reported,
            recorded,
            0.05,
            "recorded where the stage stood",
        );
        near(
            seen.carriage,
            recorded,
            0.05,
            "and where its carriage was, with no play",
        );
    }
    for chunk in scan.frames.chunks(3) {
        let centre = chunk[1].record.stage.unwrap().z.um();
        for frame in chunk {
            let z = frame.record.stage.unwrap().z.um();
            let offset = frame.record.place.plane.unwrap().offset.um();
            assert!((z - centre - offset).abs() < 1e-6, "{z} {centre} {offset}");
        }
    }
}
