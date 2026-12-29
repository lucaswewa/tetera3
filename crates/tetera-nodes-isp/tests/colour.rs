//! `white_balance` and `colour_matrix` on the simulator, in process, as the server installs
//! them: the simulated camera with P3.08's crosstalk, its colour chart on the slide, on the
//! simulated stage, lit by a light the instrument drives, through a 10× objective; the ISP
//! attached, its steps run as the live view runs them. On the glass beside the chart, the
//! colours balanced to 1 %; on the chart, every patch within ΔE00 3 of its reference after
//! the matrix; each part taken out, off, the other staying on; `white_balance` refused in the
//! dark, and `colour_matrix` where it can't fit one. Each wait is for a job to end, never for
//! a time, and no time taken is asserted.

use serde_json::{Value as Json, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tetera_ext_api::core::frame::{BayerPattern, Channel};
use tetera_ext_api::core::geometry::StagePos;
use tetera_ext_api::core::{Cancel, Clock, ErrorKind, Id, SystemClock, Um};
use tetera_ext_api::data::{MemoryStore, Project, Store};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::FakeIllumination;
use tetera_ext_api::hal::illumination::Illumination;
use tetera_ext_api::hal::objective::{ManualTurret, ObjectiveTurret, mitutoyo_plan_apo};
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{Job, JobService, JobState};
use tetera_ext_api::node::node::run_once;
use tetera_ext_api::node::{AnyImage, Channels, Context as NodeContext, Image, Sites, Value};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{MemorySettings, SettingsStore, Values};
use tetera_ext_api::workflow::fake::MemoryLog;
use tetera_ext_api::workflow::{Device, Devices, Instrument, Request, run};
use tetera_ext_api::{About, Registrar, extension};
use tetera_imaging::colour::colorimetry::delta_e00_srgb;
use tetera_nodes_isp::colour::{
    self, BALANCE_NODE, CHART, ColourMatrixTaken, MATRIX_NODE, WhiteBalanceTaken,
};
use tetera_nodes_isp::{Isp, dark};
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_stage::{VirtualStage, VirtualStageConfig};

/// How long a test waits for a job, in real time, before it fails: long, for a machine that
/// builds while it tests.
const SAFETY: Duration = Duration::from_secs(300);

/// The light's channel that lights the slide.
const CHANNEL: &str = "transmitted";

/// P3.08's colour sensor: each colour of the mosaic sees some of the others' light.
const CROSSTALK: [[f32; 3]; 3] = [[0.82, 0.15, 0.03], [0.08, 0.84, 0.08], [0.03, 0.17, 0.80]];

/// Beside the chart, µm: bare glass.
const GLASS: (f64, f64) = (2_000.0, 0.0);

/// From one patch's middle to the next's, µm: the simulator's chart's.
const PITCH: f64 = 180.0;

/// A sensor smaller than the simulator's own, its colour conditions on, its colour chart on
/// the slide about the origin: a patch, 150 µm across, fills most of its view at 10×.
fn chart() -> SimCameraSettings {
    SimCameraSettings {
        width: 640,
        height: 480,
        crosstalk: CROSSTALK,
        specimen: serde_json::from_value(json!({"kind": "colour_chart"})).unwrap(),
        ..SimCameraSettings::default()
    }
}

/// A folder of the test's own, taken away when it is dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("tetera-nodes-isp-colour-{}-{n}", std::process::id());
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

/// The simulator, with the ISP installed and attached.
struct Bench {
    light: Arc<FakeIllumination>,
    camera: Arc<VirtualCamera>,
    stage: Arc<VirtualStage>,
    isp: Arc<Isp>,
    registrar: Registrar,
    project: Id<Project>,
    jobs: FakeJobService,
    instrument: Instrument,
    _folder: Scratch,
}

impl Bench {
    /// The simulator, of `settings`, the 10× in place: with the stage in the instrument if
    /// `staged`, the camera on it either way.
    fn new(settings: &SimCameraSettings, staged: bool) -> Bench {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let stage = VirtualStage::new(clock.clone(), VirtualStageConfig::default()).unwrap();
        let stage = Arc::new(stage);
        let light = Arc::new(FakeIllumination::new(clock.clone()));
        let lit: Arc<dyn Illumination> = light.clone();
        let turret = ManualTurret::new("by hand", mitutoyo_plan_apo()).unwrap();
        turret.select("10x").unwrap();
        let turret: Arc<dyn ObjectiveTurret> = Arc::new(turret);
        let rig = Rig {
            light: Some((lit, CHANNEL.to_owned())),
            turret: Some(turret.clone()),
            ..Rig::stage(stage.clone())
        };
        let camera = Arc::new(VirtualCamera::new(clock.clone(), rig, settings).unwrap());
        let folder = Scratch::new();
        let store: Arc<dyn SettingsStore> = Arc::new(MemorySettings::new());
        let sets = tetera_store::calibration::open(&folder.0, store.clone(), clock.clone());
        let isp = Arc::new(Isp::new(sets.unwrap()));
        let mut registrar = Registrar::new();
        let about = About::new(
            tetera_nodes_isp::EXTENSION,
            "The ISP",
            Version::new(0, 1, 0),
        );
        let register = tetera_nodes_isp::register_with(isp.clone());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        let data = Arc::new(MemoryStore::new(clock.clone()));
        let project = data.ensure_project("Bench").unwrap().id;
        let mut devices = Devices::new()
            .with(Device::Objective(turret))
            .with(Device::Illumination(light.clone()))
            .with(Device::Camera(camera.clone()));
        if staged {
            devices = devices.with(Device::Stage(stage.clone()));
        }
        isp.attach(&devices);
        let workflows = Arc::new(registrar.workflows().clone());
        let instrument = Instrument::new(data, store, workflows, Arc::new(MemoryLog::new()))
            .with_devices(devices);
        Bench {
            light,
            camera,
            stage,
            isp,
            registrar,
            project,
            jobs: FakeJobService::new(clock),
            instrument,
            _folder: folder,
        }
    }

    /// Switches the light on, at full, or off.
    fn light(&self, on: bool) {
        match on {
            true => {
                self.light.set_level(CHANNEL, 1.0).unwrap();
                self.light.on(CHANNEL).unwrap();
            }
            false => self.light.off(CHANNEL).unwrap(),
        }
    }

    /// The stage at (`x`, `y`), µm, and still.
    fn go(&self, (x, y): (f64, f64)) {
        let to = StagePos::new(Um(x), Um(y), Um(0.0));
        self.stage.move_to(to, None).unwrap();
        self.stage.wait(SAFETY, &Cancel::new()).unwrap();
    }

    /// A run of the workflow `id` with `settings`, once it has ended.
    fn run(&self, id: &str, settings: Json) -> Job {
        let Json::Object(values) = settings else {
            panic!("settings are an object")
        };
        let request = Request::new(id, self.project, "test").with_settings(values as Values);
        let job = run::submit(&self.jobs, &self.instrument, request).unwrap();
        (self.jobs.wait(job.id, SAFETY, &Cancel::new()))
            .unwrap_or_else(|e| panic!("{id} didn't end: {e}"))
    }

    /// A run of `id` with `settings`, which succeeded: what it gave.
    fn ran<T: serde::de::DeserializeOwned>(&self, id: &str, settings: Json) -> T {
        let job = self.run(id, settings);
        assert_eq!(job.state, JobState::Succeeded, "{id}: {:?}", job.error);
        serde_json::from_value(job.result.unwrap().output).unwrap()
    }

    /// The message a run of `id` with `settings` failed with, as invalid.
    fn refused(&self, id: &str, settings: Json) -> String {
        let job = self.run(id, settings);
        assert_eq!(job.state, JobState::Failed, "{:?}", job.result);
        let error = job.error.unwrap();
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{}", error.message);
        error.message
    }

    /// `frame` through the ISP's node `node`, of `params`, on the CPU, as the live view runs
    /// it.
    fn through(&self, node: &str, params: Json, frame: &Value) -> Value {
        let nodes = self.registrar.nodes();
        let node = nodes.find(node, None).unwrap();
        let out = run_once(&**node, &params, &NodeContext::cpu(), &[frame]).unwrap();
        out.into_iter().next().unwrap()
    }

    /// A frame, snapped as the camera is set, less its dark and white-balanced, as the live
    /// view's steps run before demosaicing.
    fn balanced(&self) -> Value {
        let frame = self.camera.snap(SAFETY, &Cancel::new()).unwrap();
        let frame = Value::from_frame(&frame).unwrap();
        let less = self.through(dark::NODE, json!({}), &frame);
        assert_ne!(less, frame, "a dark applies");
        self.through(BALANCE_NODE, json!({}), &less)
    }
}

/// Each colour's mean over the sites of `frame`, a mosaic, within `half` of its middle each
/// way: all of it where `half` is none.
fn colours(frame: &Value, half: Option<u32>) -> [f64; 3] {
    let Value::Raw(mosaic) = frame else {
        panic!("a mosaic, not {}", frame.port_type())
    };
    let Sites::U16(sites) = mosaic.sites() else {
        panic!("words")
    };
    let pattern: BayerPattern = mosaic.pattern();
    let (w, h) = (sites.width(), sites.height());
    let (x0, x1, y0, y1) = match half {
        Some(half) => (w / 2 - half, w / 2 + half, h / 2 - half, h / 2 + half),
        None => (0, w, 0, h),
    };
    let mut sums = [0.0; 3];
    let mut counts = [0.0; 3];
    for y in y0..y1 {
        let row = sites.row(y);
        for x in x0..x1 {
            let c = match pattern.channel_at(x, y) {
                Channel::Red => 0,
                Channel::Blue => 2,
                _ => 1,
            };
            sums[c] += f64::from(row[x as usize]);
            counts[c] += 1.0;
        }
    }
    std::array::from_fn(|c| sums[c] / counts[c])
}

/// How far apart `c`'s colours are: the largest over the least, less 1.
fn spread(c: [f64; 3]) -> f64 {
    let most = c.iter().copied().fold(f64::MIN, f64::max);
    let least = c.iter().copied().fold(f64::MAX, f64::min);
    most / least - 1.0
}

#[test]
fn on_glass_balanced_to_1_percent_and_on_the_chart_true_to_its_references_after_the_matrix() {
    let bench = Bench::new(&chart(), true);
    // A dark at the camera's own exposure, so that the live view's frames are less it.
    bench.light(false);
    let job = bench.run(dark::ID, json!({"frames": 4}));
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    bench.light(true);

    // On the glass beside the chart: the crosstalk's colours, warm, not grey.
    bench.go(GLASS);
    let before = colours(&bench.balanced(), None);
    assert!(spread(before) > 0.3, "unbalanced: {before:?}");
    let taken: WhiteBalanceTaken = bench.ran(colour::WHITE_BALANCE, json!({}));
    let [r, g, b] = taken.gains.unwrap();
    assert!(g == 1.0 && r > 1.0 && b > 1.5, "{:?}", taken.gains);
    let report = taken.report.unwrap();
    assert!(spread(report.balanced) < 0.01, "{report:?}");
    // The live view's step balances each frame from now: to 1 %.
    let after = colours(&bench.balanced(), None);
    assert!(spread(after) < 0.01, "{before:?} balanced to {after:?}");

    // The chart's middle in the view: the matrix, fitted, and the camera left as it was.
    let config = bench.camera.config();
    bench.go((0.0, 0.0));
    let taken: ColourMatrixTaken = bench.ran(colour::COLOUR_MATRIX, json!({}));
    assert_eq!(bench.camera.config(), config);
    let position = bench.stage.reading().unwrap().position;
    assert_eq!(
        (position.x, position.y),
        (Um(0.0), Um(0.0)),
        "back where it began"
    );
    let report = taken.report.unwrap();
    assert_eq!(report.pixel_um, Some(0.24), "through the 10×");
    assert!(report.matrix_error.max < 3.0, "{:?}", report.matrix_error);
    assert!(
        report.white_balance_error.mean > 2.0 * report.matrix_error.mean,
        "the crosstalk shows without it: {report:?}"
    );

    // Through the live view's steps, every patch true to its reference: ΔE00 under 3.
    let half = report.measured_pixels / 2;
    let mut measured = Vec::new();
    for j in 0..4 {
        for i in 0..6 {
            bench.go(((f64::from(i) - 2.5) * PITCH, (f64::from(j) - 1.5) * PITCH));
            let means = colours(&bench.balanced(), Some(half));
            let pixel = Image::new(
                1,
                1,
                Channels::Three,
                means.map(|v| v.round() as u16).to_vec(),
            );
            let pixel: Value = pixel.unwrap().into();
            let matrixed = bench.through(MATRIX_NODE, json!({"significant_bits": 12}), &pixel);
            let Value::Image(AnyImage::U16(out)) = matrixed else {
                panic!("words")
            };
            let out = out.samples();
            measured.push([out[0], out[1], out[2]].map(f64::from));
        }
    }
    let white = measured[18].iter().sum::<f64>() / 3.0;
    let scale = 0.9 / white;
    for (k, colour) in measured.iter().enumerate() {
        let colour = colour.map(|v| v * scale);
        let error = delta_e00_srgb(colour, CHART[k]);
        assert!(
            error < 3.0,
            "patch {k}: {colour:?} for {:?}, {error:.2}",
            CHART[k]
        );
    }

    // Each part taken out is off, and the other stays on.
    let red = Image::new(1, 1, Channels::Three, vec![1_000u16, 100, 100]).unwrap();
    let red: Value = red.into();
    let matrixed = bench.through(MATRIX_NODE, json!({}), &red);
    assert_ne!(matrixed, red, "on");
    let out: WhiteBalanceTaken = bench.ran(colour::WHITE_BALANCE, json!({"take_out": true}));
    assert!(out.gains.is_none());
    let frame = Value::from_frame(&bench.camera.snap(SAFETY, &Cancel::new()).unwrap()).unwrap();
    assert_eq!(bench.through(BALANCE_NODE, json!({}), &frame), frame, "off");
    assert_eq!(
        bench.through(MATRIX_NODE, json!({}), &red),
        matrixed,
        "still on"
    );
    let out: ColourMatrixTaken = bench.ran(colour::COLOUR_MATRIX, json!({"take_out": true}));
    assert!(out.matrix.is_none());
    assert_eq!(bench.through(MATRIX_NODE, json!({}), &red), red, "off");
}

#[test]
fn each_is_refused_in_the_dark_without_a_white_balance_or_a_stage_or_off_the_charts_middle() {
    let bench = Bench::new(&chart(), true);
    bench.go(GLASS);
    let refused = bench.refused(colour::WHITE_BALANCE, json!({"frames": 1}));
    assert!(refused.contains("the light is off"), "{refused}");
    bench.light(true);
    let refused = bench.refused(colour::COLOUR_MATRIX, json!({"frames": 1}));
    assert!(refused.contains("has no white balance"), "{refused}");
    let _: WhiteBalanceTaken = bench.ran(colour::WHITE_BALANCE, json!({"frames": 2}));
    // A pitch off the chart's middle: each patch measured is its neighbour.
    bench.go((PITCH, 0.0));
    let refused = bench.refused(colour::COLOUR_MATRIX, json!({"frames": 1}));
    assert!(refused.contains("centre the chart's middle"), "{refused}");
    let position = bench.stage.reading().unwrap().position;
    assert_eq!(
        (position.x, position.y),
        (Um(PITCH), Um(0.0)),
        "back where it began"
    );
    let sets = bench.isp.calibrations().sets();
    assert!(
        sets.sets
            .iter()
            .all(|set| set.versions.iter().all(|v| v.colour_matrix.is_none()))
    );
    // A set whose white balance is taken out has none either.
    let _: WhiteBalanceTaken = bench.ran(colour::WHITE_BALANCE, json!({"take_out": true}));
    let refused = bench.refused(colour::COLOUR_MATRIX, json!({"frames": 1}));
    assert!(refused.contains("has no white balance"), "{refused}");
    // Without a stage, it can't walk the chart.
    let unstaged = Bench::new(&chart(), false);
    unstaged.light(true);
    let refused = unstaged.refused(colour::COLOUR_MATRIX, json!({"frames": 1}));
    assert!(refused.contains("has no stage"), "{refused}");
}
