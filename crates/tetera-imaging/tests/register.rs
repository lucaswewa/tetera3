//! Registration on the simulator (P3.01): known shifts up to a quarter of the square, found to
//! a tenth of its pixel under the simulator's sensor noise; the stage's moves found in the
//! simulator's frames, in each of its formats; and a field with nothing in it said unsure.

use proptest::prelude::*;
use proptest::test_runner::{Config, FileFailurePersistence};
use std::sync::Arc;
use std::time::Duration;
use tetera_core::frame::{BayerPattern, PixelFormat};
use tetera_core::{Cancel, Clock, Frame, ManualClock, StagePos, Um};
use tetera_hal::camera::{Camera, CameraConfig};
use tetera_hal::fake::stage::{FakeStage, Pace};
use tetera_hal::stage::Stage;
use tetera_imaging::mosaic::{Mosaic, MosaicLayout};
use tetera_imaging::register::{Fit, Options, Shift, register, register_mosaics};
use tetera_sim_camera::field::Field;
use tetera_sim_camera::sensor::{Exposure, SensorModel, expose};
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_sample::{GlassConfig, SpecimenConfig, TissueConfig};

/// The safety net: past it a test fails rather than hangs. Never a measure: frames are drawn
/// on rayon's pool, which the tests share.
const NET: Duration = Duration::from_secs(60);

/// The square cut from the plane's middle, 256 across.
const CUT: Options = Options {
    size: 256,
    fit: Fit::Cut,
};

// Through the sensor alone: a smooth texture, its shift known, exposed as the simulator does.

/// A number in [0, 1) for a grid point, from a fixed sequence.
fn hash(x: i64, y: i64, seed: u64) -> f64 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ seed.wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 32;
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// microscope's smooth noise: random values on a grid of `cell`-site squares, blended
/// smoothly between them, so it can be drawn at any fraction of a site.
fn noise(x: f64, y: f64, cell: f64, seed: u64) -> f64 {
    let (fx, fy) = (x / cell, y / cell);
    let (ix, iy) = (fx.floor() as i64, fy.floor() as i64);
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (smooth(fx - fx.floor()), smooth(fy - fy.floor()));
    let row = |y: i64| hash(ix, y, seed) * (1.0 - tx) + hash(ix + 1, y, seed) * tx;
    row(iy) * (1.0 - ty) + row(iy + 1) * ty
}

/// The light on a `w × h` sensor through a textured slide, its content moved (`dx`, `dy`)
/// sites: photoelectrons a ms on each site, the default light's 1,000 through glass, let
/// through by from 35 % to all of it.
fn field(w: u32, h: u32, dx: f64, dy: f64) -> Field {
    let rgb = (0..w * h)
        .map(|k| {
            let x = f64::from(k % w) + 0.5 - dx;
            let y = f64::from(k / w) + 0.5 - dy;
            let through = 0.35 + 0.4 * noise(x, y, 9.0, 1) + 0.25 * noise(x, y, 4.0, 2);
            [(1_000.0 * through) as f32; 3]
        })
        .collect();
    Field {
        width: w,
        height: h,
        rgb,
    }
}

/// `field` through the simulator's sensor at its defaults, frame `frame`: 10 ms, 12 bits, its
/// shot noise, read noise and dark current, an RGGB mosaic.
fn exposed(field: &Field, frame: u64) -> Mosaic<u16> {
    let exposure = Exposure {
        time: Duration::from_millis(10),
        gain: 1.0,
        bits: 12,
        binning: (1, 1),
        averaged: 1,
    };
    let model = SensorModel::default();
    let sites = expose(
        field,
        &model,
        &exposure,
        BayerPattern::Rggb,
        1,
        frame,
        (0, 0),
    )
    .unwrap();
    let layout = MosaicLayout {
        width: field.width,
        height: field.height,
        pattern: BayerPattern::Rggb,
        significant_bits: 12,
    };
    Mosaic::new(layout, sites).unwrap()
}

/// How far `shift`, in sites, is from (`x`, `y`) tiles, in tiles: the square's pixels when
/// it is cut, or binned by 1.
fn tiles_off(shift: &Shift, x: f64, y: f64) -> f64 {
    (shift.x / 2.0 - x).hypot(shift.y / 2.0 - y)
}

proptest! {
    #![proptest_config(Config {
        cases: 32,
        failure_persistence: Some(Box::new(FileFailurePersistence::WithSource("regressions"))),
        ..Config::default()
    })]

    /// 512 × 512 sites, 256 × 256 tiles, binned by 1 to the default square: a shift up to a
    /// quarter of it, 64 tiles each way, found to a tenth of a tile.
    #[test]
    fn a_shift_up_to_a_quarter_of_the_square_is_found_to_a_tenth_of_its_pixel(
        x in -64.0f64..64.0,
        y in -64.0f64..64.0,
        frame in 0u64..1_000_000,
    ) {
        let first = exposed(&field(512, 512, 0.0, 0.0), frame);
        let second = exposed(&field(512, 512, 2.0 * x, 2.0 * y), frame + 1);
        let shift = register_mosaics(first.view(), second.view(), &Options::default()).unwrap();
        prop_assert!(tiles_off(&shift, x, y) <= 0.1, "{shift:?} for ({x}, {y}) tiles");
        prop_assert!(shift.is_sure(), "{shift:?}");
    }

    /// 1,024 × 768 sites, the square cut from the middle of its 512 × 384 tiles: the second
    /// pass over a whole square of the overlap.
    #[test]
    fn a_square_cut_from_the_middle_finds_it_too(
        x in -64.0f64..64.0,
        y in -64.0f64..64.0,
        frame in 0u64..1_000_000,
    ) {
        let first = exposed(&field(1_024, 768, 0.0, 0.0), frame);
        let second = exposed(&field(1_024, 768, 2.0 * x, 2.0 * y), frame + 1);
        let shift = register_mosaics(first.view(), second.view(), &CUT).unwrap();
        prop_assert!(tiles_off(&shift, x, y) <= 0.1, "{shift:?} for ({x}, {y}) tiles");
        prop_assert!(shift.is_sure(), "{shift:?}");
    }
}

#[test]
fn an_even_field_through_the_sensor_is_unsure() {
    // Nothing on the slide: only the sensor's noise, each frame its own.
    let even = Field {
        width: 512,
        height: 512,
        rgb: vec![[1_000.0; 3]; 512 * 512],
    };
    let (a, b) = (exposed(&even, 1), exposed(&even, 2));
    let shift = register_mosaics(a.view(), b.view(), &Options::default()).unwrap();
    assert!(!shift.is_sure(), "{shift:?}");
    // The same frame twice: sure, and still.
    let same = register_mosaics(a.view(), a.view(), &Options::default()).unwrap();
    assert!(
        same.is_sure() && same.x.abs() < 1e-9 && same.y.abs() < 1e-9,
        "{same:?}"
    );
}

// The simulator's frames.

/// A camera on a clock the test moves, imaging a fake stage's slide.
struct Bench {
    clock: ManualClock,
    stage: Arc<FakeStage>,
    camera: VirtualCamera,
}

impl Bench {
    fn new(settings: &SimCameraSettings) -> Self {
        let clock = ManualClock::default();
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let stage = Arc::new(FakeStage::new(shared.clone(), Pace::Instant));
        let rig = Rig::stage(stage.clone());
        let camera = VirtualCamera::new(shared, rig, settings).expect("a camera");
        Self {
            clock,
            stage,
            camera,
        }
    }

    /// Moves the stage to (`x`, `y`, `z`) µm, at once.
    fn to(&self, x: f64, y: f64, z: f64) {
        (self.stage)
            .move_to(StagePos::new(Um(x), Um(y), Um(z)), None)
            .expect("a move");
    }

    /// A snap, the clock stepped through its exposure and read-out.
    fn snap(&self) -> Frame {
        let span = self.camera.timing().expect("its timing").span();
        std::thread::scope(|s| {
            let shot = s.spawn(|| self.camera.snap(NET, &Cancel::new()));
            assert!(
                self.clock.wait_for_waiters(1, NET),
                "a snap waits on its clock"
            );
            self.clock.advance(span);
            shot.join().expect("the snap").expect("a frame")
        })
    }

    /// Where the frame's first pixel looks on the slide, µm, and its pixel there, µm.
    fn origin(&self) -> (f64, f64, f64) {
        let view = self.camera.truth().expect("its truth").view;
        (view.origin.x, view.origin.y, view.pixel)
    }

    /// Sets the camera to `format`, as it is otherwise by default.
    fn set_format(&self, format: PixelFormat) {
        let config = CameraConfig {
            format,
            ..self.camera.capabilities().default_config()
        };
        self.camera.configure(&config).expect("the format");
    }
}

/// How far the frames' content moved from `from` to `to`, two origins on the slide, in sites
/// of `pixel` µm: back by the stage's move.
fn moved(from: (f64, f64, f64), to: (f64, f64, f64)) -> (f64, f64) {
    let pixel = from.2;
    ((from.0 - to.0) / pixel, (from.1 - to.1) / pixel)
}

#[test]
fn the_stages_moves_are_found_in_the_simulators_frames_to_a_tenth_of_a_pixel() {
    // The defaults: 1,600 × 1,200 sites of 0.24 µm on the slide, the blobs. The default
    // square is binned by 2 from the 800 × 600 tiles: 4 sites a pixel, a quarter of it 256
    // sites, 61 µm. The square cut is a tile a pixel, a quarter 128 sites, 31 µm.
    let b = Bench::new(&SimCameraSettings::default());
    let z = b.camera.truth().unwrap().in_focus_z;
    b.to(1_000.0, 1_000.0, z);
    let (from, first) = (b.origin(), b.snap());
    let moves = [
        (13.7, -8.3, true),
        (-29.06, 22.5, true),
        (0.11, 0.07, true),
        (2.5, 30.0, true),
        (55.0, -50.0, false),
    ];
    for (mx, my, cut) in moves {
        b.to(1_000.0 + mx, 1_000.0 + my, z);
        let (to, second) = (b.origin(), b.snap());
        let (x, y) = moved(from, to);
        let binned = register(&first, &second, &Options::default()).unwrap();
        let off = (binned.x - x).hypot(binned.y - y) / 4.0;
        assert!(
            off <= 0.1,
            "{binned:?} for ({x}, {y}) sites: {off:.3} of its pixel"
        );
        assert!(binned.is_sure(), "{binned:?}");
        if cut {
            let cut = register(&first, &second, &CUT).unwrap();
            let off = (cut.x - x).hypot(cut.y - y) / 2.0;
            assert!(
                off <= 0.1,
                "{cut:?} for ({x}, {y}) sites: {off:.3} of its pixel"
            );
            assert!(cut.is_sure(), "{cut:?}");
        }
    }
}

#[test]
fn each_format_and_a_section_of_tissue_register_alike() {
    // A section of tissue, 4 µm thick, on a smaller sensor; its moves in each of the
    // simulator's formats: 12 bits of 16, 16 bits, and a byte.
    let tissue = SimCameraSettings {
        width: 768,
        height: 512,
        specimen: SpecimenConfig::Tissue(TissueConfig::default()),
        ..SimCameraSettings::default()
    };
    let b = Bench::new(&tissue);
    let z = b.camera.truth().unwrap().in_focus_z;
    let rggb = BayerPattern::Rggb;
    for format in [
        PixelFormat::Bayer16 {
            pattern: rggb,
            significant_bits: 12,
        },
        PixelFormat::Bayer16 {
            pattern: rggb,
            significant_bits: 16,
        },
        PixelFormat::Bayer8 { pattern: rggb },
    ] {
        b.set_format(format);
        b.to(2_000.0, 1_500.0, z);
        let (from, first) = (b.origin(), b.snap());
        assert_eq!(first.layout().format, format);
        b.to(2_000.0 - 9.3, 1_500.0 + 4.45, z);
        let (to, second) = (b.origin(), b.snap());
        let (x, y) = moved(from, to);
        // 384 × 256 tiles, the square 256 of them cut from the middle: a tile a pixel.
        let shift = register(&first, &second, &Options::default()).unwrap();
        let off = (shift.x - x).hypot(shift.y - y) / 2.0;
        assert!(off <= 0.1, "{format:?}: {shift:?} for ({x}, {y}): {off:.3}");
        assert!(shift.is_sure(), "{format:?}: {shift:?}");
    }
}

#[test]
fn a_field_with_nothing_in_it_is_said_unsure() {
    // Clear glass at the defaults: its light uneven and vignetted, the same in every frame,
    // and each frame's noise its own.
    let glass = SimCameraSettings {
        specimen: SpecimenConfig::Glass(GlassConfig::default()),
        ..SimCameraSettings::default()
    };
    let b = Bench::new(&glass);
    b.to(1_000.0, 1_000.0, 0.0);
    let first = b.snap();
    b.to(1_020.0, 990.0, 0.0);
    let second = b.snap();
    for options in [Options::default(), CUT] {
        let shift = register(&first, &second, &options).unwrap();
        assert!(!shift.is_sure(), "{options:?}: {shift:?}");
    }
    // The same frame twice is sure, and still.
    let same = register(&first, &first, &Options::default()).unwrap();
    assert!(
        same.is_sure() && same.x.abs() < 1e-9 && same.y.abs() < 1e-9,
        "{same:?}"
    );
}
