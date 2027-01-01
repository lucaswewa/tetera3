//! `camera_calibration` on an instrument of the tests' own, as the server runs it: the
//! simulator's camera, or the HAL's fake, on one system clock that the whole instrument
//! shares, the calibration's workflows installed as the server installs them, and fakes of
//! the steps P3.06 and P3.07 write,
//! `white_balance` and `flat`, which say when they ran and with what. Each test waits for
//! what it looks for, never for a time, and asserts no time taken.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tetera_acquire::Acquisition;
use tetera_calibration::Setup;
use tetera_calibration::background::{self, Background};
use tetera_calibration::camera::{CameraCalibration, Outcome, Skip, Step};
use tetera_compute::Compute;
use tetera_ext_api::core::{Cancel, Clock, Error, ErrorKind, Id, Result, SystemClock, Um};
use tetera_ext_api::data::{MemoryStore, Project, Store};
use tetera_ext_api::hal::camera::{Auto, Camera, CameraConfig};
use tetera_ext_api::hal::fake::FakeCamera;
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{CancelReason, Job, JobResult, JobService, JobState};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{MemorySettings, Settings, Values};
use tetera_ext_api::workflow::fake::MemoryLog;
use tetera_ext_api::workflow::{
    Category, Context, Device, Devices, Instrument, Request, Workflow, WorkflowDescriptor,
    Workflows, parse, run,
};
use tetera_ext_api::{About, Registrar, extension};
use tetera_pipeline::Engine;
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_sample::{GlassConfig, SpecimenConfig};
use tetera_sim_stage::{VirtualStage, VirtualStageConfig};
use tetera_wf_calibration::camera::{FLAT, ID, WHITE_BALANCE};
use tetera_wf_calibration::{EXTENSION, camera};

/// How long a test waits for a job or a condition, in real time, before it fails: long, for
/// a machine that builds while it tests.
const SAFETY: Duration = Duration::from_secs(120);

/// `json`, an object, as settings.
fn values(json: Value) -> Values {
    match json {
        Value::Object(values) => values,
        other => panic!("settings are an object, not {other}"),
    }
}

/// What the fake steps did, in order: each its ID and the note its settings gave it.
#[derive(Default)]
struct Ran {
    steps: Mutex<Vec<String>>,
    changed: Condvar,
}

impl Ran {
    fn push(&self, step: String) {
        self.steps.lock().unwrap().push(step);
        self.changed.notify_all();
    }

    fn all(&self) -> Vec<String> {
        self.steps.lock().unwrap().clone()
    }

    /// Waits until the step `id` has begun: a panic if it hasn't in [`SAFETY`].
    fn wait_for(&self, id: &str) {
        let steps = self.steps.lock().unwrap();
        let begun = |steps: &mut Vec<String>| !steps.iter().any(|s| s.starts_with(id));
        let (steps, waited) = self
            .changed
            .wait_timeout_while(steps, SAFETY, begun)
            .unwrap();
        assert!(!waited.timed_out(), "`{id}` never ran: {steps:?}");
    }
}

/// What a fake step does when it runs.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    /// Succeeds, giving back its note.
    Succeed,
    /// Fails, as a device would.
    Fail,
    /// Fails as `NotFound`, as a step whose instrument lacks what it needs.
    LoseItsStage,
    /// Waits for its job's cancel.
    Wait,
}

/// A fake step's settings: a note, to see the calibration's settings reach it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct StepSettings {
    /// What it was told.
    note: String,
}

/// A step the calibration runs by its ID, standing in for P3.06's and P3.07's.
struct FakeStep {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    does: Does,
    ran: Arc<Ran>,
}

impl FakeStep {
    /// The fake `id`, doing as `does` says, saying what it did in `ran`.
    fn workflow(id: &str, does: Does, ran: &Arc<Ran>) -> Arc<dyn Workflow> {
        let settings = Settings::typed::<StepSettings>(1).unwrap();
        let schema = settings.schema().clone();
        Arc::new(FakeStep {
            descriptor: WorkflowDescriptor::new(id, id, Category::Calibration, schema),
            settings,
            does,
            ran: ran.clone(),
        })
    }
}

impl Workflow for FakeStep {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let id = &self.descriptor.id;
        let note = parse::<StepSettings>(settings)?.note;
        self.ran.push(format!("{id}:{note}"));
        match self.does {
            Does::Succeed => Ok(JobResult::summary(format!("The fake {id} ran"))
                .with_output(json!({ "note": note }))),
            Does::Fail => Err(Error::hardware("the light flickered")),
            Does::LoseItsStage => Err(Error::not_found("the instrument has no stage to move")),
            Does::Wait => {
                ctx.sleep(SAFETY)?;
                Err(Error::internal("the job wasn't cancelled"))
            }
        }
    }
}

/// The calibration's own workflows, as the server installs the extension.
fn installed() -> Vec<Arc<dyn Workflow>> {
    let mut registrar = Registrar::new();
    let about = About::new(EXTENSION, "tetera-wf-calibration", Version::new(0, 1, 0));
    let register = extension::from_fn(about, tetera_wf_calibration::register);
    registrar.install(&register).unwrap();
    let workflows = registrar.workflows();
    [ID, background_id()]
        .map(|id| {
            workflows
                .find(id)
                .unwrap_or_else(|| panic!("`{id}` isn't registered"))
        })
        .into()
}

fn background_id() -> &'static str {
    tetera_wf_calibration::background::ID
}

/// An instrument of `camera`, on `stage`, on `clock`, with the calibration's workflows and
/// `steps`, each a fake by its ID; its frames from `acquisition`'s preview, if it streams.
///
/// The camera, the preview and the jobs share the one clock, as the server's do. The
/// calibration asks the preview for the first frame exposed since a time on the jobs' clock,
/// and the camera stamps each exposure by its own. On two system clocks, each counting from
/// when it was made, a frame exposed before the camera was last set would pass for one
/// exposed after: the exposure's loop, a frame behind, never settles.
struct Bench {
    settings: Arc<MemorySettings>,
    jobs: FakeJobService,
    instrument: Instrument,
    project: Id<Project>,
    ran: Arc<Ran>,
    _acquisition: Option<Arc<Acquisition>>,
}

impl Bench {
    fn new(
        clock: Arc<dyn Clock>,
        camera: Arc<dyn Camera>,
        stage: Option<Arc<dyn Stage>>,
        steps: &[(&str, Does)],
        acquisition: Option<Arc<Acquisition>>,
    ) -> Bench {
        let ran = Arc::new(Ran::default());
        let mut workflows: Vec<Arc<dyn Workflow>> = (installed().into_iter())
            .filter(|w| steps.iter().all(|(id, _)| w.descriptor().id != *id))
            .collect();
        workflows.extend(
            steps
                .iter()
                .map(|(id, does)| FakeStep::workflow(id, *does, &ran)),
        );
        let store = Arc::new(MemoryStore::new(clock.clone()));
        let project = store.ensure_project("Bench").unwrap().id;
        let settings = Arc::new(MemorySettings::new());
        let mut devices = Devices::new().with(Device::Camera(camera.clone()));
        if let Some(stage) = stage {
            devices = devices.with(Device::Stage(stage));
        }
        let mut instrument = Instrument::new(
            store,
            settings.clone(),
            Arc::new(workflows),
            Arc::new(MemoryLog::new()),
        )
        .with_devices(devices);
        if let Some(acquisition) = &acquisition {
            instrument = instrument.with_frames(acquisition.frames().unwrap());
        }
        Bench {
            settings,
            jobs: FakeJobService::new(clock),
            instrument,
            project,
            ran,
            _acquisition: acquisition,
        }
    }

    /// The simulator's camera, as `settings` make it, on its stage, not streaming, with
    /// `steps`.
    fn sim(settings: &SimCameraSettings, steps: &[(&str, Does)]) -> (Bench, Arc<VirtualCamera>) {
        let clock = clock();
        let (camera, stage) = simulator(&clock, settings);
        let bench = Bench::new(clock, camera.clone(), Some(stage), steps, None);
        (bench, camera)
    }

    /// Submits a run of `id` with `settings`.
    fn submit(&self, id: &str, settings: Value) -> Job {
        let request = Request::new(id, self.project, "test").with_settings(values(settings));
        run::submit(&self.jobs, &self.instrument, request).unwrap()
    }

    /// The job `id`, once it has ended: a panic if it hasn't in [`SAFETY`].
    fn wait(&self, job: &Job) -> Job {
        match self.jobs.wait(job.id, SAFETY, &Cancel::new()) {
            Ok(job) => job,
            Err(e) => panic!("job {} didn't end: {e}", job.id),
        }
    }

    /// A run of `camera_calibration` with `settings`, once it has ended.
    fn calibrate(&self, settings: Value) -> Job {
        self.wait(&self.submit(ID, settings))
    }

    /// The camera's calibration, as it is kept.
    fn record(&self) -> Option<CameraCalibration> {
        tetera_calibration::load::<CameraCalibration>(&*self.settings).unwrap()
    }

    /// The background, as it is kept.
    fn background(&self) -> Option<Background> {
        tetera_calibration::load::<Background>(&*self.settings).unwrap()
    }

    /// What the fake steps did, in order.
    fn ran(&self) -> Vec<String> {
        self.ran.all()
    }
}

/// A system clock, for one bench's camera, preview and jobs to share: see [`Bench`].
fn clock() -> Arc<dyn Clock> {
    Arc::new(SystemClock::new())
}

/// The simulator, as `settings` make it, on `clock`: its camera on its stage.
fn simulator(
    clock: &Arc<dyn Clock>,
    settings: &SimCameraSettings,
) -> (Arc<VirtualCamera>, Arc<VirtualStage>) {
    let stage = VirtualStage::new(clock.clone(), VirtualStageConfig::default()).unwrap();
    let stage = Arc::new(stage);
    let camera = VirtualCamera::new(clock.clone(), Rig::stage(stage.clone()), settings).unwrap();
    (Arc::new(camera), stage)
}

/// The simulator, small, on clear glass: its light, noise and optics at their defaults.
fn glass() -> SimCameraSettings {
    SimCameraSettings {
        width: 640,
        height: 480,
        specimen: SpecimenConfig::Glass(GlassConfig::default()),
        ..SimCameraSettings::default()
    }
}

/// Sets `camera`'s exposure to `exposure` and its gain to `gain`, as it was before a run.
fn set(camera: &dyn Camera, exposure: Duration, gain: Option<f64>) -> CameraConfig {
    let config = CameraConfig {
        exposure,
        gain,
        ..camera.config()
    };
    camera.configure(&config).unwrap();
    camera.config()
}

fn ms(n: f64) -> Duration {
    Duration::from_secs_f64(n / 1e3)
}

/// Whether the camera's exposure, gain and automatic exposure are as `before`.
fn as_before(camera: &dyn Camera, before: &CameraConfig) -> bool {
    let now = camera.config();
    (now.exposure, now.gain, now.exposure_auto)
        == (before.exposure, before.gain, before.exposure_auto)
}

fn succeeded(job: &Job) -> &JobResult {
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    job.result.as_ref().expect("a result")
}

fn failed(job: &Job) -> String {
    assert_eq!(job.state, JobState::Failed, "{:?}", job.result);
    job.error.as_ref().expect("an error").message.clone()
}

fn outcome<'a>(record: &'a CameraCalibration, id: &str) -> &'a Outcome {
    &record
        .step(id)
        .unwrap_or_else(|| panic!("no step `{id}`"))
        .outcome
}

#[test]
fn the_camera_is_calibrated_on_glass_its_steps_run_in_order_with_their_settings() {
    let steps = [(WHITE_BALANCE, Does::Succeed), (FLAT, Does::Succeed)];
    let (bench, sim) = Bench::sim(&glass(), &steps);
    // Too dark to start with, and gained: the run sets the gain to its least first.
    set(&*sim, ms(1.0), Some(4.0));
    let job = bench.calibrate(json!({
        "white_balance": {"note": "balanced"},
        "flat": {"note": "flattened"},
    }));
    let result = succeeded(&job);
    assert_eq!(bench.ran(), ["white_balance:balanced", "flat:flattened"]);

    let record = bench.record().expect("the record is kept");
    let order: Vec<&str> = record.steps.iter().map(|s| s.workflow.as_str()).collect();
    assert_eq!(order, [WHITE_BALANCE, FLAT, background_id()]);
    assert!(record.steps.iter().all(Step::has_run), "{:?}", record.steps);
    assert_eq!(
        outcome(&record, FLAT),
        &Outcome::Ran {
            summary: "The fake flat ran".into(),
            output: json!({"note": "flattened"})
        }
    );
    let exposure = &record.exposure;
    assert!((exposure.level - 0.7).abs() <= 0.05, "{exposure:?}");
    assert_eq!(
        (exposure.target, exposure.tolerance, exposure.percentile),
        (0.7, 0.05, 99.9)
    );
    assert_eq!(exposure.gain, Some(1.0), "the least gain: {exposure:?}");
    assert!(
        !exposure.camera_auto,
        "the simulator has no automatic exposure"
    );
    assert!((2..=16).contains(&exposure.frames), "{exposure:?}");
    // The camera is left as it was set, and the record measured with it as it is.
    let config = sim.config();
    assert_eq!(
        (config.exposure, config.gain),
        (exposure.exposure, exposure.gain)
    );
    assert_eq!(config.exposure_auto, Auto::Off);
    assert_eq!(record.setup, Setup::of(&*sim, None).unwrap());
    assert_eq!(
        tetera_calibration::camera::current(&*bench.settings, &record.setup).unwrap(),
        Some(record.clone())
    );
    // The background was measured last, at that exposure, and kept.
    let background = bench.background().expect("the background is kept");
    assert_eq!(background.setup, record.setup);
    assert!(!background.monochrome);
    assert_eq!(background.binning, 2);
    // The job gives the record back, and says what it did.
    let given: CameraCalibration = serde_json::from_value(result.output.clone()).unwrap();
    assert_eq!(given, record);
    assert!(
        result.summary.starts_with("Set the exposure to "),
        "{}",
        result.summary
    );
    // Each step in words, as the app names it, never by its ID: the summary is shown as typed.
    assert!(
        result
            .summary
            .ends_with("; measured the white balance, the flat field and the background"),
        "{}",
        result.summary
    );
    assert!(!result.summary.contains('`'), "{}", result.summary);
}

#[test]
fn steps_not_registered_are_skipped_and_the_record_says_so() {
    // No `white_balance` and no `flat`, as before P3.06 and P3.07: the frozen workflow API's
    // refusal of an ID not registered is the calibration's sign of the step's absence, and
    // this test holds its words.
    let (bench, _) = Bench::sim(&glass(), &[]);
    let job = bench.calibrate(json!({}));
    let result = succeeded(&job);
    let record = bench.record().expect("the record is kept");
    let skipped = Outcome::Skipped {
        reason: Skip::NotRegistered,
    };
    assert_eq!(outcome(&record, WHITE_BALANCE), &skipped);
    assert_eq!(outcome(&record, FLAT), &skipped);
    assert!(record.step(background_id()).unwrap().has_run());
    assert!(
        result
            .summary
            .ends_with("; measured the background; skipped the white balance and the flat field"),
        "{}",
        result.summary
    );
}

#[test]
fn a_step_that_fails_ends_the_run_naming_it_and_puts_the_camera_back() {
    let steps = [(WHITE_BALANCE, Does::Succeed), (FLAT, Does::Fail)];
    let (bench, sim) = Bench::sim(&glass(), &steps);
    let before = set(&*sim, ms(3.0), Some(2.0));
    let job = bench.calibrate(json!({}));
    assert_eq!(failed(&job), "`flat` failed: the light flickered");
    assert_eq!(job.error.as_ref().unwrap().kind, ErrorKind::Hardware);
    assert!(as_before(&*sim, &before), "{:?}", sim.config());
    assert_eq!(bench.record(), None, "no record");
    assert_eq!(
        bench.background(),
        None,
        "the background comes after the flat"
    );
    assert_eq!(bench.ran(), ["white_balance:", "flat:"]);
}

#[test]
fn a_steps_own_not_found_fails_the_run_rather_than_skipping_it() {
    let steps = [(WHITE_BALANCE, Does::Succeed), (FLAT, Does::LoseItsStage)];
    let (bench, _) = Bench::sim(&glass(), &steps);
    let job = bench.calibrate(json!({}));
    assert_eq!(
        failed(&job),
        "`flat` failed: the instrument has no stage to move"
    );
    assert_eq!(job.error.as_ref().unwrap().kind, ErrorKind::NotFound);
    assert_eq!(bench.record(), None);
}

#[test]
fn a_cancelled_calibration_puts_the_camera_back_and_keeps_no_record() {
    let steps = [(WHITE_BALANCE, Does::Succeed), (FLAT, Does::Wait)];
    let (bench, sim) = Bench::sim(&glass(), &steps);
    let before = set(&*sim, ms(2.5), Some(3.0));
    let job = bench.submit(ID, json!({}));
    // Once the flat runs, the exposure is set: cancel the job there.
    bench.ran.wait_for(FLAT);
    assert!(!as_before(&*sim, &before), "the exposure was set");
    let by = CancelReason::Requested { by: "test".into() };
    bench.jobs.cancel(job.id, by).unwrap();
    let job = bench.wait(&job);
    assert_eq!(job.state, JobState::Cancelled, "{:?}", job.error);
    assert!(as_before(&*sim, &before), "{:?}", sim.config());
    assert_eq!(bench.record(), None);
}

#[test]
fn a_monochrome_camera_skips_the_white_balance_and_its_own_automatic_exposure_runs_first() {
    // The HAL's fake in its binned mode, grey, its test pattern flat at half of full scale
    // whatever its exposure: its own automatic exposure settles on its scene's, and the
    // bright end is then set at once. A fake background stands in for the real one, which
    // a pattern that doesn't vary can't be measured from.
    let clock = clock();
    let fake = FakeCamera::new(clock.clone(), 30.0);
    fake.set_feature("TestPattern", &json!("Flat")).unwrap();
    let mono = CameraConfig {
        mode: 1,
        format: tetera_ext_api::core::PixelFormat::Mono8,
        exposure: ms(4.0),
        ..fake.config()
    };
    fake.configure(&mono).unwrap();
    let camera: Arc<dyn Camera> = Arc::new(fake);
    let steps = [
        (WHITE_BALANCE, Does::Succeed),
        (FLAT, Does::Succeed),
        (background_id(), Does::Succeed),
    ];
    let bench = Bench::new(clock, camera.clone(), None, &steps, None);
    let job = bench.calibrate(json!({"level": 0.5, "tolerance": 0.05}));
    let summary = succeeded(&job).summary.clone();
    assert_eq!(
        bench.ran(),
        ["flat:", "background_detection:"],
        "no white balance"
    );
    assert!(
        summary
            .ends_with("; measured the flat field and the background; skipped the white balance"),
        "{summary}"
    );
    let record = bench.record().unwrap();
    assert_eq!(
        outcome(&record, WHITE_BALANCE),
        &Outcome::Skipped {
            reason: Skip::Monochrome
        }
    );
    let exposure = &record.exposure;
    assert!(exposure.camera_auto, "{exposure:?}");
    let scene = tetera_ext_api::hal::fake::camera::SCENE_EXPOSURE;
    let off = (exposure.exposure.as_secs_f64() - scene.as_secs_f64()).abs();
    assert!(off < 1e-6, "the scene's exposure: {exposure:?}");
    assert_eq!(exposure.exposure, camera.config().exposure);
    assert_eq!(exposure.frames, 1, "{exposure:?}");
    assert_eq!(camera.config().exposure_auto, Auto::Off, "it ran once");
    assert!(background::is_monochrome(record.setup.format));
}

#[test]
fn the_exposure_comes_down_from_a_frame_that_clips() {
    let (bench, sim) = Bench::sim(&glass(), &[]);
    set(&*sim, ms(500.0), Some(1.0));
    let job = bench.calibrate(json!({}));
    succeeded(&job);
    let exposure = bench.record().unwrap().exposure;
    assert!((exposure.level - 0.7).abs() <= 0.05, "{exposure:?}");
    assert!(exposure.exposure < ms(100.0), "{exposure:?}");
    assert!(
        exposure.frames >= 3,
        "it clipped, then came down: {exposure:?}"
    );
}

#[test]
fn a_dim_light_is_made_up_by_the_gain_past_the_longest_exposure() {
    let dim = SimCameraSettings {
        light_intensity: 40.0,
        ..glass()
    };
    let (bench, _) = Bench::sim(&dim, &[]);
    let job = bench.calibrate(json!({"longest_ms": 50.0}));
    succeeded(&job);
    let exposure = bench.record().unwrap().exposure;
    assert!((exposure.level - 0.7).abs() <= 0.05, "{exposure:?}");
    let longest = exposure.exposure.as_secs_f64() * 1e3;
    assert!((longest - 50.0).abs() < 1e-6, "the longest: {exposure:?}");
    assert!(exposure.gain.unwrap() > 1.5, "{exposure:?}");
}

#[test]
fn a_view_too_dark_or_too_bright_is_refused_saying_what_to_do() {
    let off = SimCameraSettings {
        light_intensity: 0.0,
        ..glass()
    };
    let (bench, sim) = Bench::sim(&off, &[]);
    let before = set(&*sim, ms(10.0), Some(1.0));
    let said = failed(&bench.calibrate(json!({"longest_ms": 20.0})));
    assert!(
        said.starts_with("the view is too dark: at the longest exposure, 20 ms"),
        "{said}"
    );
    assert!(
        said.ends_with("turn the light up, or check that it is on"),
        "{said}"
    );
    assert!(as_before(&*sim, &before), "{:?}", sim.config());

    let glare = SimCameraSettings {
        light_intensity: 1e7,
        ..glass()
    };
    let (bench, sim) = Bench::sim(&glare, &[]);
    let before = set(&*sim, ms(1.0), Some(1.0));
    let said = failed(&bench.calibrate(json!({})));
    assert!(said.starts_with("the view is too bright"), "{said}");
    assert!(said.ends_with("and it clips: dim the light"), "{said}");
    assert!(as_before(&*sim, &before), "{:?}", sim.config());
    assert_eq!(bench.record(), None);
}

#[test]
fn a_view_that_never_settles_is_said_once_its_tries_are_spent() {
    // Two tries: one frame at too short an exposure, then one more, not yet near enough.
    let (bench, sim) = Bench::sim(&glass(), &[]);
    set(&*sim, ms(0.05), Some(1.0));
    let job = bench.calibrate(json!({"tries": 2}));
    let said = failed(&job);
    assert_eq!(job.error.as_ref().unwrap().kind, ErrorKind::Timeout);
    assert!(
        said.starts_with("the exposure didn't settle in 2 frames"),
        "{said}"
    );
}

#[test]
fn the_calibration_takes_the_previews_frames_while_the_camera_streams() {
    // The camera, the preview and the jobs on one clock, as the server has them: see `Bench`.
    let clock = clock();
    let (camera, stage) = simulator(&clock, &glass());
    let compute = Arc::new(Compute::cpu_only().unwrap());
    let engine = Arc::new(Engine::new(Registrar::new().nodes().clone(), compute));
    let streamed: Arc<dyn Camera> = camera.clone();
    let acquisition = Acquisition::start(Some(streamed), engine, clock.clone()).unwrap();
    let acquisition = Arc::new(acquisition);
    assert!(
        acquisition.is_streaming(),
        "{:?}",
        acquisition.stream_error()
    );
    let bench = Bench::new(clock, camera.clone(), Some(stage), &[], Some(acquisition));
    set(&*camera, ms(2.0), Some(1.0));
    let job = bench.calibrate(json!({}));
    succeeded(&job);
    assert!(camera.is_streaming(), "it streams on");
    let record = bench.record().unwrap();
    assert!(
        (record.exposure.level - 0.7).abs() <= 0.05,
        "{:?}",
        record.exposure
    );
    assert_eq!(camera.config().exposure, record.exposure.exposure);
    assert!(bench.background().is_some());
}

#[test]
fn settings_out_of_range_are_refused_before_the_run() {
    let (bench, sim) = Bench::sim(&glass(), &[]);
    let before = set(&*sim, ms(7.0), Some(1.0));
    let request =
        |settings: Value| Request::new(ID, bench.project, "test").with_settings(values(settings));
    for wrong in [
        json!({"level": 0.9, "tolerance": 0.1}),
        json!({"tries": 0}),
        json!({"percentile": 20}),
        json!({"stray": true}),
    ] {
        let refused = run::submit(&bench.jobs, &bench.instrument, request(wrong.clone()));
        let error = refused.expect_err(&wrong.to_string());
        assert_eq!(error.kind(), ErrorKind::InvalidArgument, "{wrong}: {error}");
    }
    assert!(as_before(&*sim, &before), "nothing ran");
}

#[test]
fn the_workflows_are_calibrations_holding_the_lock_on_their_defaults() {
    for workflow in installed() {
        let descriptor = workflow.descriptor();
        assert_eq!(
            descriptor.category,
            Category::Calibration,
            "{}",
            descriptor.id
        );
        assert_eq!(
            descriptor.lock,
            tetera_ext_api::job::LockUse::Exclusive,
            "{}",
            descriptor.id
        );
        assert!(!descriptor.blurb.is_empty() && !descriptor.panel.elements.is_empty());
    }
    let defaults = serde_json::to_value(camera::CameraCalibrationSettings::default()).unwrap();
    assert_eq!(
        defaults,
        json!({
            "level": 0.7, "tolerance": 0.05, "percentile": 99.9, "longest_ms": 100.0,
            "camera_auto": true, "tries": 16, "white_balance": {}, "flat": {}, "background": {},
        })
    );
    let background = tetera_wf_calibration::background::BackgroundSettings::default();
    assert_eq!(
        serde_json::to_value(&background).unwrap(),
        json!({"detector": "texture", "tolerance": 7.0, "coverage": 25.0})
    );
}

#[test]
fn on_the_simulators_defaults_the_exposure_settles_from_too_dark_and_from_too_bright() {
    // The simulator's own sensor, light, vignetting and unevenness, on glass, the stage away
    // from its home; the calibration's own settings.
    let settings = SimCameraSettings {
        specimen: SpecimenConfig::Glass(GlassConfig::default()),
        ..SimCameraSettings::default()
    };
    let clock = clock();
    let (sim, stage) = simulator(&clock, &settings);
    let bench = Bench::new(clock, sim.clone(), Some(stage.clone()), &[], None);
    let target = tetera_ext_api::core::StagePos::new(Um(1_500.0), Um(-900.0), Um(0.0));
    stage.move_to(target, None).unwrap();
    stage.wait(SAFETY, &Cancel::new()).unwrap();
    for (from, gain) in [(ms(0.2), 1.0), (ms(400.0), 6.0)] {
        set(&*sim, from, Some(gain));
        let job = bench.calibrate(json!({}));
        succeeded(&job);
        let exposure = bench.record().unwrap().exposure;
        assert!(
            (exposure.level - 0.7).abs() <= 0.05,
            "from {from:?}: {exposure:?}"
        );
        assert_eq!(exposure.gain, Some(1.0), "from {from:?}: {exposure:?}");
        let background = bench.background().unwrap();
        assert_eq!(background.binning, 4, "1,600 across, binned to 400");
        assert_eq!(background.setup, Setup::of(&*sim, None).unwrap());
    }
}
