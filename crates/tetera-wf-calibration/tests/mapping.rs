//! `camera_stage_mapping` on an instrument of the tests' own, in process: the simulator's
//! camera on its stage, on a `ManualClock` that moves on whenever the run waits on it, the
//! workflow installed as the server installs it. What the mapping should find is P3.08's
//! truth: the image's pixel on the slide, the mount's turn and mirror, and the stage's axes
//! that run the other way. Each test waits for its job to end, never for a time, and asserts
//! no time taken.

use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_calibration::mapping::{CameraStageMapping, Geometry, LeftOut, Mapping};
use tetera_ext_api::core::frame::{FramePool, HostAllocator};
use tetera_ext_api::core::{
    Cancel, Clock, ErrorKind, Frame, Id, ManualClock, Result, StagePos, SystemClock, Um, UtcTime,
};
use tetera_ext_api::data::{MemoryStore, Project, Store};
use tetera_ext_api::hal::camera::{
    Camera, CameraCapabilities, CameraConfig, CameraEvent, Feature, FrameSink,
};
use tetera_ext_api::hal::stage::{
    Backlash, Stage, StageCapabilities, StageEvent, StageReading, StageState, Velocity,
};
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{CancelReason, Job, JobResult, JobService, JobState};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{MemorySettings, Values};
use tetera_ext_api::workflow::fake::MemoryLog;
use tetera_ext_api::workflow::{Device, Devices, Instrument, Request, Workflow, Workflows, run};
use tetera_ext_api::{About, Registrar, extension};
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_sample::{GlassConfig, SpecimenConfig};
use tetera_sim_stage::{VirtualStage, VirtualStageConfig};
use tetera_wf_calibration::EXTENSION;
use tetera_wf_calibration::mapping::{ID, LEAST_KEPT, MOVES, RUNS};

/// How long a run may take in the host's time before its test fails: a safety net, not a
/// measure, for a machine that builds while it tests.
const SAFETY: Duration = Duration::from_secs(600);

/// How long the clock's driver waits, in the host's time, for something to wait on the clock
/// before it looks at the job again.
const SLICE: Duration = Duration::from_millis(20);

/// How far the clock moves on each time something waits on it.
const TICK: Duration = Duration::from_millis(1);

/// When the tests' clock starts: 2026-12-28T21:24:05.5Z.
const ORIGIN: i64 = 1_798_493_045_500_000_000;

/// The run's moves on each axis.
const ON_AXIS: u32 = RUNS * MOVES as u32;

fn clock() -> ManualClock {
    ManualClock::new(UtcTime::from_unix_nanos(ORIGIN))
}

/// `json`, an object, as settings.
fn values(json: Value) -> Values {
    match json {
        Value::Object(values) => values,
        other => panic!("settings are an object, not {other}"),
    }
}

/// The simulator on a clock: its camera on its stage.
struct Sim {
    camera: Arc<VirtualCamera>,
    stage: Arc<VirtualStage>,
}

impl Sim {
    /// The camera as `settings` make it, on the stage as `config` makes it, on `clock`.
    fn new(clock: &ManualClock, settings: &SimCameraSettings, config: VirtualStageConfig) -> Sim {
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let stage = Arc::new(VirtualStage::new(shared.clone(), config).unwrap());
        let camera = VirtualCamera::new(shared, Rig::stage(stage.clone()), settings).unwrap();
        Sim {
            camera: Arc::new(camera),
            stage,
        }
    }

    /// What the mapping should find, P3.08's truth: how far the stage moves, µm as it reads,
    /// for the image to move a pixel rightwards (its first column) and down (its second).
    fn truth(&self) -> [[f64; 2]; 2] {
        let pixel = self.camera.truth().unwrap().view.pixel;
        let m = self.camera.conditions().mount.matrix();
        let axes = &self.stage.config().axes;
        let along = |r: usize| if axes[r].reversed { -1.0 } else { 1.0 };
        [0, 1].map(|r| [0, 1].map(|c| -pixel * along(r) * m[r][c]))
    }

    fn at(&self) -> StagePos {
        self.stage.reading().unwrap().position
    }
}

/// The workflow, as the server installs the extension.
fn installed() -> Vec<Arc<dyn Workflow>> {
    let mut registrar = Registrar::new();
    let about = About::new(EXTENSION, "tetera-wf-calibration", Version::new(0, 1, 0));
    let register = extension::from_fn(about, tetera_wf_calibration::register);
    registrar.install(&register).unwrap();
    let found = registrar.workflows().find(ID);
    vec![found.unwrap_or_else(|| panic!("`{ID}` isn't registered"))]
}

/// An instrument of the tests' own, and its jobs, on a clock the tests move on.
struct Bench {
    clock: ManualClock,
    settings: Arc<MemorySettings>,
    jobs: FakeJobService,
    instrument: Instrument,
    project: Id<Project>,
}

impl Bench {
    /// `camera` on `stage`, on `clock`.
    fn new(clock: &ManualClock, camera: Arc<dyn Camera>, stage: Arc<dyn Stage>) -> Bench {
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let store = Arc::new(MemoryStore::new(shared.clone()));
        let project = store.ensure_project("Bench").unwrap().id;
        let settings = Arc::new(MemorySettings::new());
        let devices = (Devices::new())
            .with(Device::Camera(camera))
            .with(Device::Stage(stage));
        let instrument = Instrument::new(
            store,
            settings.clone(),
            Arc::new(installed()),
            Arc::new(MemoryLog::new()),
        )
        .with_devices(devices);
        Bench {
            clock: clock.clone(),
            settings,
            jobs: FakeJobService::new(shared),
            instrument,
            project,
        }
    }

    /// The simulator itself.
    fn of(clock: &ManualClock, sim: &Sim) -> Bench {
        Bench::new(clock, sim.camera.clone(), sim.stage.clone())
    }

    /// Asks for a run of the mapping with `settings`.
    fn request(&self, settings: Value) -> Result<Job> {
        let request = Request::new(ID, self.project, "test").with_settings(values(settings));
        run::submit(&self.jobs, &self.instrument, request)
    }

    /// The job, once it has ended, the clock moved on by [`TICK`] whenever anything waits on
    /// it, and `meanwhile` shown the job as it is between: a panic if it hasn't ended in
    /// [`SAFETY`] of the host's time.
    fn drive(&self, job: &Job, mut meanwhile: impl FnMut(&Job)) -> Job {
        let host = SystemClock::new();
        let net = host.now().saturating_add(SAFETY);
        loop {
            let now = self.jobs.get(job.id).unwrap();
            if now.state.is_ended() {
                return now;
            }
            meanwhile(&now);
            assert!(
                host.now() < net,
                "job {} didn't end: {:?}",
                job.id,
                now.progress
            );
            if self.clock.wait_for_waiters(1, SLICE) {
                self.clock.advance(TICK);
            }
        }
    }

    /// A run of the mapping with `settings`, once it has ended.
    fn map(&self, settings: Value) -> Job {
        let job = self.request(settings).unwrap();
        self.drive(&job, |_| {})
    }

    /// The mapping, as it is kept.
    fn record(&self) -> Option<CameraStageMapping> {
        tetera_calibration::load::<CameraStageMapping>(&*self.settings).unwrap()
    }
}

/// The simulator's camera at its defaults, but smaller: 800 × 600 sites of the mosaic.
fn small() -> SimCameraSettings {
    SimCameraSettings {
        width: 800,
        height: 600,
        ..SimCameraSettings::default()
    }
}

/// The simulator's camera, smaller, on clear glass.
fn glass() -> SimCameraSettings {
    SimCameraSettings {
        specimen: SpecimenConfig::Glass(GlassConfig::default()),
        ..small()
    }
}

fn succeeded(job: &Job) -> &JobResult {
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    job.result.as_ref().expect("a result")
}

fn failed(job: &Job) -> String {
    assert_eq!(job.state, JobState::Failed, "{:?}", job.result);
    job.error.as_ref().expect("an error").message.clone()
}

/// How far `found` is from `truth`, as a share of `truth`'s size: their difference's
/// Frobenius norm over `truth`'s.
fn apart(found: &[[f64; 2]; 2], truth: &[[f64; 2]; 2]) -> f64 {
    let norm = |m: [[f64; 2]; 2]| m.iter().flatten().map(|v| v * v).sum::<f64>().sqrt();
    let difference = [0, 1].map(|r| [0, 1].map(|c| found[r][c] - truth[r][c]));
    norm(difference) / norm(*truth)
}

/// The difference between two turns, degrees, from −180 to 180.
fn turned(a: f64, b: f64) -> f64 {
    (a - b + 540.0).rem_euclid(360.0) - 180.0
}

/// Checks that `record` is `truth`, within 1 % and 0.2°, and mirrored as it is.
fn is_truth(record: &CameraStageMapping, truth: &[[f64; 2]; 2]) {
    let found = &record.image_to_stage;
    let off = apart(found, truth);
    assert!(off < 0.01, "{off:.4} off: {found:?}, truly {truth:?}");
    let (geometry, true_geometry) = (record.geometry, Geometry::of(truth));
    assert_eq!(
        geometry,
        Geometry::of(found),
        "the geometry is the matrix's"
    );
    assert_eq!(geometry.mirrored, true_geometry.mirrored, "{geometry:?}");
    let turn = turned(geometry.rotation_deg, true_geometry.rotation_deg);
    assert!(turn.abs() < 0.2, "turned {turn:.3}° off: {geometry:?}");
    let pixel = geometry.pixel_um / true_geometry.pixel_um - 1.0;
    assert!(pixel.abs() < 0.01, "{geometry:?}, truly {true_geometry:?}");
}

/// Checks that each of `record`'s moves is left out as its registration and the runs say,
/// and that each axis's counts are its moves'.
fn moves_add_up(record: &CameraStageMapping) {
    for m in &record.moves {
        let unsure = m.ratio < 2.0;
        assert_eq!(unsure, m.left_out == Some(LeftOut::Unsure), "{m:?}");
        if m.left_out == Some(LeftOut::Play) {
            assert!(
                m.run > 0,
                "only a run that begins by reversing takes up play: {m:?}"
            );
        }
    }
    for axis in &record.axes {
        let on_axis: Vec<_> = record
            .moves
            .iter()
            .filter(|m| m.axis == axis.axis)
            .collect();
        assert_eq!(on_axis.len() as u32, ON_AXIS, "{axis:?}");
        let count = |why| on_axis.iter().filter(|m| m.left_out == why).count() as u32;
        let counted = (
            count(None),
            count(Some(LeftOut::Unsure)),
            count(Some(LeftOut::Play)),
        );
        assert_eq!(counted, (axis.kept, axis.unsure, axis.play), "{axis:?}");
        assert!(axis.kept >= LEAST_KEPT, "{axis:?}");
    }
}

#[test]
fn on_the_defaults_it_finds_the_simulators_truth_keeps_it_and_goes_back() {
    let clock = clock();
    let sim = Sim::new(
        &clock,
        &SimCameraSettings::default(),
        VirtualStageConfig::default(),
    );
    let bench = Bench::of(&clock, &sim);
    let start = sim.at();
    let job = bench.map(json!({}));
    let result = succeeded(&job);
    let record = bench.record().expect("kept");
    assert_eq!(
        result.output,
        serde_json::to_value(&record).unwrap(),
        "the job gives back the record"
    );
    is_truth(&record, &sim.truth());
    moves_add_up(&record);
    // Nothing is unsure, and the stage has no play.
    for axis in &record.axes {
        assert_eq!(
            (axis.kept, axis.unsure, axis.play),
            (ON_AXIS, 0, 0),
            "{axis:?}"
        );
        let backlash = axis.backlash_um.expect("each run followed throughout");
        assert!(backlash.abs() < 0.5, "{axis:?}");
        // A tenth of the shorter side, 1,200 sites of 0.24 µm, in the stage's whole steps.
        let steps = axis.move_um / 0.3125;
        assert!((steps - steps.round()).abs() < 1e-9, "{axis:?}");
        assert!((axis.move_um - 28.8).abs() < 1.0, "{axis:?}");
    }
    assert!(record.residual < 0.01, "{}", record.residual);
    assert_eq!(record.step_um, 0.3125);
    assert_eq!(record.setup.width, 1600);
    assert_eq!(record.setup.objective, None, "no turret");
    assert!(record.made > UtcTime::from_unix_nanos(ORIGIN));
    let summary = &result.summary;
    assert!(
        summary.starts_with("Mapped the camera to the stage: a pixel is 0.2"),
        "{summary}"
    );
    assert!(summary.contains("from 40 of 40 moves"), "{summary}");
    // Back where it began, and still.
    let reading = sim.stage.reading().unwrap();
    assert_eq!(reading.state, StageState::Idle);
    assert!(reading.position.distance(&start).0 < 0.1, "{reading:?}");
    // And the record moves a point of the image to the middle as the truth would.
    let mapping = Mapping::new(record.clone(), &record.setup).expect("current");
    let middle = mapping.middle();
    let truth = Mapping::new(
        CameraStageMapping {
            image_to_stage: sim.truth(),
            ..record
        },
        &mapping.setup().clone(),
    )
    .unwrap();
    for (x, y) in [(0.0, 0.0), (400.0, 900.0), (1500.0, 100.0)] {
        let p = tetera_ext_api::core::PointPx::new(x, y);
        let error = truth.stage_to_image(mapping.to_middle(p)) - (middle - p);
        assert!(error.length() < 0.02 * 1600.0, "{p:?}: {error:?}");
    }
}

#[test]
fn turned_and_flipped_on_a_stage_with_play_and_an_axis_reversed_it_finds_the_truth() {
    let clock = clock();
    let settings = SimCameraSettings {
        mount_rotation_deg: 30.0,
        mount_flipped: true,
        magnification_factor: 0.988,
        ..small()
    };
    let mut config = VirtualStageConfig::default();
    config.axes[0].reversed = true;
    for axis in &mut config.axes[..2] {
        axis.play_um = 4.0;
    }
    let sim = Sim::new(&clock, &settings, config);
    let bench = Bench::of(&clock, &sim);
    let job = bench.map(json!({"settle_ms": 0}));
    succeeded(&job);
    let record = bench.record().expect("kept");
    is_truth(&record, &sim.truth());
    moves_add_up(&record);
    // Mirrored by the mount, and again by x running the other way: turned, not mirrored.
    assert!(!record.geometry.mirrored, "{:?}", record.geometry);
    assert!(turned(record.geometry.rotation_deg, -30.0).abs() < 0.2);
    for axis in &record.axes {
        // Each run after the first begins by taking up the play.
        assert_eq!(axis.play, RUNS - 1, "{axis:?}");
        let backlash = axis.backlash_um.expect("each run followed throughout");
        assert!((backlash - 4.0).abs() < 1.0, "{axis:?}");
    }
    for m in record
        .moves
        .iter()
        .filter(|m| m.left_out == Some(LeftOut::Play))
    {
        let first = record
            .moves
            .iter()
            .find(|n| (n.axis, n.run) == (m.axis, m.run));
        assert!(std::ptr::eq(first.unwrap(), m), "the run's first: {m:?}");
    }
}

#[test]
fn on_frames_whose_square_spans_least_at_the_largest_share_it_finds_the_truth() {
    // 640 × 480 sites: the green's 240 rows hold a square of 128 alone, so registration's
    // range is 64 sites, an eighth of the shorter side and little more (ADR-0040).
    let clock = clock();
    let settings = SimCameraSettings {
        width: 640,
        height: 480,
        mount_rotation_deg: -12.0,
        ..SimCameraSettings::default()
    };
    let sim = Sim::new(&clock, &settings, VirtualStageConfig::default());
    let bench = Bench::of(&clock, &sim);
    let job = bench.map(json!({"move_share": 0.125, "settle_ms": 0}));
    succeeded(&job);
    let record = bench.record().expect("kept");
    // Near the range's end, some moves are unsure, and left out.
    is_truth(&record, &sim.truth());
    moves_add_up(&record);
}

#[test]
fn on_clear_glass_it_is_refused_as_too_little_detail_and_the_stage_goes_back() {
    let clock = clock();
    let sim = Sim::new(&clock, &glass(), VirtualStageConfig::default());
    let bench = Bench::of(&clock, &sim);
    let start = sim.at();
    let refused = failed(&bench.map(json!({"settle_ms": 0})));
    assert!(refused.contains("too little detail"), "{refused}");
    assert!(refused.contains("along x"), "{refused}");
    assert!(bench.record().is_none(), "nothing kept");
    assert!(sim.at().distance(&start).0 < 0.1, "back where it began");
}

#[test]
fn moves_registration_was_unsure_of_are_left_out_and_the_fit_holds() {
    let clock = clock();
    let sim = Sim::new(&clock, &small(), VirtualStageConfig::default());
    // Every ninth frame blank, as if the light had gone out.
    let camera = Blanking::new(&sim.camera, |taken| taken % 9 == 0);
    let bench = Bench::new(&clock, camera, sim.stage.clone());
    let job = bench.map(json!({"settle_ms": 0}));
    succeeded(&job);
    let record = bench.record().expect("kept");
    is_truth(&record, &sim.truth());
    moves_add_up(&record);
    for axis in &record.axes {
        assert!(axis.unsure > 0, "{axis:?}");
    }
}

#[test]
fn an_axis_with_too_few_moves_followed_is_refused_naming_it_and_its_moves() {
    let clock = clock();
    let sim = Sim::new(&clock, &small(), VirtualStageConfig::default());
    // Blank once the stage is 20 µm along y from where it began: the step is sized, but each
    // run along y is lost.
    let (stage, y) = (sim.stage.clone(), sim.at().y.0);
    let camera = Blanking::new(&sim.camera, move |_| {
        (stage.reading().unwrap().position.y.0 - y).abs() > 20.0
    });
    let bench = Bench::new(&clock, camera, sim.stage.clone());
    let start = sim.at();
    let refused = failed(&bench.map(json!({"settle_ms": 0})));
    assert!(
        refused.contains("too few of the moves along y"),
        "{refused}"
    );
    assert!(
        refused.contains(&format!("0 of {ON_AXIS} kept")),
        "{refused}"
    );
    assert!(refused.contains(&format!("{ON_AXIS} unsure")), "{refused}");
    assert!(bench.record().is_none(), "nothing kept");
    assert!(sim.at().distance(&start).0 < 0.1, "back where it began");
}

#[test]
fn a_stage_that_strays_from_its_moves_is_refused_by_the_fits_residual() {
    let clock = clock();
    let sim = Sim::new(&clock, &small(), VirtualStageConfig::default());
    // It reads as asked, but goes part of the way, or past it.
    let stage = Straying::new(&sim.stage, &[0.6, 1.4, 1.0, 0.7, 1.3], true);
    let bench = Bench::new(&clock, sim.camera.clone(), stage);
    let refused = failed(&bench.map(json!({"settle_ms": 0})));
    assert!(
        refused.contains("the stage didn't move as the image did"),
        "{refused}"
    );
    assert!(refused.contains("past 10 %"), "{refused}");
    assert!(bench.record().is_none(), "nothing kept");
}

#[test]
fn a_stage_that_doesnt_move_is_refused_once_the_moves_asked_reach_2_mm() {
    let clock = clock();
    let sim = Sim::new(&clock, &small(), VirtualStageConfig::default());
    // Every move is taken and none made, and it reads so.
    let stage = Straying::new(&sim.stage, &[0.0], false);
    let bench = Bench::new(&clock, sim.camera.clone(), stage.clone());
    let refused = failed(&bench.map(json!({"settle_ms": 0})));
    assert!(
        refused.contains("didn't move as the stage moved 2 mm along x"),
        "{refused}"
    );
    assert!(bench.record().is_none(), "nothing kept");
    let asked: f64 = stage
        .asked
        .lock()
        .unwrap()
        .iter()
        .map(|m| m.x.0.abs())
        .sum();
    assert!((asked - 2_000.0).abs() < 0.5, "asked {asked} µm in all");
}

#[test]
fn a_pattern_fixed_in_the_frame_isnt_taken_for_the_slide_moving() {
    let clock = clock();
    // Glass, with dust on the optics and hot pixels: all that registers stays where it is.
    let settings = SimCameraSettings {
        optics_dust: 16,
        hot_fraction: 0.01,
        ..glass()
    };
    let sim = Sim::new(&clock, &settings, VirtualStageConfig::default());
    let bench = Bench::of(&clock, &sim);
    let start = sim.at();
    let refused = failed(&bench.map(json!({"settle_ms": 0})));
    let either = refused.contains("didn't move as the stage moved 2 mm along x")
        || refused.contains("too little detail");
    assert!(either, "{refused}");
    assert!(bench.record().is_none(), "nothing kept");
    assert!(sim.at().distance(&start).0 < 0.1, "back where it began");
}

#[test]
fn a_run_cancelled_halts_the_stage_where_it_is_and_keeps_nothing() {
    let clock = clock();
    let sim = Sim::new(&clock, &small(), VirtualStageConfig::default());
    let bench = Bench::of(&clock, &sim);
    let start = sim.at();
    let job = bench.request(json!({"settle_ms": 0})).unwrap();
    let mut cancelled = false;
    // Cancelled while the stage moves, in the second run along x.
    let ended = bench.drive(&job, |now| {
        let moving = sim.stage.reading().unwrap().state == StageState::Moving;
        if !cancelled && moving && now.progress.message.starts_with("Run 2 of 4 along x") {
            let asked = bench.jobs.cancel(job.id, CancelReason::requested("test"));
            cancelled = asked.is_ok();
        }
    });
    assert!(cancelled, "it ran to {:?}", ended.progress);
    assert_eq!(ended.state, JobState::Cancelled, "{:?}", ended.error);
    assert!(bench.record().is_none(), "nothing kept");
    let reading = sim.stage.reading().unwrap();
    assert_eq!(reading.state, StageState::Idle, "halted");
    assert!(
        reading.position.distance(&start).0 > 1.0,
        "not moved back: {reading:?}"
    );
}

#[test]
fn settings_out_of_range_are_refused_before_it_runs() {
    let clock = clock();
    let sim = Sim::new(&clock, &small(), VirtualStageConfig::default());
    let bench = Bench::of(&clock, &sim);
    for wrong in [json!({"move_share": 0.5}), json!({"settle_ms": -1})] {
        let refused = bench.request(wrong.clone()).unwrap_err();
        assert_eq!(
            refused.kind(),
            ErrorKind::InvalidArgument,
            "{wrong}: {refused}"
        );
    }
    let refused = bench.request(json!({"turns": 3})).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidArgument, "{refused}");
}

/// The simulator's camera, but some of its frames blank, as `blank` says of each by the
/// count taken, from 1: as if the light had gone out.
struct Blanking {
    inner: Arc<VirtualCamera>,
    taken: AtomicUsize,
    blank: Box<dyn Fn(usize) -> bool + Send + Sync>,
}

impl Blanking {
    fn new(
        inner: &Arc<VirtualCamera>,
        blank: impl Fn(usize) -> bool + Send + Sync + 'static,
    ) -> Arc<Blanking> {
        Arc::new(Blanking {
            inner: inner.clone(),
            taken: AtomicUsize::new(0),
            blank: Box::new(blank),
        })
    }
}

/// A frame like `like`, every value 0.
fn blank(like: &Frame) -> Frame {
    let pool = FramePool::new(*like.layout(), 1, &HostAllocator).unwrap();
    let mut frame = pool.take().unwrap();
    *frame.meta_mut() = like.meta().clone();
    frame.freeze()
}

impl Camera for Blanking {
    fn capabilities(&self) -> CameraCapabilities {
        self.inner.capabilities()
    }

    fn config(&self) -> CameraConfig {
        self.inner.config()
    }

    fn configure(&self, config: &CameraConfig) -> Result<()> {
        self.inner.configure(config)
    }

    fn start(&self, sink: Arc<dyn FrameSink>) -> Result<()> {
        self.inner.start(sink)
    }

    fn stop(&self) -> Result<()> {
        self.inner.stop()
    }

    fn is_streaming(&self) -> bool {
        self.inner.is_streaming()
    }

    fn snap(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        let frame = self.inner.snap(timeout, cancel)?;
        let taken = self.taken.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(if (self.blank)(taken) {
            blank(&frame)
        } else {
            frame
        })
    }

    fn trigger(&self) -> Result<()> {
        self.inner.trigger()
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<CameraConfig> {
        self.inner.wait(timeout, cancel)
    }

    fn features(&self) -> Vec<Feature> {
        self.inner.features()
    }

    fn feature(&self, name: &str) -> Result<Value> {
        self.inner.feature(name)
    }

    fn set_feature(&self, name: &str, value: &Value) -> Result<()> {
        self.inner.set_feature(name, value)
    }

    fn subscribe(&self) -> Receiver<CameraEvent> {
        self.inner.subscribe()
    }
}

/// The simulator's stage, but each move it is asked goes `factors` of the way, in turn; and
/// it reads as if each had gone all the way, if it `reads_asked`, or where it is.
struct Straying {
    inner: Arc<VirtualStage>,
    factors: Vec<f64>,
    reads_asked: bool,
    /// Each move asked, in turn.
    asked: Mutex<Vec<StagePos>>,
    /// How far it reads from where the simulator's stage is.
    offset: Mutex<StagePos>,
}

impl Straying {
    fn new(inner: &Arc<VirtualStage>, factors: &[f64], reads_asked: bool) -> Arc<Straying> {
        Arc::new(Straying {
            inner: inner.clone(),
            factors: factors.to_vec(),
            reads_asked,
            asked: Mutex::new(Vec::new()),
            offset: Mutex::new(StagePos::default()),
        })
    }

    fn read(&self, mut reading: StageReading) -> StageReading {
        let offset = *self.offset.lock().unwrap();
        reading.position = plus(reading.position, offset, 1.0);
        reading
    }
}

/// `a` and `k` times `b`.
fn plus(a: StagePos, b: StagePos, k: f64) -> StagePos {
    StagePos::new(
        Um(a.x.0 + k * b.x.0),
        Um(a.y.0 + k * b.y.0),
        Um(a.z.0 + k * b.z.0),
    )
}

impl Stage for Straying {
    fn capabilities(&self) -> StageCapabilities {
        self.inner.capabilities()
    }

    fn reading(&self) -> Result<StageReading> {
        self.inner.reading().map(|r| self.read(r))
    }

    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        let here = self.reading()?.position;
        let asked = plus(target, here, -1.0);
        let factor = {
            let mut moves = self.asked.lock().unwrap();
            moves.push(asked);
            self.factors[(moves.len() - 1) % self.factors.len()]
        };
        let went = plus(StagePos::default(), asked, factor);
        let truly = self.inner.reading()?.position;
        self.inner.move_to(plus(truly, went, 1.0), speed)?;
        if self.reads_asked {
            let mut offset = self.offset.lock().unwrap();
            *offset = plus(plus(*offset, asked, 1.0), went, -1.0);
        }
        Ok(())
    }

    fn jog(&self, velocity: Velocity) -> Result<()> {
        self.inner.jog(velocity)
    }

    fn stop_jog(&self) -> Result<()> {
        self.inner.stop_jog()
    }

    fn halt(&self) -> Result<()> {
        self.inner.halt()
    }

    fn home(&self) -> Result<()> {
        self.inner.home()
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        self.inner.wait(timeout, cancel).map(|r| self.read(r))
    }

    fn backlash(&self) -> Backlash {
        self.inner.backlash()
    }

    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        self.inner.set_backlash(backlash)
    }

    fn subscribe(&self) -> Receiver<StageEvent> {
        self.inner.subscribe()
    }
}
