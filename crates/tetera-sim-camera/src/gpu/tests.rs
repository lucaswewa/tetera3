//! The camera's GPU rendering against its CPU twin: each stage alone, then whole frames, on a
//! CUDA device (`TETERA_CUDA=1`); and each kernel built broken on purpose, its fault caught
//! by the same comparison. What needs no device runs everywhere.

use super::*;
use crate::field::{self as cpu, Motion, Mount};
use crate::light::Light;
use crate::optics::{self, Optics};
use crate::render::{self, Shot};
use crate::sensor::{self, Exposure, FixedPattern, SensorModel};
use std::time::Duration;
use tetera_compute::kernels::sim::defined;
use tetera_compute::twin::{Comparison, Tolerance, compare};
use tetera_compute::{CudaBackend, cuda_or_skip};
use tetera_core::frame::BayerPattern;
use tetera_sim_sample::gpu::GpuRenderer;
use tetera_sim_sample::{
    BlobConfig, Blobs, Glass, GlassConfig, Options, Surface, Tissue, TissueConfig,
};

/// The bound a field keeps to its CPU twin's: each irradiance within 2 × 10⁻⁶ of itself, and
/// 10⁻⁴ photoelectrons a ms. The blurs are the CPU's to the bit; only CUDA's logarithm and
/// power differ from the CPU's, in their last bits: 3.5 × 10⁻⁷ of a value at most, as
/// measured.
const FIELD: Tolerance = Tolerance {
    absolute: 1e-4,
    relative: 2e-6,
};

/// The bound a raw frame keeps to its CPU twin's: each count within 1 of it. A field a hair
/// from the CPU's can tip a count's rounding, or a Poisson draw by an electron.
const RAW: Tolerance = Tolerance::absolute(1.0);

/// The share of a raw frame's counts that may differ from the CPU's at all, drawn from the
/// same light: 0.01 %. As measured, 0.003 % at most.
const RAW_APART: f64 = 1e-4;

/// The share that may differ where the GPU draws the specimen's tiles too: 0.2 %. Its light
/// is then within the H&E tiles' bound of the CPU's, and more counts tip; 0.08 %, as
/// measured.
const DRAWN_APART: f64 = 2e-3;

#[test]
fn until_one_is_installed_the_cpu_draws() {
    // No test installs the process's renderer: every other test's cameras draw on the CPU,
    // as they expect.
    assert!(renderer().is_none());
}

#[test]
fn three_boxes_reach_as_far_as_the_cpus() {
    for sigma in [3.01f32, 3.5, 5.0, 7.3, 12.0, 20.0, 33.3, 48.0] {
        let radii = box_radii(f64::from(sigma));
        assert_eq!(radii.iter().sum::<u32>(), optics::reach(sigma), "σ {sigma}");
    }
}

#[test]
fn the_kernels_constants_are_the_sensors() {
    let exact: Vec<f32> = (defined("POISSON_EXACT").unwrap().iter())
        .map(|t| t.parse().unwrap())
        .collect();
    assert_eq!(exact, [sensor::POISSON_EXACT]);
}

fn exposure() -> Exposure {
    Exposure {
        time: Duration::from_millis(10),
        gain: 1.0,
        bits: 12,
        binning: (1, 1),
        averaged: 1,
    }
}

fn shot(model: &SensorModel) -> Shot<'_> {
    Shot {
        model,
        exposure: exposure(),
        pattern: BayerPattern::Rggb,
        seed: 7,
        frame: 3,
    }
}

/// A frame of 320 × 240 pixels from site (600, 400) of the default sensor, 1,600 × 1,200
/// sites of 2.4 µm, its middle looking at (1,000, 1,000) µm.
fn framing() -> Framing {
    Framing {
        first: (600, 400),
        width: 320,
        height: 240,
        ..Framing::whole(PointUm::new(1_000.0, 1_000.0), (1_600, 1_200), 2.4)
    }
}

/// A scene of `specimen`, or none.
fn scene<'a>(
    specimen: Option<&'a dyn Specimen>,
    optics: Optics,
    light: Light,
    focus: f64,
    motion: Motion,
) -> Scene<'a> {
    Scene {
        specimen,
        optics,
        light,
        focus,
        motion,
        dust: &[],
    }
}

#[test]
fn a_readout_is_the_shots() {
    let model = SensorModel::default();
    let r = readout(&shot(&model), &framing());
    assert_eq!(
        (r.fixed, r.ms, r.bits, r.first),
        (None, 10.0, 12, (600, 400))
    );
    assert_eq!((r.seed, r.frame), (Seed::new(7).0, 3));
    assert_eq!(r.black_level, 100.0);
    let hot_alone = SensorModel {
        fixed: FixedPattern {
            hot_dark_current: 50.0,
            ..FixedPattern::NONE
        },
        ..model
    };
    assert_eq!(
        readout(&shot(&hot_alone), &framing()).fixed,
        None,
        "as the CPU's"
    );
    let patterned = SensorModel {
        fixed: FixedPattern {
            offset: 1.5,
            response: 0.01,
            hot_fraction: 0.001,
            hot_dark_current: 50.0,
        },
        ..model
    };
    let fixed = readout(&shot(&patterned), &framing()).fixed.unwrap();
    assert_eq!((fixed.offset, fixed.hot_dark_current), (1.5, 50.0));
    let grbg = Shot {
        pattern: BayerPattern::Grbg,
        ..shot(&model)
    };
    assert_eq!(readout(&grbg, &framing()).pattern, (1, 0));
}

#[test]
fn bare_glass_needs_no_planes_and_a_tilted_section_weighs_its_levels() {
    let glass = Glass::new(GlassConfig::default()).unwrap();
    let light = Light::default();
    let s = scene(Some(&glass), Optics::default(), light, 2.0, Motion::STILL);
    let plan = Plan::new(&glass, &s, &framing());
    assert!(plan.groups.is_empty());
    assert_eq!(plan.shape(&framing()).padded, (320, 240));
    let tilted = tilted();
    let s = scene(
        Some(&tilted),
        Optics::dry(40.0, 0.65),
        light,
        2.0,
        Motion::STILL,
    );
    let plan = Plan::new(&tilted, &s, &framing());
    assert!(plan.levels.count > 1, "{:?}", plan.levels);
    let shape = plan.shape(&framing());
    assert!(shape.weighted && shape.grid.is_none());
    assert_eq!(shape.padded.0 - 320, 2 * plan.margin);
}

#[test]
fn far_from_focus_the_depth_groups_are_drawn_as_one_as_on_the_cpu() {
    let tissue = Tissue::with(TissueConfig::default(), &Options::cpu()).unwrap();
    let groups = |focus| {
        let optics = Optics::dry(40.0, 0.65);
        let s = scene(
            Some(&tissue),
            optics,
            Light::default(),
            focus,
            Motion::STILL,
        );
        let plan = Plan::new(&tissue, &s, &framing());
        (plan.groups.iter())
            .map(|(g, _)| (g.first, g.count))
            .collect::<Vec<_>>()
    };
    // Focused in the section, its groups are each blurred for their own depth.
    let near = groups(2.0);
    assert!(near.len() > 1, "{near:?}");
    // Far above it, each is blurred as far as a frame's blur goes: drawn as one.
    let layers: u8 = near.iter().map(|&(_, count)| count).sum();
    assert_eq!(groups(200.0), [(0, layers)]);
}

// The twins, on a CUDA device.

fn sim(gpu: &CudaBackend) -> Sim {
    Sim::new(gpu).unwrap()
}

/// A sequence of numbers that looks random, and is the same every run.
fn plane(w: u32, h: u32, seed: u32) -> Vec<[f32; 3]> {
    let mut x = seed.wrapping_mul(0x9E37_79B9) | 1;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x >> 8) as f32 / 16_777_216.0
    };
    (0..w * h).map(|_| [next(), next(), next()]).collect()
}

fn flat3(values: &[[f32; 3]]) -> Vec<f32> {
    values.iter().flatten().copied().collect()
}

/// How `sigma` blurs on the device, as a frame's level does.
fn blur_of(sigma: f32, weights: &[f32]) -> Blur<'_> {
    if sigma <= EXACT {
        Blur::Gaussian(weights)
    } else {
        Blur::Boxes(box_radii(f64::from(sigma)))
    }
}

/// `sim`'s blur of a plane against the CPU's, at `sigma`.
fn blurred(sim: &Sim, w: u32, h: u32, sigma: f32) -> Comparison {
    let source = plane(w, h, sigma.to_bits());
    let weights = optics::gaussian(sigma);
    let gpu = sim.blur(&source, w, h, &blur_of(sigma, &weights)).unwrap();
    let cpu = optics::blur(&source, w, h, sigma);
    compare(&flat3(&cpu), &flat3(&gpu), Tolerance::EXACT).unwrap()
}

#[test]
fn blurs_are_the_cpus_to_the_bit() {
    let gpu = cuda_or_skip!();
    let sim = sim(&gpu);
    for sigma in [0.0, 0.3, 1.0, 2.5, 3.0, 3.2, 7.7, 25.0, 48.0] {
        for (w, h) in [(197, 131), (64, 300), (1, 9)] {
            let c = blurred(&sim, w, h, sigma);
            c.check()
                .unwrap_or_else(|e| panic!("σ {sigma}, {w} × {h}: {e}"));
        }
    }
}

#[test]
fn the_broken_blurs_are_caught() {
    let gpu = cuda_or_skip!();
    let broken = Sim::broken(&gpu).unwrap();
    // The Gaussian's rows a pixel off, and the boxes a repeat of their edge short.
    for sigma in [1.5, 10.0] {
        let c = blurred(&broken, 197, 131, sigma);
        assert!(!c.passes(), "σ {sigma}: the fault went unseen: {c}");
    }
}

/// A section of tissue, drawn on the CPU, its lower face tilted 20 µm a mm.
fn tilted() -> Tissue {
    let config = TissueConfig {
        surface: Surface {
            tilt: [20.0, -8.0],
            pivot: (1_000.0, 1_000.0),
            ..Surface::FLAT
        },
        ..TissueConfig::default()
    };
    Tissue::with(config, &Options::cpu()).unwrap()
}

/// The specimens the twins draw: each drawn on the CPU, so that the field's twins see the
/// same light, to the bit, and differ only by the field's kernels.
struct Specimens {
    blobs: Blobs,
    tissue: Tissue,
    tilted: Tissue,
}

impl Specimens {
    fn new() -> Self {
        Self {
            blobs: Blobs::with(BlobConfig::default(), &Options::cpu()).unwrap(),
            tissue: Tissue::with(TissueConfig::default(), &Options::cpu()).unwrap(),
            tilted: tilted(),
        }
    }
}

/// The stage moving at 2 mm a second across and 0.5 down, its rows exposed 10 ms each and
/// read 20 µs apart.
const MOVING: Motion = Motion {
    velocity: (2_000.0, 500.0),
    exposure: 0.01,
    line_time: 20e-6,
};

/// Dust on the optics, on the default sensor: three specks over the frame [`framing`] gives,
/// one wide and faint and one small.
static DUST: [dust::Speck; 3] = [
    dust::Speck {
        centre: (760.0, 520.0),
        radius: 30.0,
        depth: 0.12,
    },
    dust::Speck {
        centre: (640.0, 600.0),
        radius: 12.0,
        depth: 0.08,
    },
    dust::Speck {
        centre: (900.0, 450.0),
        radius: 45.0,
        depth: 0.05,
    },
];

/// The scenes the twins draw, by name.
fn scenes(s: &Specimens) -> Vec<(&'static str, Scene<'_>)> {
    let light = Light::default();
    let scene = |specimen, optics, focus, motion| scene(specimen, optics, light, focus, motion);
    let (blobs, tissue, tilted): (&dyn Specimen, &dyn Specimen, &dyn Specimen) =
        (&s.blobs, &s.tissue, &s.tilted);
    let ten = Optics::default();
    let forty = Optics::dry(40.0, 0.65);
    vec![
        ("the light alone", scene(None, ten, 0.0, Motion::STILL)),
        (
            "blobs in focus",
            scene(Some(blobs), ten, 0.0, Motion::STILL),
        ),
        (
            "blobs 40 µm off",
            scene(Some(blobs), ten, 40.0, Motion::STILL),
        ),
        (
            "tissue in focus",
            scene(Some(tissue), ten, 2.0, Motion::STILL),
        ),
        (
            "tissue at 40×",
            scene(Some(tissue), forty, 2.0, Motion::STILL),
        ),
        (
            "tissue 6 µm off",
            scene(Some(tissue), forty, 8.0, Motion::STILL),
        ),
        (
            "tilted tissue",
            scene(Some(tilted), forty, 2.0, Motion::STILL),
        ),
        ("blobs moving", scene(Some(blobs), ten, 0.0, MOVING)),
        ("tissue moving", scene(Some(tissue), forty, 2.0, MOVING)),
        ("tilted, moving", scene(Some(tilted), forty, 3.0, MOVING)),
        (
            "dust on the optics",
            Scene {
                dust: &DUST,
                ..scene(Some(tissue), ten, 2.0, Motion::STILL)
            },
        ),
    ]
}

/// [`framing`]'s frame, the camera turned `degrees` on its mount and mirrored or not.
fn turned(degrees: f64, flipped: bool) -> Framing {
    Framing {
        mount: Mount {
            rotation_deg: degrees,
            flipped,
        },
        ..framing()
    }
}

/// `scene`'s field through `framing`, by `sim` and by the CPU, compared.
fn fields(sim: &Sim, scene: &Scene<'_>, framing: &Framing) -> Comparison {
    let gpu = field(sim, scene, framing)
        .unwrap()
        .expect("room for a frame");
    let cpu = cpu::field(scene, framing).unwrap();
    assert_eq!((gpu.width, gpu.height), (cpu.width, cpu.height));
    compare(&flat3(&cpu.rgb), &flat3(&gpu.rgb), FIELD).unwrap()
}

#[test]
fn the_field_is_the_cpus() {
    let gpu = cuda_or_skip!();
    let sim = sim(&gpu);
    let specimens = Specimens::new();
    let binned = Framing {
        first: (300, 200),
        binning: 2,
        width: 300,
        height: 200,
        ..framing()
    };
    for framing in [framing(), binned] {
        for (name, scene) in scenes(&specimens) {
            let c = fields(&sim, &scene, &framing);
            eprintln!("{name}, binned {}: {c}", framing.binning);
            c.check()
                .unwrap_or_else(|e| panic!("{name}, binned {}: {e}", framing.binning));
        }
    }
}

#[test]
fn a_turned_or_mirrored_frame_is_the_cpus() {
    let gpu = cuda_or_skip!();
    let sim = sim(&gpu);
    let specimens = Specimens::new();
    let binned = Framing {
        first: (300, 200),
        binning: 2,
        width: 300,
        height: 200,
        ..turned(-30.0, true)
    };
    let framings = [
        ("turned 0.6°", turned(0.6, false)),
        ("turned -30° and mirrored", turned(-30.0, true)),
        ("turned, mirrored and binned", binned),
        ("mirrored", turned(0.0, true)),
    ];
    for (how, framing) in framings {
        for (name, scene) in scenes(&specimens) {
            let c = fields(&sim, &scene, &framing);
            eprintln!("{name}, {how}: {c}");
            c.check().unwrap_or_else(|e| panic!("{name}, {how}: {e}"));
        }
    }
    // Its raw frames, from a patterned sensor with crosstalk.
    let patterned = SensorModel {
        fixed: FixedPattern {
            offset: 3.0,
            response: 0.01,
            hot_fraction: 2e-4,
            hot_dark_current: 40_000.0,
        },
        crosstalk: [[0.82, 0.15, 0.03], [0.08, 0.84, 0.08], [0.03, 0.17, 0.80]],
        ..SensorModel::default()
    };
    for (name, scene) in scenes(&specimens).into_iter().skip(4).step_by(3) {
        let (c, share) = raws(&sim, &scene, &turned(0.6, false), &shot(&patterned));
        eprintln!("{name}, turned 0.6°: {c}; {share:.5} apart");
        c.check().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(share <= RAW_APART, "{name}: {share} of the counts apart");
    }
}

/// `scene`'s raw frame, by `sim` and by the CPU, compared: the comparison within [`RAW`],
/// and the share of counts apart at all.
fn raws(sim: &Sim, scene: &Scene<'_>, framing: &Framing, shot: &Shot<'_>) -> (Comparison, f64) {
    let gpu = raw(sim, scene, framing, shot)
        .unwrap()
        .expect("room for a frame");
    let cpu = render::raw(scene, framing, shot).unwrap();
    let apart = compare(&cpu, &gpu, Tolerance::EXACT).unwrap().beyond;
    let share = apart as f64 / cpu.len() as f64;
    (compare(&cpu, &gpu, RAW).unwrap(), share)
}

#[test]
fn raw_frames_are_the_cpus_within_a_count() {
    let gpu = cuda_or_skip!();
    let sim = sim(&gpu);
    let specimens = Specimens::new();
    let quiet = SensorModel::default();
    let patterned = SensorModel {
        fixed: FixedPattern {
            offset: 1.5,
            response: 0.01,
            hot_fraction: 0.001,
            hot_dark_current: 50.0,
        },
        crosstalk: [[0.9, 0.08, 0.02], [0.05, 0.9, 0.05], [0.02, 0.08, 0.9]],
        ..SensorModel::default()
    };
    let models = [
        ("the default sensor", &quiet),
        ("a patterned one", &patterned),
    ];
    let shots = |model| {
        let base = shot(model);
        [
            base,
            Shot {
                exposure: Exposure {
                    bits: 8,
                    gain: 4.0,
                    ..exposure()
                },
                pattern: BayerPattern::Gbrg,
                ..base
            },
            Shot {
                exposure: Exposure {
                    bits: 16,
                    time: Duration::from_micros(150),
                    binning: (2, 2),
                    averaged: 4,
                    ..exposure()
                },
                pattern: BayerPattern::Bggr,
                frame: (1 << 33) + 5,
                ..base
            },
        ]
    };
    for (name, scene) in scenes(&specimens) {
        for (sensor, model) in models {
            for (k, shot) in shots(model).into_iter().enumerate() {
                let framing = Framing {
                    binning: shot.exposure.binning.0,
                    ..framing()
                };
                let (c, share) = raws(&sim, &scene, &framing, &shot);
                eprintln!("{name}, {sensor}, shot {k}: {c}; {share:.5} apart");
                let at = format!("{name}, {sensor}, shot {k}");
                c.check().unwrap_or_else(|e| panic!("{at}: {e}"));
                assert!(share <= RAW_APART, "{at}: {share} of the counts apart");
            }
        }
    }
}

#[test]
fn the_full_sensor_at_the_cameras_defaults_is_the_cpus() {
    let gpu = cuda_or_skip!();
    let sim = sim(&gpu);
    let specimens = Specimens::new();
    let model = SensorModel::default();
    let framing = Framing::whole(PointUm::new(1_000.0, 1_000.0), (1_600, 1_200), 2.4);
    let blobs = scene(
        Some(&specimens.blobs),
        Optics::default(),
        Light::default(),
        0.0,
        Motion::STILL,
    );
    let (c, share) = raws(&sim, &blobs, &framing, &shot(&model));
    eprintln!("the full sensor: {c}; {share:.5} apart");
    c.check().unwrap();
    assert!(share <= RAW_APART, "{share}");
}

#[test]
fn tissue_drawn_on_the_gpu_too_is_within_the_bounds() {
    let gpu = cuda_or_skip!();
    let sim = sim(&gpu);
    let options = Options {
        renderer: Some(Arc::new(GpuRenderer::new(sim.clone()))),
        ..Options::cpu()
    };
    let on_gpu = Tissue::with(TissueConfig::default(), &options).unwrap();
    let on_cpu = Tissue::with(TissueConfig::default(), &Options::cpu()).unwrap();
    let model = SensorModel::default();
    let forty = Optics::dry(40.0, 0.65);
    let at = |t: &Tissue| -> Vec<u16> {
        let s = scene(Some(t), forty, Light::default(), 2.0, Motion::STILL);
        if std::ptr::eq(t, &on_gpu) {
            raw(&sim, &s, &framing(), &shot(&model)).unwrap().unwrap()
        } else {
            render::raw(&s, &framing(), &shot(&model)).unwrap()
        }
    };
    let (gpu_raw, cpu_raw) = (at(&on_gpu), at(&on_cpu));
    let c = compare(&cpu_raw, &gpu_raw, RAW).unwrap();
    let apart = compare(&cpu_raw, &gpu_raw, Tolerance::EXACT)
        .unwrap()
        .beyond;
    eprintln!("tissue drawn on the GPU: {c}; {apart} apart");
    c.check().unwrap();
    assert!(apart as f64 <= DRAWN_APART * cpu_raw.len() as f64);
}

#[test]
fn the_renderer_draws_frames_and_refuses_what_the_cpu_refuses() {
    let gpu = cuda_or_skip!();
    let camera = GpuCamera::new(sim(&gpu));
    assert_eq!(camera.name(), "the GPU");
    let model = SensorModel::default();
    let scene = scene(
        None,
        Optics::default(),
        Light::default(),
        0.0,
        Motion::STILL,
    );
    let drawn = render::drawn(Some(&camera), &scene, &framing(), &shot(&model)).unwrap();
    assert_eq!(drawn.len(), 320 * 240);
    let bad = Shot {
        exposure: Exposure {
            bits: 10,
            ..exposure()
        },
        ..shot(&model)
    };
    let gpu_says = render::drawn(Some(&camera), &scene, &framing(), &bad).unwrap_err();
    let cpu_says = render::raw(&scene, &framing(), &bad).unwrap_err();
    assert_eq!(gpu_says.message(), cpu_says.message());
    assert!(gpu_says.to_string().contains("the GPU"), "{gpu_says}");
}

#[test]
fn a_frame_larger_than_a_specimen_draws_is_left_to_the_cpu() {
    let gpu = cuda_or_skip!();
    let sim = sim(&gpu);
    let blobs = Blobs::with(BlobConfig::default(), &Options::cpu()).unwrap();
    let light = Light::default();
    let scene = scene(Some(&blobs), Optics::default(), light, 0.0, Motion::STILL);
    // 6,000 × 6,000 pixels, more than the 2²⁵ a specimen draws at once.
    let huge = Framing::whole(PointUm::new(0.0, 0.0), (6_000, 6_000), 2.4);
    let model = SensorModel::default();
    assert!(raw(&sim, &scene, &huge, &shot(&model)).unwrap().is_none());
    assert!(field(&sim, &scene, &huge).unwrap().is_none());
    assert_eq!(sim.used(), 0);
}

#[test]
fn each_broken_stage_is_caught_alone() {
    let gpu = cuda_or_skip!();
    let broken = Sim::broken(&gpu).unwrap();
    let specimens = Specimens::new();
    let even = Light {
        unevenness: 0.0,
        ..Light::default()
    };
    let forty = Optics::dry(40.0, 0.65);
    let (tissue, tilted): (&dyn Specimen, &dyn Specimen) = (&specimens.tissue, &specimens.tilted);
    let alone = [
        // The light's twist turned, with no specimen.
        (
            "the light",
            scene(None, forty, Light::default(), 2.0, Motion::STILL),
        ),
        // The path's bilinear half a pixel off, the light even.
        ("the path", scene(Some(tissue), forty, even, 2.0, MOVING)),
        // Each level's weight blind to their spacing, the light even.
        (
            "the levels' weights",
            scene(Some(tilted), forty, even, 2.0, Motion::STILL),
        ),
        // The dust's shadows twice as wide, the light even and no specimen.
        (
            "the dust",
            Scene {
                dust: &DUST,
                ..scene(None, forty, even, 2.0, Motion::STILL)
            },
        ),
    ];
    for (stage, scene) in alone {
        let c = fields(&broken, &scene, &framing());
        assert!(!c.passes(), "{stage}: the fault went unseen: {c}");
    }
    // The path's bilinear, half a pixel off, on a turned frame of a still specimen too.
    let still = scene(Some(tissue), forty, even, 2.0, Motion::STILL);
    let c = fields(&broken, &still, &turned(0.6, false));
    assert!(!c.passes(), "the turned path: the fault went unseen: {c}");
    // The read noise drawn as the shot noise, on the CPU's own field.
    let model = SensorModel::default();
    let shot = shot(&model);
    let blobs: &dyn Specimen = &specimens.blobs;
    let still = scene(Some(blobs), forty, even, 2.0, Motion::STILL);
    let field = cpu::field(&still, &framing()).unwrap();
    let cpu_raw = sensor::expose(
        &field,
        &model,
        &shot.exposure,
        shot.pattern,
        shot.seed,
        shot.frame,
        framing().first,
    )
    .unwrap();
    let gpu_raw = broken
        .expose(&field.rgb, 320, 240, &readout(&shot, &framing()))
        .unwrap();
    let c = compare(&cpu_raw, &gpu_raw, RAW).unwrap();
    assert!(!c.passes(), "the sensor: the fault went unseen: {c}");
}

#[test]
fn the_sound_stages_pass_where_the_broken_fail() {
    // The same comparisons as the broken ones', on the sound kernels: what fails above is
    // each fault, not the comparison.
    let gpu = cuda_or_skip!();
    let sim = sim(&gpu);
    let specimens = Specimens::new();
    let even = Light {
        unevenness: 0.0,
        ..Light::default()
    };
    let scene = scene(
        Some(&specimens.tissue),
        Optics::dry(40.0, 0.65),
        even,
        2.0,
        MOVING,
    );
    fields(&sim, &scene, &framing()).check().unwrap();
    let still = Scene {
        motion: Motion::STILL,
        ..scene
    };
    fields(&sim, &still, &turned(0.6, false)).check().unwrap();
    let dusty = Scene {
        specimen: None,
        dust: &DUST,
        ..still
    };
    fields(&sim, &dusty, &framing()).check().unwrap();
    let model = SensorModel::default();
    let shot = shot(&model);
    let field = cpu::field(&scene, &framing()).unwrap();
    let cpu_raw = sensor::expose(
        &field,
        &model,
        &shot.exposure,
        shot.pattern,
        shot.seed,
        shot.frame,
        framing().first,
    )
    .unwrap();
    let gpu_raw = sim
        .expose(&field.rgb, 320, 240, &readout(&shot, &framing()))
        .unwrap();
    compare(&cpu_raw, &gpu_raw, RAW).unwrap().check().unwrap();
}
