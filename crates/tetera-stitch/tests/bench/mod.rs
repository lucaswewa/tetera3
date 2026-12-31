//! What the stitching's tests share: the simulator's camera on a clock the test moves, imaging
//! a fake stage's slide in a fake light (as P3.01's tests do); its scans written to the
//! in-memory store as P4.00 says a scan is kept, and read back through `DatasetReader`; a
//! calibration set of its own darks and flat, recorded as P3.06's runs record theirs; and a
//! measure of how much tiles' vignettes show where they overlap.

#![allow(dead_code)] // Each test file uses its own share.

use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tetera_calibration::Setup;
use tetera_ext_api::core::geometry::{Micrometres, Pixels};
use tetera_ext_api::core::{
    Affine2, Cancel, Clock, Frame, Id, ManualClock, PointPx, StagePos, Um, VectorPx,
};
use tetera_ext_api::data::record::Site;
use tetera_ext_api::data::{
    Dataset, DatasetKind, DatasetReader, DatasetSpec, FrameRecord, FrameShape, MemoryStore, Place,
    Store,
};
use tetera_ext_api::hal::camera::{Camera, CameraConfig};
use tetera_ext_api::hal::fake::illumination::FakeIllumination;
use tetera_ext_api::hal::fake::stage::{FakeStage, Pace};
use tetera_ext_api::hal::illumination::{Illumination, LightState};
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::node::{Channels, Image, Mosaic, Sites, Value};
use tetera_ext_api::ui::MemorySettings;
use tetera_imaging::Image as Picture;
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_stitch::placement::Pair;
use tetera_stitch::scan::Named;
use tetera_store::calibration::{self, Calibrations, MasterDark, MasterFlat, Measurement};

/// The safety net: past it a test fails rather than hangs. Never a measure: frames are drawn
/// on rayon's pool, which the tests share.
pub const NET: Duration = Duration::from_secs(60);

/// The light's channel that lights the slide.
const CHANNEL: &str = "transmitted";

/// A camera on a clock the test moves, imaging a fake stage's slide in a fake light.
pub struct Bench {
    pub clock: ManualClock,
    pub shared: Arc<dyn Clock>,
    pub stage: Arc<FakeStage>,
    pub light: Arc<FakeIllumination>,
    pub camera: VirtualCamera,
}

impl Bench {
    /// The simulated camera of `settings`, its light on.
    pub fn new(settings: &SimCameraSettings) -> Self {
        let clock = ManualClock::default();
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let stage = Arc::new(FakeStage::new(shared.clone(), Pace::Instant));
        let light = Arc::new(FakeIllumination::new(shared.clone()));
        let rig = Rig {
            stage: stage.clone(),
            turret: None,
            light: Some((light.clone(), CHANNEL.to_owned())),
        };
        let camera = VirtualCamera::new(shared.clone(), rig, settings).expect("a camera");
        let bench = Self {
            clock,
            shared,
            stage,
            light,
            camera,
        };
        bench.lit(true);
        bench
    }

    /// Switches the light on or off, at its fullest.
    pub fn lit(&self, on: bool) {
        let state = LightState {
            on,
            level: 1.0,
            colour_temperature_k: None,
        };
        self.light.set(CHANNEL, state).expect("the light set");
    }

    /// Sets the camera's exposure to `ms`.
    pub fn expose(&self, ms: u64) {
        let config = CameraConfig {
            exposure: Duration::from_millis(ms),
            ..self.camera.config()
        };
        self.camera.configure(&config).expect("the exposure");
    }

    /// Moves the stage to (`x`, `y`) µm, at once, its z in focus.
    pub fn to(&self, x: f64, y: f64) {
        let z = self.camera.truth().expect("its truth").in_focus_z;
        (self.stage)
            .move_to(StagePos::new(Um(x), Um(y), Um(z)), None)
            .expect("a move");
    }

    /// A snap, the clock stepped through its exposure and read-out once it waits on it; or,
    /// should the snap end first, what it ended with.
    pub fn snap(&self) -> Frame {
        let span = self.camera.timing().expect("its timing").span();
        std::thread::scope(|s| {
            let shot = s.spawn(|| self.camera.snap(NET, &Cancel::new()));
            let mut nets = 0;
            while !shot.is_finished() {
                if self.clock.wait_for_waiters(1, NET / 600) {
                    self.clock.advance(span);
                    break;
                }
                nets += 1;
                assert!(nets < 600, "a snap waits on its clock");
            }
            shot.join().expect("the snap").expect("a frame")
        })
    }

    /// The camera–stage mapping a scan is taken with, as P3.02 measures it: the stage's move
    /// that moves the image's content by a pixel, the simulator's truth (P3.08's
    /// `image_to_stage`, the fake stage's axes running as the slide's).
    pub fn camera_to_stage(&self) -> Affine2<Pixels, Micrometres> {
        let truth = self.camera.truth().expect("its truth");
        let (p, m) = (truth.view.pixel, truth.mount.matrix());
        Affine2::new(
            -p * m[0][0],
            -p * m[0][1],
            0.0,
            -p * m[1][0],
            -p * m[1][1],
            0.0,
        )
    }

    /// Where the frame the camera takes now truly lies, its first pixel's corner, in a mosaic
    /// along the camera's own axes: the view's origin on the slide, its turn undone, in
    /// pixels.
    pub fn truly(&self) -> PointPx {
        let truth = self.camera.truth().expect("its truth");
        let (x, y) = truth.mount.unturn(truth.view.origin.x, truth.view.origin.y);
        PointPx::new(x / truth.view.pixel, y / truth.view.pixel)
    }

    /// The shape of the frames the camera takes as it is set.
    pub fn shape(&self) -> FrameShape {
        let layout = (self.camera.capabilities())
            .layout(&self.camera.config())
            .expect("its layout");
        FrameShape::of(&layout)
    }

    /// The set of calibrations the camera, as it is set now, is calibrated by: darks of
    /// `frames` frames with the light off, at its exposure and gain; a flat of as many of an
    /// empty slide in its light, at the same; recorded in a folder of `name`'s, in that order,
    /// so the flat finds its dark. Its specimen is put back.
    pub fn calibrated(&self, name: &str, frames: usize) -> (Arc<Calibrations>, Named) {
        let folder =
            std::env::temp_dir().join(format!("tetera-stitch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let sets = calibration::open(
            &folder,
            Arc::new(MemorySettings::new()),
            self.shared.clone(),
        )
        .expect("the sets");
        let setup = Setup::of(&self.camera, None).expect("its setup");
        self.lit(false);
        let (darks, exposure_ms, gain) = self.mean(frames);
        self.lit(true);
        let specimen = self.camera.specimen();
        self.camera.set_specimen(None);
        let (flats, ..) = self.mean(frames);
        self.camera.set_specimen(specimen);
        let dark = MasterDark {
            exposure_ms,
            gain,
            pixels: darks,
        };
        (sets.record(&setup, Measurement::Darks(vec![(dark, json!({}))]), 4))
            .expect("the darks recorded");
        let flat = MasterFlat {
            exposure_ms,
            gain,
            pixels: flats,
        };
        let current = (sets.record(&setup, Measurement::Flat(flat, json!({})), 4))
            .expect("the flat recorded");
        assert!(
            (current.version.flat.as_ref()).is_some_and(|f| f.dark.is_some()),
            "the flat found its dark"
        );
        let named = Named {
            set: current.set,
            version: current.version.version,
        };
        (sets, named)
    }
}

impl Bench {
    /// The mean of `n` snaps, raw mosaics of words, site by site, rounded: a master's pixels;
    /// and the exposure, ms, and the gain they were taken at. Each frame is given back to the
    /// camera's pool as it is added.
    pub fn mean(&self, n: usize) -> (Value, f64, f64) {
        let mut sums: Vec<u32> = Vec::new();
        let mut first = None;
        for _ in 0..n {
            let frame = self.snap();
            let Value::Raw(mosaic) = Value::from_frame(&frame).expect("a value") else {
                panic!("the simulator's frames are mosaics");
            };
            let Sites::U16(sites) = mosaic.sites() else {
                panic!("of words");
            };
            let (w, h) = (sites.width() as usize, sites.height() as usize);
            sums.resize(w * h, 0);
            for y in 0..h {
                let row = &sites.samples()[y * sites.stride()..][..w];
                for (sum, &v) in sums[y * w..][..w].iter_mut().zip(row) {
                    *sum += u32::from(v);
                }
            }
            let meta = frame.meta();
            let taken = (meta.exposure.as_secs_f64() * 1_000.0, meta.gain);
            first.get_or_insert((mosaic.pattern(), mosaic.significant_bits(), w, h, taken));
        }
        let (pattern, bits, w, h, (exposure_ms, gain)) = first.expect("a frame");
        let n = n as u32;
        let samples = sums.iter().map(|&s| ((s + n / 2) / n) as u16).collect();
        let sites = Image::new(w as u32, h as u32, Channels::One, samples).expect("sites");
        let mean = Value::Raw(Mosaic::new(pattern, bits, Sites::from(sites)).expect("a mosaic"));
        (mean, exposure_ms, gain)
    }
}

/// A scan to take: `columns × rows` sites, neighbours `overlap` of a field apart along the
/// camera's own axes, visited in a snake from the stage at `at`, µm; each taken with the
/// stage up to `error` µm from where it reads, as a stage's backlash and steps leave it.
#[derive(Debug, Clone, Copy)]
pub struct Grid {
    pub columns: u32,
    pub rows: u32,
    pub overlap: f64,
    pub at: (f64, f64),
    pub error: f64,
}

impl Default for Grid {
    /// P4.01's defaults: 3 × 2 sites overlapping by 35 %; the stage up to 1.5 µm out.
    fn default() -> Self {
        Self {
            columns: 3,
            rows: 2,
            overlap: 0.35,
            at: (2_000.0, 2_000.0),
            error: 1.5,
        }
    }
}

/// A scan the simulator took, in the in-memory store; and where each site's frame truly lies.
pub struct Taken {
    pub store: MemoryStore,
    pub dataset: Id<Dataset>,
    /// Where each site's frame truly lies, in the order of its sites, its first pixel's corner
    /// along the camera's axes ([`Bench::truly`]).
    pub truth: Vec<PointPx>,
}

impl Taken {
    /// A reader of it, as P4.04's `stitch` gets one.
    pub fn reader(&self) -> Box<dyn DatasetReader> {
        self.store.read(self.dataset).expect("the scan")
    }
}

/// `grid` scanned by `bench`, its frames written as a scan is (P4.00): each at its site, with
/// where the stage read; the scan's shape, its camera–stage mapping and the set it names,
/// `calibration`.
pub fn scan(bench: &Bench, grid: &Grid, calibration: Option<Named>) -> Taken {
    let store = MemoryStore::new(bench.shared.clone());
    let project = store.ensure_project("stitching").expect("a project");
    let camera_to_stage = bench.camera_to_stage();
    let shape = bench.shape();
    let n = grid.columns * grid.rows;
    let mut spec = DatasetSpec::new("scan", DatasetKind::Scan).with_shape(shape);
    spec.planned = Some(u64::from(n));
    spec.camera_to_stage = Some(camera_to_stage);
    spec.pixel_size = Some(Um(camera_to_stage.determinant().abs().sqrt()));
    if let Some(named) = calibration {
        spec.metadata = json!({"calibration": named});
    }
    let mut writer = store.begin(project.id, spec).expect("a scan begun");
    let step = |n: u32, side: u32| (f64::from(side) * (1.0 - grid.overlap)).round() * f64::from(n);
    let mut truth = Vec::new();
    for k in 0..n {
        let row = k / grid.columns;
        let along = k % grid.columns;
        let column = if row.is_multiple_of(2) {
            along
        } else {
            grid.columns - 1 - along
        };
        // Where the stage reads: the field moved by a step along the camera's axes, its
        // content moved back by it.
        let moved = camera_to_stage.apply_vector(VectorPx::new(
            -step(column, shape.width),
            -step(row, shape.height),
        ));
        let (x, y) = (grid.at.0 + moved.x, grid.at.1 + moved.y);
        let k = f64::from(k);
        let (ex, ey) = (
            grid.error * (1.7 * k + 0.3).sin(),
            grid.error * (2.3 * k + 0.7).cos(),
        );
        bench.to(x + ex, y + ey);
        let frame = bench.snap();
        truth.push(bench.truly());
        let z = bench.camera.truth().expect("its truth").stage.z;
        let record = FrameRecord {
            stage: Some(StagePos::new(Um(x), Um(y), z)),
            place: Place {
                site: Some(Site {
                    index: k as u32,
                    column: Some(column),
                    row: Some(row),
                }),
                ..Place::default()
            },
            ..FrameRecord::default()
        };
        writer.write(&frame, record).expect("a frame written");
    }
    let dataset = writer.finish().expect("the scan finished").id;
    Taken {
        store,
        dataset,
        truth,
    }
}

/// Each of `places`, less their mean less the mean of `truth`: where the solve put each, as
/// far as the truth goes, a mosaic's place being its own.
pub fn off(places: &[PointPx], truth: &[PointPx]) -> Vec<f64> {
    let n = places.len() as f64;
    let mean = |pick: fn(&PointPx) -> f64, of: &[PointPx]| of.iter().map(pick).sum::<f64>() / n;
    let (dx, dy) = (
        mean(|p| p.x, places) - mean(|p| p.x, truth),
        mean(|p| p.y, places) - mean(|p| p.y, truth),
    );
    (places.iter().zip(truth))
        .map(|(p, t)| (p.x - t.x - dx).hypot(p.y - t.y - dy))
        .collect()
}

/// `v`, an sRGB byte, as light: sRGB's curve undone.
fn linear(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The mean light of `tile` over `x` and `y`, its pixels': red, green and blue alike.
fn light(tile: &Picture<u8>, x: std::ops::Range<u32>, y: std::ops::Range<u32>) -> f64 {
    let (mut sum, mut n) = (0.0, 0usize);
    for row in y {
        let samples = tile.row(row);
        for col in x.clone() {
            let p = col as usize * 3;
            sum += (linear(samples[p]) + linear(samples[p + 1]) + linear(samples[p + 2])) / 3.0;
            n += 1;
        }
    }
    sum / n as f64
}

/// How much each pair's two tiles, placed at `places`, disagree in light from one end of
/// their overlap to the other, across it, at the worst: 0 where neither shows a vignette, as
/// each then sees the same light at the same place. Of the light's ratio, the first tile's
/// to the second's, in its first third of the overlap against its last.
pub fn vignette(tiles: &[Picture<u8>], places: &[PointPx], pairs: &[Pair]) -> f64 {
    let mut worst = 0.0f64;
    for pair in pairs {
        let (a, b) = (places[pair.first], places[pair.second]);
        let (ta, tb) = (&tiles[pair.first], &tiles[pair.second]);
        let (w, h) = (f64::from(ta.width()), f64::from(ta.height()));
        // The overlap, in the mosaic's pixels, in from its edges by 4.
        let from = (a.x.max(b.x) + 4.0, a.y.max(b.y) + 4.0);
        let to = ((a.x + w).min(b.x + w) - 4.0, (a.y + h).min(b.y + h) - 4.0);
        if to.0 - from.0 < 24.0 || to.1 - from.1 < 24.0 {
            continue;
        }
        let across = (b.x - a.x).abs() * h > (b.y - a.y).abs() * w;
        let thirds = |k: f64| -> ((f64, f64), (f64, f64)) {
            if across {
                let third = (to.0 - from.0) / 3.0;
                (
                    (from.0 + k * third, from.0 + (k + 1.0) * third),
                    (from.1, to.1),
                )
            } else {
                let third = (to.1 - from.1) / 3.0;
                (
                    (from.0, to.0),
                    (from.1 + k * third, from.1 + (k + 1.0) * third),
                )
            }
        };
        let ratio = |k: f64| {
            let ((x0, x1), (y0, y1)) = thirds(k);
            let of = |t: &Picture<u8>, at: PointPx| {
                let xs = (x0 - at.x).round() as u32..(x1 - at.x).round() as u32;
                let ys = (y0 - at.y).round() as u32..(y1 - at.y).round() as u32;
                light(t, xs, ys)
            };
            of(ta, a) / of(tb, b)
        };
        worst = worst.max((ratio(0.0) / ratio(2.0)).ln().abs());
    }
    worst
}
