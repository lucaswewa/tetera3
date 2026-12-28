//! The background, measured and tested on the simulator's frames, on the detection's
//! defaults: clear glass; a stain, a picture laid once on the glass, so that a field shows as
//! much of it as a test asks; and the model's tissue. Then `background_detection`, as the
//! server runs it, on an instrument of the tests' own on the system's clock. Each test waits
//! for what it looks for, never for a time.

use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tetera_calibration::Setup;
use tetera_calibration::background::{self, Background, Detection, Detector, Verdict};
use tetera_ext_api::core::{
    Cancel, Clock, Frame, Id, PixelFormat, PixelView, StagePos, SystemClock, Um,
};
use tetera_ext_api::data::{MemoryStore, Project, Store};
use tetera_ext_api::hal::camera::{Camera, CameraConfig};
use tetera_ext_api::hal::fake::FakeCamera;
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{Job, JobService, JobState};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{MemorySettings, Values};
use tetera_ext_api::workflow::fake::MemoryLog;
use tetera_ext_api::workflow::{Device, Devices, Instrument, Request, Workflow, Workflows, run};
use tetera_ext_api::{About, Registrar, extension};
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_sample::{
    GlassConfig, Layout, Options, Picture, SlideImage, Specimen, SpecimenConfig, Surface,
    TissueConfig,
};
use tetera_sim_stage::{VirtualStage, VirtualStageConfig};
use tetera_wf_calibration::EXTENSION;
use tetera_wf_calibration::background::ID;

/// How long a test waits for a job, a frame or the stage, in real time, before it fails:
/// long, for a machine that builds while it tests.
const SAFETY: Duration = Duration::from_secs(120);

/// The stain's half-width on the slide, µm: it lies from −200 to 200 µm each way.
const STAIN: f64 = 200.0;

/// Where the glass is, well away from the stain, µm.
const GLASS: f64 = 1_000.0;

fn values(json: Value) -> Values {
    match json {
        Value::Object(values) => values,
        other => panic!("settings are an object, not {other}"),
    }
}

/// The calibration's workflows, as the server installs the extension.
fn workflows() -> Vec<Arc<dyn Workflow>> {
    let mut registrar = Registrar::new();
    let about = About::new(EXTENSION, "tetera-wf-calibration", Version::new(0, 1, 0));
    let register = extension::from_fn(about, tetera_wf_calibration::register);
    registrar.install(&register).unwrap();
    let registry = registrar.workflows();
    vec![
        registry
            .find(ID)
            .expect("`background_detection` is registered"),
    ]
}

/// An instrument of `camera`, and `stage` if there is one, on the system's clock.
struct Bench {
    camera: Arc<dyn Camera>,
    stage: Option<Arc<VirtualStage>>,
    settings: Arc<MemorySettings>,
    jobs: FakeJobService,
    instrument: Instrument,
    project: Id<Project>,
}

impl Bench {
    fn new(camera: Arc<dyn Camera>, stage: Option<Arc<VirtualStage>>) -> Bench {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let store = Arc::new(MemoryStore::new(clock.clone()));
        let project = store.ensure_project("Bench").unwrap().id;
        let settings = Arc::new(MemorySettings::new());
        let mut devices = Devices::new().with(Device::Camera(camera.clone()));
        if let Some(stage) = &stage {
            devices = devices.with(Device::Stage(stage.clone()));
        }
        let log = Arc::new(MemoryLog::new());
        let instrument = Instrument::new(store, settings.clone(), Arc::new(workflows()), log)
            .with_devices(devices);
        Bench {
            camera,
            stage,
            settings,
            jobs: FakeJobService::new(clock),
            instrument,
            project,
        }
    }

    /// The simulator, as `settings` make it, its exposure set so that its frames are about
    /// two fifths of full scale on average.
    fn sim(settings: &SimCameraSettings) -> (Bench, Arc<VirtualCamera>) {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let stage = VirtualStage::new(clock.clone(), VirtualStageConfig::default()).unwrap();
        let stage = Arc::new(stage);
        let sim = VirtualCamera::new(clock, Rig::stage(stage.clone()), settings).unwrap();
        let sim = Arc::new(sim);
        let bench = Bench::new(sim.clone(), Some(stage));
        bench.go(GLASS, 0.0);
        expose(&*sim);
        (bench, sim)
    }

    /// Moves the stage so that the middle of the view is at (`x`, `y`) µm, and waits there.
    fn go(&self, x: f64, y: f64) {
        let stage = self.stage.as_ref().expect("a stage");
        stage
            .move_to(StagePos::new(Um(x), Um(y), Um(0.0)), None)
            .unwrap();
        stage.wait(SAFETY, &Cancel::new()).unwrap();
    }

    fn frame(&self) -> Frame {
        self.camera.snap(SAFETY, &Cancel::new()).unwrap()
    }

    fn setup(&self) -> Setup {
        Setup::of(&*self.camera, None).unwrap()
    }

    /// The background of the view, on the detection's defaults.
    fn measure(&self) -> Background {
        let made = SystemClock::new().utc();
        Background::measure(&self.frame(), self.setup(), made, Detection::default()).unwrap()
    }

    /// A run of `background_detection` with `settings`, once it has ended.
    fn detect(&self, settings: Value) -> Job {
        let request = Request::new(ID, self.project, "test").with_settings(values(settings));
        let job = run::submit(&self.jobs, &self.instrument, request).unwrap();
        match self.jobs.wait(job.id, SAFETY, &Cancel::new()) {
            Ok(job) => job,
            Err(e) => panic!("job {} didn't end: {e}", job.id),
        }
    }

    /// The background, as it is kept.
    fn kept(&self) -> Option<Background> {
        tetera_calibration::load::<Background>(&*self.settings).unwrap()
    }
}

/// The mean of `frame`'s samples, as a share of full scale.
fn mean(frame: &Frame) -> f64 {
    let layout = frame.layout();
    let bits = layout.format.significant_bits().unwrap_or(16);
    let full = f64::from((1u32 << bits) - 1);
    let (mut sum, mut n) = (0.0, 0u64);
    for y in 0..layout.height {
        for v in frame.samples_u16(y) {
            sum += f64::from(v);
            n += 1;
        }
    }
    sum / n as f64 / full
}

/// Sets `camera`'s exposure so that its frames' mean is about 0.4 of full scale.
fn expose(camera: &dyn Camera) {
    let mut exposure_ms = 2.0;
    for _ in 0..6 {
        let config = CameraConfig {
            exposure: Duration::from_secs_f64(exposure_ms / 1e3),
            gain: Some(1.0),
            ..camera.config()
        };
        camera.configure(&config).unwrap();
        let level = mean(&camera.snap(SAFETY, &Cancel::new()).unwrap());
        if (level - 0.4).abs() < 0.04 {
            return;
        }
        exposure_ms = (exposure_ms * 0.4 / level.max(0.01)).clamp(0.05, 1_000.0);
    }
    panic!("the exposure didn't settle near 0.4 of full scale");
}

/// The simulator, small, on clear glass.
fn glass() -> SimCameraSettings {
    SimCameraSettings {
        width: 640,
        height: 480,
        specimen: SpecimenConfig::Glass(GlassConfig::default()),
        ..SimCameraSettings::default()
    }
}

/// A stain, 400 µm square and centred on the slide's origin, laid once on clear glass: a
/// checker of two of eosin's and haematoxylin's colours, 4 µm a square, so that every
/// cell of a field that shows it is textured and coloured.
fn stain() -> Arc<dyn Specimen> {
    let side = (2.0 * STAIN) as u32;
    let mut rgb = Vec::with_capacity(3 * (side * side) as usize);
    for y in 0..side {
        for x in 0..side {
            let dark = (x / 4 + y / 4) % 2 == 0;
            rgb.extend_from_slice(if dark {
                &[120, 50, 150]
            } else {
                &[235, 160, 205]
            });
        }
    }
    let picture = Picture::new(side, side, rgb).unwrap();
    let slide = SlideImage::new(
        picture,
        1.0,
        Layout::Once,
        Surface::default(),
        &Options::cpu(),
    );
    Arc::new(slide.unwrap())
}

/// The share of the view's width that the stain covers, as the simulator says it frames
/// the slide now, the view lying across the stain's right edge.
fn stained(sim: &VirtualCamera) -> f64 {
    let view = sim.truth().unwrap().view;
    let width = f64::from(view.width) * view.pixel;
    ((STAIN - view.origin.x) / width).clamp(0.0, 1.0)
}

/// Moves the view across the stain's right edge, so that the stain covers `share` of its
/// width, the whole of its height.
fn straddle(bench: &Bench, sim: &VirtualCamera, share: f64) {
    let view = sim.truth().unwrap().view;
    let width = f64::from(view.width) * view.pixel;
    bench.go(STAIN + width / 2.0 - share * width, 0.0);
    let now = stained(sim);
    assert!(
        (now - share).abs() < 0.01,
        "the stain covers {now} of the view, not {share}"
    );
}

fn texture() -> Detection {
    Detection::default()
}

fn colour() -> Detection {
    Detection {
        detector: Detector::Colour,
        ..Detection::default()
    }
}

fn test(background: &Background, frame: &Frame, detection: Detection) -> Verdict {
    background.test(frame, &detection).unwrap()
}

#[test]
fn the_glass_is_background_and_the_stain_sample_by_either_detector_by_its_share() {
    let (bench, sim) = Bench::sim(&glass());
    sim.set_specimen(Some(stain()));
    let background = bench.measure();
    assert_eq!(
        (background.binning, background.width, background.height),
        (2, 320, 240)
    );
    assert_eq!(background.cells.len(), 64);
    assert!(!background.monochrome);

    // Clear glass elsewhere on the slide: background, by either detector.
    for (x, y) in [(GLASS, 0.0), (-GLASS, 700.0), (300.0, -2_000.0)] {
        bench.go(x, y);
        let frame = bench.frame();
        for detection in [texture(), colour()] {
            let verdict = test(&background, &frame, detection);
            assert!(!verdict.sample, "at ({x}, {y}): {verdict}");
            assert!(verdict.coverage < 5.0, "at ({x}, {y}): {verdict}");
        }
    }

    // All stain: sample.
    bench.go(0.0, 0.0);
    let frame = bench.frame();
    for detection in [texture(), colour()] {
        let verdict = test(&background, &frame, detection);
        assert!(verdict.sample && verdict.coverage > 90.0, "{verdict}");
    }

    // Two and a half of the grid's eight columns stained, 31 %: sample. The texture is
    // found in the three columns the stain reaches into, and the colour where it is.
    straddle(&bench, &sim, 2.5 / 8.0);
    let frame = bench.frame();
    let by_texture = test(&background, &frame, texture());
    assert!(by_texture.sample, "{by_texture}");
    assert!((30.0..=45.0).contains(&by_texture.coverage), "{by_texture}");
    let by_colour = test(&background, &frame, colour());
    assert!(by_colour.sample, "{by_colour}");
    assert!((25.0..=40.0).contains(&by_colour.coverage), "{by_colour}");

    // Half a column, 6 %: background, by either.
    straddle(&bench, &sim, 0.5 / 8.0);
    let frame = bench.frame();
    for detection in [texture(), colour()] {
        let verdict = test(&background, &frame, detection);
        assert!(!verdict.sample, "{verdict}");
        assert!((1.0..=15.0).contains(&verdict.coverage), "{verdict}");
    }
}

/// The share of the view that holds `specimen`, as its ground truth draws it: its pixels
/// that let less than nine tenths of any colour through.
fn truly_stained(sim: &VirtualCamera, specimen: &dyn Specimen) -> f64 {
    let drawn = specimen.render(&sim.truth().unwrap().view).unwrap();
    let stained = (drawn.rgb.iter())
        .filter(|pixel| pixel.iter().any(|&share| share < 0.9))
        .count();
    100.0 * stained as f64 / drawn.rgb.len() as f64
}

#[test]
fn the_models_tissue_is_found_where_it_lies_and_its_gaps_are_background_on_the_defaults() {
    // The simulator's own sensor, 1,600 × 1,200: binned by 4, an even number on its
    // mosaic, to 400 × 300.
    let settings = SimCameraSettings {
        specimen: SpecimenConfig::Glass(GlassConfig::default()),
        ..SimCameraSettings::default()
    };
    let (bench, sim) = Bench::sim(&settings);
    let background = bench.measure();
    assert_eq!(
        (background.binning, background.width, background.height),
        (4, 400, 300)
    );
    let tissue = SpecimenConfig::Tissue(TissueConfig::default());
    let tissue = tissue.build_with(&Options::cpu()).unwrap();
    sim.set_specimen(Some(tissue.clone()));
    // The model's section has gaps of bare glass wider than a field: each field is judged
    // against what its ground truth says it shows.
    let (mut dense, mut bare) = (0, 0);
    for (x, y) in [
        (0.0, 0.0),
        (500.0, 500.0),
        (2_500.0, 0.0),
        (2_500.0, -1_200.0),
        (0.0, -1_200.0),
        (-3_000.0, -3_000.0),
        (-7_000.0, 4_000.0),
        (6_000.0, -5_000.0),
        (10_000.0, 10_000.0),
    ] {
        bench.go(x, y);
        let frame = bench.frame();
        let truth = truly_stained(&sim, &*tissue);
        let by_texture = test(&background, &frame, texture());
        let by_colour = test(&background, &frame, colour());
        let at = format!("at ({x}, {y}), {truth:.0} % stained");
        // The colour is found where the stain is; the texture in every cell it reaches.
        assert!(
            (by_colour.coverage - truth).abs() <= 8.0,
            "{at}: {by_colour}"
        );
        assert!(by_texture.coverage >= truth - 8.0, "{at}: {by_texture}");
        if truth == 0.0 {
            bare += 1;
            assert!(
                !by_texture.sample && by_texture.coverage < 2.0,
                "{at}: {by_texture}"
            );
            assert!(
                !by_colour.sample && by_colour.coverage < 2.0,
                "{at}: {by_colour}"
            );
        }
        if truth > 50.0 {
            dense += 1;
            assert!(
                by_texture.sample && by_colour.sample,
                "{at}: {by_texture}; {by_colour}"
            );
        }
    }
    assert!(
        dense >= 2 && bare >= 1,
        "{dense} dense fields and {bare} bare: move the fields"
    );
}

#[test]
fn background_detection_keeps_the_background_of_an_empty_view() {
    let (bench, sim) = Bench::sim(&glass());
    sim.set_specimen(Some(stain()));
    let job = bench.detect(json!({}));
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let result = job.result.as_ref().unwrap();
    let kept = bench.kept().expect("the background is kept");
    assert_eq!(kept.setup, bench.setup());
    assert_eq!(kept.detection, Detection::default());
    assert_eq!(
        background::current(&*bench.settings, &bench.setup()).unwrap(),
        Some(kept.clone())
    );
    let summary = &result.summary;
    let said = "Measured the background over 320 × 240 binned pixels; the empty view tests as \
                background: ";
    assert!(summary.starts_with(said), "{summary}");
    assert!(
        summary.ends_with(" % of the field by its texture, no more than 25 %"),
        "{summary}"
    );
    let output = &result.output;
    assert_eq!(output["binning"], 2);
    assert_eq!(output["verdict"]["sample"], false);
    assert_eq!(
        output["detection"],
        json!({"detector": "texture", "tolerance": 7.0, "coverage": 25.0})
    );

    // The stain, tested against it: sample.
    straddle(&bench, &sim, 2.5 / 8.0);
    let verdict = test(&kept, &bench.frame(), kept.detection);
    assert!(verdict.sample, "{verdict}");
}

#[test]
fn background_detection_keeps_what_its_settings_detect_with() {
    let (bench, _) = Bench::sim(&glass());
    let job = bench.detect(json!({"detector": "colour", "tolerance": 9, "coverage": 40}));
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let detection = bench.kept().unwrap().detection;
    assert_eq!(
        detection,
        Detection {
            detector: Detector::Colour,
            tolerance: 9.0,
            coverage: 40.0
        }
    );
    let summary = &job.result.as_ref().unwrap().summary;
    assert!(
        summary.ends_with("by its colour, no more than 40 %"),
        "{summary}"
    );
}

#[test]
fn a_view_that_shows_a_sample_is_refused_and_nothing_is_kept() {
    let (bench, sim) = Bench::sim(&glass());
    sim.set_specimen(Some(stain()));
    straddle(&bench, &sim, 2.5 / 8.0);
    let job = bench.detect(json!({}));
    assert_eq!(job.state, JobState::Failed);
    let said = &job.error.as_ref().unwrap().message;
    assert!(
        said.starts_with("the view isn't empty: tested against itself, it shows sample: "),
        "{said}"
    );
    assert!(
        said.ends_with("move to a clear part of the slide, and measure the background again"),
        "{said}"
    );
    assert_eq!(bench.kept(), None);
}

#[test]
fn a_dark_view_is_refused_saying_what_to_do() {
    let off = SimCameraSettings {
        light_intensity: 0.0,
        ..glass()
    };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let stage = Arc::new(VirtualStage::new(clock.clone(), VirtualStageConfig::default()).unwrap());
    let sim = Arc::new(VirtualCamera::new(clock, Rig::stage(stage.clone()), &off).unwrap());
    let bench = Bench::new(sim, Some(stage));
    let job = bench.detect(json!({}));
    assert_eq!(job.state, JobState::Failed);
    let said = &job.error.as_ref().unwrap().message;
    assert!(
        said.starts_with("the view is too dark to measure: "),
        "{said}"
    );
    assert!(
        said.ends_with("turn the light on, or set the camera's exposure first"),
        "{said}"
    );
    assert_eq!(bench.kept(), None);
}

#[test]
fn a_grey_cameras_background_varies_in_its_lightness_alone_and_has_no_colour_detector() {
    // The HAL's fake, binned and grey: its ramp of a test pattern varies in lightness.
    let fake = FakeCamera::new(Arc::new(SystemClock::new()), 30.0);
    let grey = CameraConfig {
        mode: 1,
        format: PixelFormat::Mono8,
        ..fake.config()
    };
    fake.configure(&grey).unwrap();
    let bench = Bench::new(Arc::new(fake), None);
    let job = bench.detect(json!({"detector": "colour"}));
    assert_eq!(job.state, JobState::Failed);
    let said = &job.error.as_ref().unwrap().message;
    assert_eq!(
        said,
        "a monochrome camera sees no colour: detect the sample by its texture"
    );

    let job = bench.detect(json!({}));
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let kept = bench.kept().unwrap();
    assert!(kept.monochrome);
    assert_eq!((kept.binning, kept.width, kept.height), (1, 320, 240));
    for colourless in [kept.field.means, kept.field.deviations, kept.texture] {
        assert!(colourless[0] > 0.0, "{colourless:?}");
    }
    assert_eq!(kept.field.means[1..], [0.0, 0.0]);
}

#[test]
fn settings_out_of_range_are_refused_before_the_run() {
    let (bench, _) = Bench::sim(&glass());
    for wrong in [
        json!({"tolerance": 0}),
        json!({"coverage": 101}),
        json!({"detector": "shape"}),
        json!({"stray": 1}),
    ] {
        let request = Request::new(ID, bench.project, "test").with_settings(values(wrong.clone()));
        let refused = run::submit(&bench.jobs, &bench.instrument, request);
        assert!(refused.is_err(), "{wrong}");
    }
    assert_eq!(bench.kept(), None);
}
