//! `dark` and `flat` on the simulator, in process, as the server installs them: the simulated
//! camera on the simulated stage, lit by a light the instrument drives, on the system's
//! clock; the ISP attached to them, its steps run as the live view runs them. Darks in the
//! light are refused, and those in the dark subtract the sensor's offset; a flat in too
//! little light, or too much, is refused, and one in the right light evens the field once
//! its dark is taken, whichever comes first. Each wait is for a job to end, never for a
//! time, and no time taken is asserted.

use serde_json::{Value as Json, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tetera_ext_api::core::{Cancel, Clock, ErrorKind, Id, SystemClock};
use tetera_ext_api::data::{MemoryStore, Project, Store};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::FakeIllumination;
use tetera_ext_api::hal::illumination::Illumination;
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{Job, JobService, JobState};
use tetera_ext_api::node::node::run_once;
use tetera_ext_api::node::{Channels, Context as NodeContext, Image, Mosaic, Sites, Value};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{MemorySettings, SettingsStore, Values};
use tetera_ext_api::workflow::fake::MemoryLog;
use tetera_ext_api::workflow::{Device, Devices, Instrument, Request, run};
use tetera_ext_api::{About, Registrar, extension};
use tetera_nodes_isp::dark::DarkTaken;
use tetera_nodes_isp::flat::FlatTaken;
use tetera_nodes_isp::{Isp, Now, dark, flat};
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_stage::{VirtualStage, VirtualStageConfig};
use tetera_store::calibration::{MasterFlat, Measurement};

/// How long a test waits for a job, in real time, before it fails: long, for a machine that
/// builds while it tests.
const SAFETY: Duration = Duration::from_secs(300);

/// The light's channel that lights the slide.
const CHANNEL: &str = "transmitted";

/// A sensor smaller than the simulator's own, for the tests that don't look at the field.
fn small() -> SimCameraSettings {
    SimCameraSettings {
        width: 256,
        height: 192,
        ..SimCameraSettings::default()
    }
}

/// A folder of the test's own, taken away when it is dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("tetera-nodes-isp-{}-{n}", std::process::id());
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

/// The simulator, lit by a light the instrument drives, with the ISP installed and attached.
struct Bench {
    light: Arc<FakeIllumination>,
    camera: Arc<VirtualCamera>,
    isp: Arc<Isp>,
    registrar: Registrar,
    project: Id<Project>,
    jobs: FakeJobService,
    instrument: Instrument,
    _folder: Scratch,
}

impl Bench {
    /// The simulator, of `settings`, its slide's specimen taken off: an empty view. Its
    /// light in the instrument if `driven`; the camera lit by it either way.
    fn new(settings: &SimCameraSettings, driven: bool) -> Bench {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let stage = VirtualStage::new(clock.clone(), VirtualStageConfig::default()).unwrap();
        let stage = Arc::new(stage);
        let light = Arc::new(FakeIllumination::new(clock.clone()));
        let lit: Arc<dyn Illumination> = light.clone();
        let rig = Rig {
            light: Some((lit, CHANNEL.to_owned())),
            ..Rig::stage(stage.clone())
        };
        let camera = Arc::new(VirtualCamera::new(clock.clone(), rig, settings).unwrap());
        camera.set_specimen(None);
        let folder = Scratch::new();
        let settings: Arc<dyn SettingsStore> = Arc::new(MemorySettings::new());
        let sets = tetera_store::calibration::open(&folder.0, settings.clone(), clock.clone());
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
        let store = Arc::new(MemoryStore::new(clock.clone()));
        let project = store.ensure_project("Bench").unwrap().id;
        let mut devices = Devices::new()
            .with(Device::Stage(stage))
            .with(Device::Camera(camera.clone()));
        if driven {
            devices = devices.with(Device::Illumination(light.clone()));
        }
        isp.attach(&devices);
        let instrument = Instrument::new(
            store,
            settings,
            Arc::new(registrar.workflows().clone()),
            Arc::new(MemoryLog::new()),
        )
        .with_devices(devices);
        Bench {
            light,
            camera,
            isp,
            registrar,
            project,
            jobs: FakeJobService::new(clock),
            instrument,
            _folder: folder,
        }
    }

    /// Switches the light on at `level`, or off.
    fn light(&self, level: Option<f64>) {
        match level {
            Some(level) => {
                self.light.set_level(CHANNEL, level).unwrap();
                self.light.on(CHANNEL).unwrap();
            }
            None => self.light.off(CHANNEL).unwrap(),
        }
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

    /// A run of `dark` with `settings`, which succeeded: what it took.
    fn darks(&self, settings: Json) -> DarkTaken {
        let job = self.run(dark::ID, settings);
        assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
        serde_json::from_value(job.result.unwrap().output).unwrap()
    }

    /// A run of `flat` with `settings`, which succeeded: what it took, and its summary.
    fn flat(&self, settings: Json) -> (FlatTaken, String) {
        let job = self.run(flat::ID, settings);
        assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
        let result = job.result.unwrap();
        (
            serde_json::from_value(result.output).unwrap(),
            result.summary,
        )
    }

    /// The message a run of `id` with `settings` failed with, as invalid.
    fn refused(&self, id: &str, settings: Json) -> String {
        let job = self.run(id, settings);
        assert_eq!(job.state, JobState::Failed, "{:?}", job.result);
        let error = job.error.unwrap();
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{}", error.message);
        error.message
    }

    /// A frame, snapped as the camera is set.
    fn frame(&self) -> Value {
        let frame = self.camera.snap(SAFETY, &Cancel::new()).unwrap();
        Value::from_frame(&frame).unwrap()
    }

    /// `frame` through the ISP's node `node`, on the CPU, as the live view runs it.
    fn through(&self, node: &str, frame: &Value) -> Value {
        let nodes = self.registrar.nodes();
        let node = nodes.find(node, None).unwrap();
        let out = run_once(&**node, &json!({}), &NodeContext::cpu(), &[frame]).unwrap();
        out.into_iter().next().unwrap()
    }

    /// `frame` less its dark, then divided by the flat, as the live view's steps run.
    fn corrected(&self, frame: &Value) -> Value {
        let less = self.through(dark::NODE, frame);
        self.through(flat::NODE, &less)
    }
}

/// A mosaic's sites, as numbers.
fn sites(value: &Value) -> Vec<f64> {
    let Value::Raw(mosaic) = value else {
        panic!("a mosaic, not {}", value.port_type())
    };
    match mosaic.sites() {
        Sites::U16(sites) => sites.samples().iter().map(|v| f64::from(*v)).collect(),
        Sites::U8(sites) => sites.samples().iter().map(|v| f64::from(*v)).collect(),
    }
}

/// The mean of `values`.
fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// How uneven the green sites of `frame`, an RGGB mosaic, are: the worst of the means of
/// its 32-pixel cells against their mean over the frame, a share.
fn unevenness(frame: &Value) -> f64 {
    let raster = frame.raster().unwrap();
    let (w, h) = (raster.width as usize, raster.height as usize);
    let values = sites(frame);
    let green = |x: usize, y: usize| (x + y) % 2 == 1;
    let cell = 32;
    let mut cells = Vec::new();
    for cy in 0..h / cell {
        for cx in 0..w / cell {
            let mut sum = 0.0;
            let mut n = 0.0;
            for y in cy * cell..(cy + 1) * cell {
                for x in cx * cell..(cx + 1) * cell {
                    if green(x, y) {
                        sum += values[y * w + x];
                        n += 1.0;
                    }
                }
            }
            cells.push(sum / n);
        }
    }
    let whole = mean(&cells);
    cells
        .iter()
        .map(|c| (c / whole - 1.0).abs())
        .fold(0.0, f64::max)
}

#[test]
fn darks_taken_in_the_light_are_refused_and_in_the_dark_take_away_the_sensors_offset() {
    let bench = Bench::new(&small(), true);
    bench.light(Some(1.0));
    let refused = bench.refused(dark::ID, json!({}));
    assert!(
        refused.contains("the light's channel `transmitted` is on"),
        "{refused}"
    );
    assert!(
        bench.isp.calibrations().sets().sets.is_empty(),
        "nothing recorded"
    );

    // In the dark: the camera's own exposure and gain, and a longer one.
    bench.light(None);
    let config = bench.camera.config();
    let taken = bench.darks(json!({"exposures_ms": [40.0], "frames": 8}));
    assert_eq!((taken.version, taken.darks.len()), (1, 2), "{taken:?}");
    let own = &taken.darks[0];
    assert_eq!(own.exposure_ms, config.exposure.as_secs_f64() * 1e3);
    assert_eq!((own.gain, own.frames), (config.frame_gain(), 8));
    // The simulator's sensor: an offset of 100 counts, its dark current a trickle.
    for dark in &taken.darks {
        assert!((dark.median - 100.0).abs() <= 1.0, "{dark:?}");
        assert_eq!(dark.hot, 0, "the simulator makes no hot pixels yet");
    }
    let light = taken.light.expect("the light measured");
    assert!(light.lit < 0.01, "{light:?}");
    assert!(!taken.flat_applies, "no flat");
    // Recorded as the camera's set, at its setup.
    let now = Now::of(&bench.camera.capabilities(), &config, None).unwrap();
    let current = bench.isp.calibrations().current(&now.setup).unwrap();
    assert_eq!((current.set, current.version.version), (taken.set, 1));
    assert_eq!(current.version.darks.len(), 2);

    // The live view's step takes each frame's offset away.
    let frame = bench.frame();
    let less = bench.through(dark::NODE, &frame);
    assert!((mean(&sites(&frame)) - 100.0).abs() < 2.0);
    assert!(mean(&sites(&less)) < 2.0, "{}", mean(&sites(&less)));
    bench.light(Some(0.5));
    let lit = bench.frame();
    let less = bench.through(dark::NODE, &lit);
    let taken_away = mean(&sites(&lit)) - mean(&sites(&less));
    assert!((taken_away - 100.0).abs() < 1.0, "{taken_away}");

    // Taken out, the step passes its frames through, and the record says so.
    let out = bench.darks(json!({"take_out": true}));
    assert_eq!((out.version, out.darks.len()), (2, 0));
    let passed = bench.through(dark::NODE, &lit);
    assert_eq!(sites(&passed), sites(&lit));
}

#[test]
fn darks_with_light_reaching_the_sensor_are_refused_where_the_instrument_has_no_light_to_switch() {
    // The light isn't the instrument's to switch off: the frames alone show it is on.
    let bench = Bench::new(&small(), false);
    bench.light(Some(1.0));
    let refused = bench.refused(dark::ID, json!({"frames": 2}));
    assert!(refused.contains("light reaches the sensor"), "{refused}");
    assert!(refused.contains("cover the camera"), "{refused}");
    assert!(
        bench.isp.calibrations().sets().sets.is_empty(),
        "nothing recorded"
    );
    // Covered, they are taken.
    bench.light(None);
    let taken = bench.darks(json!({"frames": 2}));
    assert_eq!(taken.darks.len(), 1);
}

#[test]
fn a_flat_on_the_defaults_evens_the_field_once_its_dark_is_taken_after_it() {
    let bench = Bench::new(&SimCameraSettings::default(), true);
    bench.light(Some(1.0));
    let config = bench.camera.config();
    let (taken, summary) = bench.flat(json!({}));
    assert!(!taken.applies, "no dark yet");
    let report = taken.report.as_ref().unwrap();
    assert_eq!(report.frames, 16);
    assert_eq!(report.levels.len(), 3, "three places: {report:?}");
    for level in &report.levels {
        assert!((0.4..=0.8).contains(level), "{report:?}");
    }
    assert!(
        report.moved < 0.001,
        "an empty view moves nothing: {report:?}"
    );
    assert_eq!(report.uniformity, None, "judged once it applies");
    assert!(
        summary.contains("it applies once its dark") && summary.contains("run `dark`"),
        "{summary}"
    );
    // Until then, its step passes frames through.
    let frame = bench.frame();
    assert_eq!(sites(&bench.through(flat::NODE, &frame)), sites(&frame));

    // The dark, of the flat's exposure as the camera's own, and the flat applies.
    bench.light(None);
    let darks = bench.darks(json!({}));
    assert!(darks.flat_applies, "{darks:?}");
    let exposure = report.exposure_ms;
    assert!(darks.darks.iter().any(|d| d.exposure_ms == exposure));
    bench.light(Some(1.0));
    bench.camera.configure(&config).unwrap();
    let frame = bench.frame();
    let before = unevenness(&bench.through(dark::NODE, &frame));
    let after = unevenness(&bench.corrected(&frame));
    assert!(before > 0.05, "the simulator's vignetting: {before}");
    assert!(after < 0.02, "{before} evened to {after}");
}

#[test]
fn a_flat_taken_again_once_its_dark_is_taken_applies_at_once_and_is_judged() {
    let bench = Bench::new(&small(), true);
    // Darks first, at the camera's own exposure: the flat's level asks a longer one, whose
    // dark the set hasn't, so it waits for it.
    bench.light(None);
    let darks = bench.darks(json!({"frames": 4}));
    assert!(!darks.flat_applies);
    bench.light(Some(1.0));
    let (first, summary) = bench.flat(json!({"frames": 4}));
    let exposure = first.report.as_ref().unwrap().exposure_ms;
    assert_ne!(exposure, darks.darks[0].exposure_ms, "{summary}");
    assert!(
        !first.applies && summary.contains("applies once"),
        "{summary}"
    );
    // `dark` takes a waiting flat's exposure besides the camera's own.
    bench.light(None);
    let darks = bench.darks(json!({"frames": 4}));
    assert!(darks.flat_applies, "{darks:?}");
    assert!(
        darks.darks.iter().any(|d| d.exposure_ms == exposure),
        "{darks:?}"
    );
    // The flat taken again finds the same exposure, within the 2 % a dark is chosen by.
    bench.light(Some(1.0));
    let (taken, summary) = bench.flat(json!({"frames": 4}));
    assert!(taken.applies, "{summary}");
    assert!(!summary.contains("applies once"), "{summary}");
    let report = taken.report.unwrap();
    assert!(report.less_dark, "{report:?}");
    let uniformity = report.uniformity.expect("judged");
    for (corrected, uncorrected) in uniformity.corrected.iter().zip(&uniformity.uncorrected) {
        assert!(*corrected < 0.02 && *uncorrected > 0.05, "{uniformity:?}");
    }
    // Taken out, its step passes frames through.
    let (out, _) = bench.flat(json!({"take_out": true}));
    assert!(!out.applies && out.report.is_none());
    let frame = bench.frame();
    assert_eq!(sites(&bench.through(flat::NODE, &frame)), sites(&frame));
}

#[test]
fn a_flat_in_the_dark_in_too_little_light_or_in_too_much_is_refused_saying_what_to_change() {
    let bench = Bench::new(&small(), true);
    bench.light(None);
    let off = bench.refused(flat::ID, json!({"frames": 2}));
    assert!(off.contains("the light is off"), "{off}");

    // Two exposures show the longest would not be enough, without waiting for it.
    bench.light(Some(1e-4));
    let dim = bench.refused(flat::ID, json!({"frames": 2}));
    assert!(
        dim.contains("and would be at"),
        "refused from two frames: {dim}"
    );
    assert!(dim.contains("raise the light"), "{dim}");

    let bright = Bench::new(
        &SimCameraSettings {
            light_intensity: 1e7,
            ..small()
        },
        true,
    );
    bright.light(Some(1.0));
    let refused = bright.refused(flat::ID, json!({"frames": 2}));
    assert!(
        refused.contains("at the camera's shortest exposure"),
        "{refused}"
    );
    assert!(refused.contains("lower the light"), "{refused}");
    assert!(
        bench.isp.calibrations().sets().sets.is_empty(),
        "nothing recorded"
    );
    assert!(
        bright.isp.calibrations().sets().sets.is_empty(),
        "nothing recorded"
    );
    // The camera is left as it was found.
    assert_eq!(
        bright.camera.config(),
        bright.camera.capabilities().default_config()
    );
}

#[test]
fn a_frame_of_another_raster_or_of_an_exposure_with_no_dark_passes_through() {
    let bench = Bench::new(&small(), true);
    bench.light(None);
    bench.darks(json!({"frames": 2}));
    bench.light(Some(0.5));
    let frame = bench.frame();
    assert_ne!(sites(&bench.through(dark::NODE, &frame)), sites(&frame));
    // At an exposure the set has no dark of: as it came.
    let mut config = bench.camera.config();
    config.exposure = Duration::from_millis(25);
    bench.camera.configure(&config).unwrap();
    let longer = bench.frame();
    assert_eq!(sites(&bench.through(dark::NODE, &longer)), sites(&longer));
    // A frame of another size than the set's, as a zoomed session's: as it came.
    let Value::Raw(mosaic) = &frame else {
        panic!("a mosaic")
    };
    let Sites::U16(whole) = mosaic.sites() else {
        panic!("words")
    };
    let corner: Vec<u16> = (whole.samples().chunks(256))
        .take(96)
        .flat_map(|row| row[..128].to_vec())
        .collect();
    let corner = Image::new(128, 96, Channels::One, corner).unwrap();
    let corner = Mosaic::new(mosaic.pattern(), 12, Sites::from(corner)).unwrap();
    let corner = Value::Raw(corner);
    bench
        .camera
        .configure(&bench.camera.capabilities().default_config())
        .unwrap();
    assert_eq!(sites(&bench.through(dark::NODE, &corner)), sites(&corner));
}

#[test]
fn a_flat_that_cant_be_applied_passes_its_frames_through_and_fails_none() {
    let bench = Bench::new(&small(), true);
    bench.light(None);
    bench.darks(json!({"frames": 2}));
    // A flat that is its own dark: no light in it, so no gains to make of it.
    let sets = bench.isp.calibrations();
    let now = Now::of(&bench.camera.capabilities(), &bench.camera.config(), None).unwrap();
    let current = sets.current(&now.setup).unwrap();
    let dark = &current.version.darks[0];
    let pixels = sets.master(current.set, &dark.master).unwrap();
    let flat = MasterFlat {
        exposure_ms: dark.exposure_ms,
        gain: dark.gain,
        pixels,
    };
    let recorded = sets.record(&now.setup, Measurement::Flat(flat, json!({})), 10);
    let recorded = recorded.unwrap();
    assert!(
        recorded.version.flat.as_ref().unwrap().dark.is_some(),
        "it applies"
    );
    bench.light(Some(0.5));
    for _ in 0..2 {
        let less = bench.through(dark::NODE, &bench.frame());
        assert_eq!(sites(&bench.through(flat::NODE, &less)), sites(&less));
    }
}
