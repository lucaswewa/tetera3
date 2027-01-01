//! The four workflows on the simulator, in the tests' own process, on a [`ManualClock`] that
//! each test moves on while a job waits on it (P3.05): the simulated camera imaging where the
//! simulated stage's carriage truly is, with P3.08's end of travel, reversed axes and play on
//! where a test turns them on; the workflows installed as the server installs them; and a fake
//! `autofocus`, standing in for P3.03's, which puts the stage's z where the simulator says the
//! specimen is in focus. Each wait is for a job to end, never for a time: the net, in the
//! host's time, only catches what would otherwise hang.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tetera_calibration::stage::{
    AxisRange, End, Found, MeasuredBacklash, Range, STAGE_OWNER, Seen, StageCalibration, StageId,
    ZDirection,
};
use tetera_ext_api::core::{
    Cancel, Clock, Error, ErrorKind, Id, ManualClock, PointUm, Result, StagePos, SystemClock, Um,
};
use tetera_ext_api::data::{MemoryStore, Project, Store};
use tetera_ext_api::hal::Span;
use tetera_ext_api::hal::stage::{Backlash, Stage};
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{CancelReason, Job, JobId, JobResult, JobService, JobState};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{MemorySettings, OwnerId, Settings, SettingsStore, Stored, Values};
use tetera_ext_api::workflow::fake::MemoryLog;
use tetera_ext_api::workflow::{
    Category, Context, Device, Devices, Instrument, Request, Workflow, WorkflowDescriptor, run,
};
use tetera_ext_api::{About, Registrar, extension};
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_sample::{
    Area, BlobConfig, CacheStats, Kind, Nucleus, Patch, Specimen, SpecimenConfig, Surface,
    Transmittance, View,
};
use tetera_sim_stage::{VirtualStage, VirtualStageConfig};
use tetera_wf_stage::{AUTOFOCUS, BACKLASH, RANGE_OF_MOTION, RECENTRE, Z_DIRECTION};

/// How long a job may take, in the host's time, before its test fails: long, for a machine
/// that builds while it tests.
const NET: Duration = Duration::from_secs(900);

/// How far the clock moves at a time while something waits on it.
const TICK: Duration = Duration::from_millis(1);

/// A step of the simulated stage, µm: 3.2 steps a µm.
const STEP: f64 = 0.3125;

/// A sensor of 512 × 512 sites, 123 µm of the slide each way at 10×: quick to draw, with its
/// shorter side within registration's square, so that a check step of 15 % of it is within
/// registration's reach (ADR-0040). Its field is even, with no vignetting and an even light,
/// so that a view of bare glass shows nothing fixed in it.
fn small() -> SimCameraSettings {
    SimCameraSettings {
        width: 512,
        height: 512,
        vignetting: 0.0,
        light_unevenness: 0.0,
        ..SimCameraSettings::default()
    }
}

/// The simulated stage as it is by default, with x and y ending at `x` and `y`, `[min, max]`
/// µm, within their travel, as P3.08's end of travel holds a flexure stage's carriage while
/// its motors count on.
fn ended(x: [f64; 2], y: [f64; 2]) -> VirtualStageConfig {
    let mut config = VirtualStageConfig::default();
    config.axes[0].end = Some(Span {
        min: x[0],
        max: x[1],
    });
    config.axes[1].end = Some(Span {
        min: y[0],
        max: y[1],
    });
    config
}

/// How the bench's `autofocus` does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Focusing {
    /// None is registered.
    Unregistered,
    /// It finds the focus.
    Finds,
    /// It fails, as a focus on a field with no detail would.
    Fails,
}

/// The simulated instrument, with this crate's workflows installed as the server installs
/// them.
struct Bench {
    clock: ManualClock,
    stage: Arc<VirtualStage>,
    camera: Arc<VirtualCamera>,
    settings: Arc<MemorySettings>,
    log: Arc<MemoryLog>,
    project: Id<Project>,
    jobs: FakeJobService,
    instrument: Instrument,
    /// How many times `autofocus` ran.
    focused: Arc<AtomicUsize>,
}

impl Bench {
    /// The simulated stage of `stage`, and the camera of `camera` imaging through it, with
    /// `autofocus` as `focusing` says.
    fn new(stage: VirtualStageConfig, camera: &SimCameraSettings, focusing: Focusing) -> Bench {
        let clock = ManualClock::default();
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let stage = Arc::new(VirtualStage::new(shared.clone(), stage).unwrap());
        let rig = Rig::stage(stage.clone());
        let camera = Arc::new(VirtualCamera::new(shared.clone(), rig, camera).unwrap());
        let focused = Arc::new(AtomicUsize::new(0));
        let mut registrar = Registrar::new();
        let version = Version::new(0, 1, 0);
        let about = About::new(
            tetera_wf_stage::EXTENSION,
            "The stage measured",
            version.clone(),
        );
        let register = tetera_wf_stage::register;
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        if focusing != Focusing::Unregistered {
            let fails = focusing == Focusing::Fails;
            let fake: Arc<dyn Workflow> = Arc::new(FakeAutofocus::new(&camera, &focused, fails));
            let about = About::new("tests.autofocus", "A fake autofocus", version);
            let register = move |r: &mut Registrar| r.workflow(fake.clone());
            registrar
                .install(&extension::from_fn(about, register))
                .unwrap();
        }
        let settings = Arc::new(MemorySettings::new());
        let log = Arc::new(MemoryLog::new());
        let store = Arc::new(MemoryStore::new(shared.clone()));
        let project = store.ensure_project("Bench").unwrap().id;
        let devices = Devices::new()
            .with(Device::Stage(stage.clone()))
            .with(Device::Camera(camera.clone()));
        let instrument = Instrument::new(
            store,
            settings.clone(),
            Arc::new(registrar.workflows().clone()),
            log.clone(),
        )
        .with_devices(devices);
        Bench {
            clock,
            stage,
            camera,
            settings,
            log,
            project,
            jobs: FakeJobService::new(shared),
            instrument,
            focused,
        }
    }

    /// The slide's specimen as it is, with no detail in `holes`: bare glass there, or, if
    /// `island`, everywhere but there.
    fn holed(&self, holes: Vec<Area>, island: bool) {
        let inner = self.camera.specimen().expect("a specimen on the slide");
        let holed = Holed {
            inner,
            holes,
            island,
        };
        self.camera.set_specimen(Some(Arc::new(holed)));
    }

    /// A run of `id` submitted, with `settings` for this run alone: its job, or why it was
    /// refused before it ran.
    fn try_submit(&self, id: &str, settings: Json) -> Result<JobId> {
        let Json::Object(values) = settings else {
            panic!("settings are an object")
        };
        let request = Request::new(id, self.project, "test").with_settings(values as Values);
        Ok(run::submit(&self.jobs, &self.instrument, request)?.id)
    }

    /// A run of `id` submitted, with `settings` for this run alone.
    fn submit(&self, id: &str, settings: Json) -> JobId {
        self.try_submit(id, settings).unwrap()
    }

    /// A run of `id` with `settings`, refused as invalid before it ran: what it said.
    fn refused_before(&self, id: &str, settings: Json) -> String {
        let error = self
            .try_submit(id, settings)
            .expect_err("refused before it ran");
        assert_eq!(error.kind(), ErrorKind::InvalidArgument, "{error}");
        error.message().to_owned()
    }

    /// A run of `id` with `settings`, once it has ended.
    fn run(&self, id: &str, settings: Json) -> Job {
        let job = self.submit(id, settings);
        self.drive(job, |_| false)
    }

    /// Moves the clock on while job `id` waits on it, until it ends or `until` holds of it:
    /// the job then. The clock moves only while something waits on it, so time passes only
    /// for what waits for it, as it would on the instrument.
    fn drive(&self, id: JobId, until: impl Fn(&Job) -> bool) -> Job {
        let host = SystemClock::new();
        let net = host.now().saturating_add(NET);
        loop {
            let job = self.jobs.get(id).unwrap();
            if job.state.is_ended() || until(&job) {
                return job;
            }
            assert!(
                host.now() < net,
                "job {id} still {:?} after {NET:?}: {:?}",
                job.state,
                job.progress
            );
            if self.clock.waiting() > 0 {
                self.clock.advance(TICK);
            } else {
                self.clock.wait_for_waiters(1, Duration::from_millis(5));
            }
        }
    }

    /// A run of `id` with `settings`, which succeeded: its output.
    fn output(&self, id: &str, settings: Json) -> Json {
        self.summarised(id, settings).0
    }

    /// A run of `id` with `settings`, which succeeded: its output, and its summary.
    fn summarised(&self, id: &str, settings: Json) -> (Json, String) {
        let job = self.run(id, settings);
        assert_eq!(job.state, JobState::Succeeded, "{id}: {:?}", job.error);
        let result = job.result.unwrap();
        (result.output, result.summary)
    }

    /// A run of `id` with `settings`, which failed as invalid: what it said.
    fn refused(&self, id: &str, settings: Json) -> String {
        let job = self.run(id, settings);
        assert_eq!(job.state, JobState::Failed, "{id}: {:?}", job.result);
        let error = job.error.unwrap();
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{}", error.message);
        error.message
    }

    /// The range `range_of_motion` measured with `settings`.
    fn range(&self, settings: Json) -> Range {
        serde_json::from_value(self.output(RANGE_OF_MOTION, settings)).unwrap()
    }

    /// This stage, as its record names it.
    fn stage_id(&self) -> StageId {
        StageId::of(&self.stage.capabilities())
    }

    /// The record kept of this stage.
    fn record(&self) -> Option<StageCalibration> {
        StageCalibration::load(&*self.settings, &self.stage_id()).unwrap()
    }

    /// Where the stage reads.
    fn at(&self) -> StagePos {
        self.stage.reading().unwrap().position
    }

    /// Moves the stage along z by `by` µm, and waits until it is still.
    fn move_z(&self, by: f64) {
        let here = self.at();
        let to = StagePos::new(here.x, here.y, Um(here.z.0 + by));
        self.stage.move_to(to, None).unwrap();
        // Ten seconds of the stage's time is longer than any move along z takes.
        self.clock.advance(Duration::from_secs(10));
        let still = self.stage.wait(Duration::ZERO, &Cancel::new());
        still.unwrap();
    }
}

/// Whether `a` is within a step of `b` along each axis.
fn near(a: StagePos, b: StagePos) -> bool {
    [a.x.0 - b.x.0, a.y.0 - b.y.0, a.z.0 - b.z.0]
        .iter()
        .all(|d| d.abs() <= STEP)
}

/// How near the end the image finds it, on a stage with no play, µm: where the stage read
/// after the step back that moved, plus that step's motion, is exact but for registration's
/// error and the scale's.
const EXACT: f64 = 1.0;

/// That `end`, `which` end of `axis`, was found by the image within a check step of
/// `truly`, µm, as the spec has it, and within [`EXACT`].
fn found_near(axis: &str, which: &str, range: &AxisRange, end: &End, truly: f64) {
    assert_eq!(end.found, Found::Image, "{axis} {which}: {range:?}");
    let off = (end.at_um - truly).abs();
    assert!(
        off <= range.check_um && off <= EXACT,
        "{axis} {which}: {} µm found for {truly}, {off} off: {range:?}",
        end.at_um
    );
}

/// That both ends of `axis` were found by the image near `[min, max]`, and its travel kept
/// in steps.
fn ends_near(axis: &str, range: &AxisRange, [min, max]: [f64; 2]) {
    found_near(axis, "min", range, &range.min, min);
    found_near(axis, "max", range, &range.max, max);
    let steps = (range.travel_um / STEP).round() as i64;
    assert_eq!(range.travel_steps, steps, "{axis}: {range:?}");
}

/// `values` as an owner's settings are kept, at version 1.
fn stored(values: Json) -> Stored {
    Stored::new(1, values).unwrap()
}

/// `autofocus` faked, standing in for P3.03's: it moves the stage's z to where the simulator
/// says the specimen is in focus at the sensor's middle, to a step; or it fails.
struct FakeAutofocus {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    camera: Arc<VirtualCamera>,
    ran: Arc<AtomicUsize>,
    fails: bool,
}

/// The fake's settings: none.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoSettings {}

impl FakeAutofocus {
    fn new(camera: &Arc<VirtualCamera>, ran: &Arc<AtomicUsize>, fails: bool) -> Self {
        let settings = Settings::typed::<NoSettings>(1).unwrap();
        let schema = settings.schema().clone();
        Self {
            descriptor: WorkflowDescriptor::new(AUTOFOCUS, "Autofocus", Category::Focus, schema)
                .blurb("Puts the stage's z where the simulator says the specimen is in focus."),
            settings,
            camera: camera.clone(),
            ran: ran.clone(),
            fails,
        }
    }
}

impl Workflow for FakeAutofocus {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn run(&self, ctx: &Context, _: Values) -> Result<JobResult> {
        self.ran.fetch_add(1, Ordering::SeqCst);
        if self.fails {
            return Err(Error::hardware("the fake autofocus found no focus"));
        }
        let truth = self.camera.truth()?;
        let stage = ctx.stage()?;
        let here = stage.reading()?.position;
        let z = here.z.0 + truth.in_focus_z - truth.stage.z.0;
        stage.move_to(StagePos::new(here.x, here.y, Um(z)), None)?;
        stage.wait(Duration::from_secs(60), ctx.cancel())?;
        Ok(JobResult::summary("In focus"))
    }
}

/// A specimen with no detail in its holes: bare glass there, the specimen elsewhere; or, if
/// it is an island, the specimen in them alone.
#[derive(Debug)]
struct Holed {
    inner: Arc<dyn Specimen>,
    holes: Vec<Area>,
    island: bool,
}

impl Holed {
    /// Whether the slide is bare at `at`.
    fn bare(&self, at: PointUm) -> bool {
        let within =
            |a: &Area| a.min.x <= at.x && at.x < a.max.x && a.min.y <= at.y && at.y < a.max.y;
        self.holes.iter().any(within) != self.island
    }

    /// `drawn`, its first pixel's corner at `origin` and its pixels `pixel` µm, bare where
    /// the slide is.
    fn cleared(&self, mut drawn: Transmittance, origin: PointUm, pixel: f64) -> Transmittance {
        for j in 0..drawn.height {
            for i in 0..drawn.width {
                let at = PointUm::new(
                    origin.x + (f64::from(i) + 0.5) * pixel,
                    origin.y + (f64::from(j) + 0.5) * pixel,
                );
                if self.bare(at) {
                    drawn.rgb[(j * drawn.width + i) as usize] = [1.0; 3];
                }
            }
        }
        drawn
    }
}

impl Specimen for Holed {
    fn kind(&self) -> Kind {
        self.inner.kind()
    }

    fn render(&self, view: &View) -> Result<Transmittance> {
        let drawn = self.inner.render(view)?;
        Ok(self.cleared(drawn, view.origin, view.pixel))
    }

    fn draw(&self, patch: &Patch) -> Result<Transmittance> {
        let drawn = self.inner.draw(patch)?;
        Ok(self.cleared(drawn, patch.origin(), patch.pixel()))
    }

    fn nuclei(&self, area: &Area) -> Result<Vec<Nucleus>> {
        self.inner.nuclei(area)
    }

    fn tissue(&self, at: PointUm) -> f32 {
        self.inner.tissue(at)
    }

    fn surface(&self) -> Surface {
        self.inner.surface()
    }

    fn thickness(&self, at: PointUm) -> f32 {
        self.inner.thickness(at)
    }

    fn cache(&self) -> CacheStats {
        self.inner.cache()
    }

    fn renderer(&self) -> Option<&str> {
        self.inner.renderer()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn lower_face(&self, at: PointUm) -> f64 {
        self.inner.lower_face(at)
    }
}

#[test]
fn each_end_of_travel_is_found_to_a_check_step_and_recentring_goes_to_their_middle() {
    let x = [-900.0, 600.0];
    let y = [-500.0, 800.0];
    let bench = Bench::new(ended(x, y), &small(), Focusing::Unregistered);
    let range = bench.range(json!({}));
    ends_near("x", &range.x, x);
    ends_near("y", &range.y, y);
    assert_eq!((range.x.focus, range.y.focus), (None, None), "no autofocus");
    // Unregistered, `autofocus` is no failure: nothing said of it.
    let said = bench.log.messages();
    assert!(!said.iter().any(|m| m.contains("autofocus")), "{said:?}");
    assert!(
        near(bench.at(), StagePos::default()),
        "back where it started"
    );
    assert!(near(bench.stage.truth().position, StagePos::default()));
    let kept = bench.record().expect("the record kept");
    assert_eq!(kept.range.as_ref(), Some(&range));
    assert_eq!((&kept.backlash, &kept.z_direction), (&None, &None));

    // To the middle, as the range was kept: not measured again.
    let moved = bench.output(RECENTRE, json!({}));
    let (mx, my) = (moved["x"].as_f64().unwrap(), moved["y"].as_f64().unwrap());
    assert!((mx - range.x.middle_um).abs() < 1e-9, "{moved}");
    assert!((my - range.y.middle_um).abs() < 1e-9, "{moved}");
    assert!((mx + 150.0).abs() <= range.x.check_um, "{moved}");
    assert!((my - 150.0).abs() <= range.y.check_um, "{moved}");
    let middle = StagePos::new(Um(mx), Um(my), Um(0.0));
    assert!(near(bench.at(), middle), "{:?} for {middle:?}", bench.at());
    let kept = bench.record().unwrap().range.unwrap();
    assert_eq!(kept.made, range.made, "measured once");
    assert!(kept.recentred.is_some());
}

#[test]
fn an_axis_that_runs_the_other_way_is_followed_all_the_same() {
    let (x, y) = ([-700.0, 500.0], [-400.0, 600.0]);
    let mut config = ended(x, y);
    config.axes[0].reversed = true;
    config.axes[1].reversed = true;
    let bench = Bench::new(config, &small(), Focusing::Unregistered);
    let range = bench.range(json!({}));
    // Its ends count in the motors' steps, as the stage reads, though its carriage goes the
    // other way about its home.
    ends_near("x", &range.x, x);
    ends_near("y", &range.y, y);
}

#[test]
fn the_stages_travel_and_the_bound_hold_the_search_where_nothing_ends_it() {
    // x can't go above 0, where it starts, so the probe goes the other way, down to its end
    // at −600 µm; y has no end within its travel, so the bound holds it.
    let mut config = VirtualStageConfig::default();
    config.axes[0].travel.max = 0.0;
    config.axes[0].end = Some(Span {
        min: -600.0,
        max: 0.0,
    });
    let bench = Bench::new(config, &small(), Focusing::Unregistered);
    let range = bench.range(json!({"bound_um": 1000.0}));
    let travel = End {
        at_um: 0.0,
        found: Found::Travel,
    };
    assert_eq!(range.x.max, travel, "{range:?}");
    found_near("x", "min", &range.x, &range.x.min, -600.0);
    let bound = |at_um| End {
        at_um,
        found: Found::Bound,
    };
    assert_eq!((range.y.min, range.y.max), (bound(-1000.0), bound(1000.0)));
    assert_eq!(range.y.travel_steps, 6_400);
    assert!(range.y.middle_um.abs() < 1e-9);
}

#[test]
fn on_the_simulators_defaults_the_image_finds_an_end_and_the_bound_holds_where_none_is() {
    // The simulator's camera and stage as they are by default, with an end along x alone,
    // and the workflow's defaults: a bound of 25 mm.
    let mut config = VirtualStageConfig::default();
    config.axes[0].end = Some(Span {
        min: -3000.0,
        max: 2000.0,
    });
    let bench = Bench::new(
        config,
        &SimCameraSettings::default(),
        Focusing::Unregistered,
    );
    let range = bench.range(json!({}));
    ends_near("x", &range.x, [-3000.0, 2000.0]);
    let bound = |at_um| End {
        at_um,
        found: Found::Bound,
    };
    assert_eq!((range.y.min, range.y.max), (bound(-25e3), bound(25e3)));
    assert_eq!(range.y.travel_steps, 160_000);
    // A check step is 15 % of the shorter side: 1,200 sites of 0.24 µm.
    assert!((range.x.check_um - 43.2).abs() < 0.5, "{range:?}");
    assert!((range.x.um_per_px - 0.24).abs() < 0.003, "{range:?}");
}

#[test]
fn with_autofocus_the_focus_at_each_end_is_kept_as_the_slide_tilts() {
    // The slide rises 10 µm a mm along x, and falls 6 µm a mm along y.
    let surface = Surface {
        tilt: [10.0, -6.0],
        ..Surface::FLAT
    };
    let blobs = BlobConfig {
        surface,
        ..BlobConfig::default()
    };
    let camera = SimCameraSettings {
        specimen: SpecimenConfig::Blobs(blobs),
        ..small()
    };
    let (x, y) = ([-800.0, 800.0], [-600.0, 600.0]);
    let bench = Bench::new(ended(x, y), &camera, Focusing::Finds);
    let range = bench.range(json!({}));
    ends_near("x", &range.x, x);
    ends_near("y", &range.y, y);
    for (name, axis, tilt) in [("x", &range.x, 10.0), ("y", &range.y, -6.0)] {
        let focus = axis
            .focus
            .unwrap_or_else(|| panic!("{name} focused at each end"));
        // Focused within two check steps of each end, where the slide's surface is the tilt
        // times how far along it is from the start, where it focused first.
        let within = f64::abs(tilt) * 2.0 * axis.check_um / 1000.0 + 2.0 * STEP;
        for (found, end) in [(focus.at_min_um, &axis.min), (focus.at_max_um, &axis.max)] {
            let expected = tilt * end.at_um / 1000.0;
            assert!(
                (found - expected).abs() <= within,
                "{name}: {found} µm for {expected}, within {within}: {axis:?}"
            );
        }
    }
    let focused = bench.focused.load(Ordering::SeqCst);
    assert!(focused >= 5, "at the start and at each end: {focused}");
}

#[test]
fn a_focus_that_fails_is_said_and_the_range_found_all_the_same() {
    let (x, y) = ([-500.0, 400.0], [-300.0, 300.0]);
    let bench = Bench::new(ended(x, y), &small(), Focusing::Fails);
    let range = bench.range(json!({}));
    ends_near("x", &range.x, x);
    ends_near("y", &range.y, y);
    assert_eq!((range.x.focus, range.y.focus), (None, None));
    let said = bench.log.messages();
    assert!(
        said.iter().any(|m| m.contains("`autofocus` failed")),
        "{said:?}"
    );
    let focused = bench.focused.load(Ordering::SeqCst);
    assert!(focused >= 5, "{focused}");
    // Told not to focus, it doesn't.
    bench.range(json!({"autofocus": false}));
    assert_eq!(bench.focused.load(Ordering::SeqCst), focused);
}

#[test]
fn it_steps_aside_past_fields_with_no_detail_and_finds_each_end_all_the_same() {
    // Bare glass from 250 to 750 µm out along x, 70 µm either side of it: both ends of x,
    // 600 µm out, are in it, so it steps aside, along y, to find them.
    let holes = [
        Area::new(PointUm::new(250.0, -70.0), PointUm::new(750.0, 70.0)),
        Area::new(PointUm::new(-750.0, -70.0), PointUm::new(-250.0, 70.0)),
    ];
    let (x, y) = ([-600.0, 600.0], [-400.0, 400.0]);
    let bench = Bench::new(ended(x, y), &small(), Focusing::Unregistered);
    bench.holed(holes.to_vec(), false);
    let range = bench.range(json!({}));
    ends_near("x", &range.x, x);
    ends_near("y", &range.y, y);
    assert!(
        near(bench.at(), StagePos::default()),
        "back where it started"
    );
}

#[test]
fn a_view_with_too_little_detail_to_follow_is_refused_and_the_stage_put_back() {
    // Detail only within 250 µm of the start, bare glass beyond.
    let (x, y) = ([-2000.0, 2000.0], [-2000.0, 2000.0]);
    let bench = Bench::new(ended(x, y), &small(), Focusing::Unregistered);
    let island = Area::new(PointUm::new(-250.0, -250.0), PointUm::new(250.0, 250.0));
    bench.holed(vec![island], true);
    let said = bench.refused(RANGE_OF_MOTION, json!({}));
    assert!(
        said.contains("too little detail to follow along x"),
        "{said}"
    );
    assert!(near(bench.at(), StagePos::default()), "{:?}", bench.at());
    assert!(bench.record().is_none(), "nothing kept");
}

#[test]
fn a_view_of_bare_glass_is_refused_as_showing_no_move_either_way() {
    let (x, y) = ([-500.0, 500.0], [-500.0, 500.0]);
    let bench = Bench::new(ended(x, y), &small(), Focusing::Unregistered);
    bench.camera.set_specimen(None);
    for id in [RANGE_OF_MOTION, BACKLASH] {
        let said = bench.refused(id, json!({}));
        let none = "no move along x showed in the image, either way";
        assert!(said.contains(none), "{id}: {said}");
        assert!(
            near(bench.at(), StagePos::default()),
            "{id}: {:?}",
            bench.at()
        );
    }
    assert!(bench.record().is_none(), "nothing kept");
}

#[test]
fn a_pattern_fixed_in_the_image_is_no_move_of_the_stage() {
    // Bare glass seen through dust on the optics: registration finds the dust, still, however
    // the stage moves, and sure of it (ADR-0040).
    let dusty = SimCameraSettings {
        optics_dust: 16,
        ..small()
    };
    let (x, y) = ([-500.0, 500.0], [-500.0, 500.0]);
    let bench = Bench::new(ended(x, y), &dusty, Focusing::Unregistered);
    bench.camera.set_specimen(None);
    let said = bench.refused(RANGE_OF_MOTION, json!({}));
    let none = "no move along x showed in the image, either way";
    assert!(said.contains(none), "{said}");
    // Each way, the last move moved it less than a pixel: the dust, still.
    assert_eq!(said.matches("moved it 0.").count(), 2, "{said}");
}

#[test]
fn the_backlash_is_measured_within_a_step_with_the_compensation_off_then_put_back() {
    // x's play is longer than three moves, of 12 µm each: the slack is taken up by a turn,
    // not by a move. It is also longer than the probe's first moves, which go into it.
    let mut config = VirtualStageConfig::default();
    config.axes[0].play_um = 40.0;
    config.axes[1].play_um = 2.5;
    let bench = Bench::new(config, &small(), Focusing::Unregistered);
    let compensating = Backlash {
        x: Um(10.0 * STEP),
        y: Um(-4.0 * STEP),
        z: Um(0.0),
    };
    bench.stage.set_backlash(compensating).unwrap();
    let output = bench.output(BACKLASH, json!({}));
    let measured: MeasuredBacklash = serde_json::from_value(output).unwrap();
    for (name, axis, play) in [("x", &measured.x, 40.0), ("y", &measured.y, 2.5)] {
        let off = (axis.um - play).abs();
        assert!(
            off <= STEP,
            "{name}: {} µm lost, its play {play}: {axis:?}",
            axis.um
        );
        assert_eq!(axis.steps, (play / STEP).round() as i64, "{name}: {axis:?}");
        assert_eq!(axis.turns_um.len(), 4, "{name}: two turns each way");
    }
    assert_eq!(bench.stage.backlash(), compensating, "put back");
    assert!(near(bench.at(), StagePos::default()), "{:?}", bench.at());
    let kept = bench.record().expect("the record kept");
    assert_eq!(kept.backlash, Some(measured));
    assert!(kept.range.is_none());
}

#[test]
fn the_backlash_is_measured_at_the_probes_default_on_a_stage_whose_step_is_longer() {
    // grblHAL's simulator steps 4 µm, as built, and its rounding left the stage where it was
    // for the probe's first move at its default, 2 µm, either way: the run was refused, no
    // move showing (Checkpoint C's step 5). Here a step of 5 µm, which a move of 2 µm doesn't
    // reach either way. The probe starts at a step of the stage's now.
    let mut config = VirtualStageConfig::default();
    for axis in &mut config.axes[..2] {
        axis.steps_per_um = 0.2;
    }
    let bench = Bench::new(config, &small(), Focusing::Unregistered);
    assert_eq!(bench.stage.capabilities().resolution, Um(5.0));
    let (output, summary) = bench.summarised(BACKLASH, json!({}));
    let measured: MeasuredBacklash = serde_json::from_value(output).unwrap();
    for (name, axis) in [("x", &measured.x), ("y", &measured.y)] {
        assert!(axis.um.abs() < 1.0, "{name}: {} µm lost: {axis:?}", axis.um);
        assert_eq!(axis.steps, 0, "{name}: no play: {axis:?}");
        assert_eq!(axis.turns_um.len(), 4, "{name}: two turns each way");
    }
    assert!(summary.starts_with("Turning back, x loses "), "{summary}");
    assert!(!summary.contains("-0.0"), "{summary}");
    assert!(near(bench.at(), StagePos::default()), "{:?}", bench.at());
}

#[test]
fn a_backlash_measured_where_its_focus_failed_says_it_measured_without_focusing() {
    let mut config = VirtualStageConfig::default();
    config.axes[0].play_um = 2.5;
    let bench = Bench::new(config, &small(), Focusing::Fails);
    let (output, summary) = bench.summarised(BACKLASH, json!({}));
    let measured: MeasuredBacklash = serde_json::from_value(output).unwrap();
    assert!((measured.x.um - 2.5).abs() <= STEP, "{:?}", measured.x);
    let failed = "; measured without focusing first, as autofocus failed";
    assert!(summary.ends_with(failed), "{summary}");
    let said = bench.log.messages();
    assert!(
        said.iter().any(|m| m.contains("`autofocus` failed")),
        "{said:?}"
    );
    // Told not to focus, it didn't try, and says nothing of it.
    let (_, summary) = bench.summarised(BACKLASH, json!({"autofocus": false}));
    assert!(summary.starts_with("Turning back, x loses 2."), "{summary}");
    assert!(!summary.contains("focus"), "{summary}");
}

#[test]
fn a_stage_against_its_end_is_said_to_be_and_its_backlash_not_measured() {
    // x starts at its end of travel: the turn up that takes up the slack only drives its
    // motors on while the end holds its carriage, and the image never follows.
    let config = ended([-5000.0, 0.0], [-5000.0, 5000.0]);
    let start = StagePos::default();
    let bench = Bench::new(config, &small(), Focusing::Unregistered);
    let compensating = Backlash {
        x: Um(2.0 * STEP),
        y: Um(0.0),
        z: Um(0.0),
    };
    bench.stage.set_backlash(compensating).unwrap();
    let said = bench.refused(BACKLASH, json!({}));
    let held = "the stage may be against an end of its travel";
    assert!(said.contains(held), "{said}");
    assert_eq!(bench.stage.backlash(), compensating, "put back");
    assert!(near(bench.at(), start), "{:?}", bench.at());
    assert!(bench.record().is_none());
}

#[test]
fn a_run_cancelled_ends_so_and_keeps_nothing() {
    let (x, y) = ([-900.0, 900.0], [-900.0, 900.0]);
    let bench = Bench::new(ended(x, y), &small(), Focusing::Unregistered);
    let id = bench.submit(RANGE_OF_MOTION, json!({}));
    let searching = |job: &Job| job.progress.message.contains("towards its upper end");
    let job = bench.drive(id, searching);
    assert_eq!(job.state, JobState::Running, "{job:?}");
    bench
        .jobs
        .cancel(id, CancelReason::requested("test"))
        .unwrap();
    let job = bench.drive(id, |_| false);
    assert_eq!(job.state, JobState::Cancelled, "{:?}", job.error);
    assert!(bench.record().is_none(), "nothing kept");
}

#[test]
fn recentre_measures_the_range_first_where_none_of_this_stage_is_kept() {
    let (x, y) = ([-400.0, 800.0], [-600.0, 200.0]);
    let bench = Bench::new(ended(x, y), &small(), Focusing::Unregistered);
    // A record of another stage, stale for this one.
    let other = StageId {
        model: "another stage".into(),
        ..bench.stage_id()
    };
    let mut stale = StageCalibration::new(other);
    let made = bench.clock.utc();
    stale.z_direction = Some(ZDirection::new(made, Seen::Up, false));
    stale.save(&*bench.settings).unwrap();
    assert!(bench.record().is_none(), "stale");

    let moved = bench.output(RECENTRE, json!({}));
    let kept = bench.record().expect("measured, and kept for this stage");
    assert_eq!(kept.z_direction, None, "the other stage's parts gone");
    let range = kept.range.expect("measured first");
    ends_near("x", &range.x, x);
    ends_near("y", &range.y, y);
    let (mx, my) = (moved["x"].as_f64().unwrap(), moved["y"].as_f64().unwrap());
    assert!((mx - 200.0).abs() <= range.x.check_um, "{moved}");
    assert!((my + 200.0).abs() <= range.y.check_um, "{moved}");
    assert!(range.recentred.is_some());

    // Measured again only when asked.
    bench.output(RECENTRE, json!({}));
    let again = bench.record().unwrap().range.unwrap();
    assert_eq!(again.made, range.made, "not measured again");
    bench.output(RECENTRE, json!({"measure_again": true}));
    let again = bench.record().unwrap().range.unwrap();
    assert_ne!(again.made, range.made, "measured again");
}

#[test]
fn the_z_direction_keeps_the_users_word_and_what_axis_inverted_z_must_be() {
    let mut config = VirtualStageConfig::default();
    config.axes[2].reversed = true;
    let bench = Bench::new(config, &small(), Focusing::Unregistered);
    // The app moves z up, and the user sees the stage go down.
    let before = bench.stage.truth().position.z.0;
    bench.move_z(100.0);
    let after = bench.stage.truth().position.z.0;
    assert!(after < before - 99.0, "{before} to {after}: down");
    // Their word is needed, before it runs.
    let said = bench.refused_before(Z_DIRECTION, json!({}));
    assert!(
        said.contains("seen: say which way the stage went"),
        "{said}"
    );
    let (output, summary) = bench.summarised(Z_DIRECTION, json!({"seen": "down"}));
    let kept: ZDirection = serde_json::from_value(output).unwrap();
    assert_eq!(
        (kept.seen, kept.was_inverted, kept.inverted),
        (Seen::Down, false, true)
    );
    assert!(kept.must_change());
    // Said in words, as the wizard says its first answer, naming no setting.
    assert_eq!(
        summary,
        "z went down for a move up, so the stage's z must be inverted for a move up to go up"
    );
    assert_eq!(bench.record().unwrap().z_direction, Some(kept));
    assert!(
        near(bench.at(), StagePos::new(Um(0.0), Um(0.0), Um(100.0))),
        "moved nothing"
    );

    // Once the app has set `axis_inverted.z`, a move up is seen to go up, and that is kept.
    let owner = OwnerId::new(STAGE_OWNER).unwrap();
    let inverted = stored(json!({"backlash_steps": {}, "axis_inverted": {"z": true}}));
    bench.settings.save(&owner, inverted).unwrap();
    let (output, summary) = bench.summarised(Z_DIRECTION, json!({"seen": "up"}));
    let kept: ZDirection = serde_json::from_value(output).unwrap();
    assert_eq!(
        (kept.seen, kept.was_inverted, kept.inverted),
        (Seen::Up, true, true)
    );
    assert!(!kept.must_change());
    assert_eq!(
        summary,
        "z went up for a move up, so the stage's z is still inverted: a move up goes up"
    );
}
