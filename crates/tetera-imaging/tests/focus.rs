//! Sharpness on the simulator (P3.01): each measure greatest at the simulator's focus, through
//! a stack about it, on its defaults, on a tilted slide, on a section of tissue, and in each
//! of its formats.

use std::sync::Arc;
use std::time::Duration;
use tetera_core::frame::{BayerPattern, PixelFormat};
use tetera_core::{Cancel, Clock, Frame, ManualClock, StagePos, Um};
use tetera_hal::camera::{Camera, CameraConfig};
use tetera_hal::fake::stage::{FakeStage, Pace};
use tetera_hal::stage::Stage;
use tetera_imaging::focus::{Measure, sharpness};
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_sample::{BlobConfig, SpecimenConfig, Surface, TissueConfig};

/// The safety net: past it a test fails rather than hangs. Never a measure: frames are drawn
/// on rayon's pool, which the tests share.
const NET: Duration = Duration::from_secs(60);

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

    /// Sets the camera to `format`, as it is otherwise by default.
    fn set_format(&self, format: PixelFormat) {
        let config = CameraConfig {
            format,
            ..self.camera.capabilities().default_config()
        };
        self.camera.configure(&config).expect("the format");
    }
}

/// The simulator's defaults, its focus raised to 100 µm, within the fake stage's travel from
/// 0, so that a stack can be taken below it.
fn raised() -> SimCameraSettings {
    SimCameraSettings {
        focus_z_um: 100.0,
        ..SimCameraSettings::default()
    }
}

/// Asserts that each measure, through a stack at (`x`, `y`) from `reach` steps of `step` µm
/// below the simulator's focus to `reach` above, is greatest at its focus and falls away
/// step by step on either side.
fn peaks_at_focus(what: &str, b: &Bench, (x, y): (f64, f64), step: f64, reach: i32) {
    b.to(x, y, 0.0);
    let focus = b.camera.truth().expect("its truth").in_focus_z;
    let heights: Vec<f64> = (-reach..=reach)
        .map(|k| focus + f64::from(k) * step)
        .collect();
    let mut values: [Vec<f64>; 4] = Default::default();
    for &z in &heights {
        b.to(x, y, z);
        let frame = b.snap();
        for (m, v) in Measure::ALL.into_iter().zip(&mut values) {
            v.push(sharpness(&frame, m).expect("a sharpness"));
        }
    }
    let middle = reach as usize;
    for (m, v) in Measure::ALL.into_iter().zip(&values) {
        let best = (0..v.len()).max_by(|&i, &j| v[i].total_cmp(&v[j]));
        assert_eq!(best, Some(middle), "{what}, {m:?}: at {heights:?}, {v:?}");
        for k in 1..=middle {
            assert!(
                v[middle + k] < v[middle + k - 1],
                "{what}, {m:?} above: {v:?}"
            );
            assert!(
                v[middle - k] < v[middle - k + 1],
                "{what}, {m:?} below: {v:?}"
            );
        }
    }
}

#[test]
fn each_measure_is_greatest_at_the_simulators_focus_on_its_defaults() {
    // 1,600 × 1,200 sites of 0.24 µm on the slide, its blobs, through the 10× NA 0.28, in
    // its uneven, vignetted light: a depth of field of 8 µm, stepped through by a quarter.
    let b = Bench::new(&raised());
    peaks_at_focus("the defaults", &b, (1_000.0, 1_000.0), 2.0, 3);
}

#[test]
fn and_on_a_tilted_slide() {
    // Tilted 10 µm a mm across and 5 down, about the slide's origin: 15 µm higher here, and
    // 4 µm higher at the field's right than at its left.
    let tilted = SimCameraSettings {
        specimen: SpecimenConfig::Blobs(BlobConfig {
            surface: Surface {
                tilt: [10.0, 5.0],
                ..Surface::FLAT
            },
            ..BlobConfig::default()
        }),
        ..SimCameraSettings::default()
    };
    let b = Bench::new(&tilted);
    b.to(1_000.0, 1_000.0, 0.0);
    let focus = b.camera.truth().unwrap().in_focus_z;
    assert!((focus - 15.25).abs() < 0.01, "{focus}");
    peaks_at_focus("a tilted slide", &b, (1_000.0, 1_000.0), 2.0, 3);
}

#[test]
fn and_on_a_section_of_tissue() {
    // 4 µm thick, in focus halfway through, on a smaller sensor.
    let tissue = SimCameraSettings {
        width: 768,
        height: 512,
        specimen: SpecimenConfig::Tissue(TissueConfig::default()),
        ..raised()
    };
    let b = Bench::new(&tissue);
    peaks_at_focus("tissue", &b, (2_000.0, 1_500.0), 2.0, 3);
}

#[test]
fn and_in_each_of_its_formats() {
    let small = SimCameraSettings {
        width: 768,
        height: 512,
        ..raised()
    };
    let b = Bench::new(&small);
    let rggb = BayerPattern::Rggb;
    for format in [
        PixelFormat::Bayer16 {
            pattern: rggb,
            significant_bits: 16,
        },
        PixelFormat::Bayer8 { pattern: rggb },
    ] {
        b.set_format(format);
        peaks_at_focus(&format!("{format:?}"), &b, (1_500.0, 800.0), 2.0, 3);
    }
}
