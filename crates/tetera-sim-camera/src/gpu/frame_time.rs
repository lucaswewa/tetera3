//! Times the simulated camera's frames at its full sensor, 1,600 × 1,200 sites of 2.4 µm
//! through 10×/0.28 and 40×/0.65, raw counts of 12 bits: on the CUDA device, when this
//! machine has one, then on the CPU. Each scene's first frame, which draws the specimen's
//! tiles into its cache, then the median and 95th percentile of the frames after it. Where
//! the stage moves, each frame's field is where the stage has moved to at 15 frames a second,
//! so the cache draws tiles as it would. The specimen's cache is its default, 128 MiB, but
//! where a row says 512 MiB. It asserts nothing: its times are for P1.22's notes.
//!
//! ```text
//! cargo run -p tetera-sim-camera --release --example frame_time
//! ```

use std::sync::Arc;
use std::time::Duration;
use tetera_compute::Compute;
use tetera_compute::kernels::sim::Sim;
use tetera_core::frame::BayerPattern;
use tetera_core::{Clock, PointUm, Result, SystemClock};
use tetera_sim_camera::field::{Framing, Motion, Scene};
use tetera_sim_camera::gpu;
use tetera_sim_camera::light::Light;
use tetera_sim_camera::optics::Optics;
use tetera_sim_camera::render::{self, Shot};
use tetera_sim_camera::sensor::{Exposure, SensorModel};
use tetera_sim_sample::gpu::GpuRenderer;
use tetera_sim_sample::{BlobConfig, Blobs, Options, Specimen, Tissue, TissueConfig};

/// Frames timed after each scene's first, on the GPU and on the CPU.
const RUNS: (usize, usize) = (60, 12);

/// The frame rate the stage's travel between frames is reckoned at.
const FPS: f64 = 15.0;

/// A scene to time.
struct Case {
    name: &'static str,
    tissue: bool,
    optics: Optics,
    focus: f64,
    motion: Motion,
    /// The specimen's cache of tiles, bytes.
    cache: u64,
}

/// A cache of 512 MiB, beside the default's 128.
const LARGE: u64 = 512 << 20;

fn cases() -> Vec<Case> {
    let ten = Optics::default();
    let forty = Optics::dry(40.0, 0.65);
    let moving = Motion {
        velocity: (1_000.0, 250.0),
        exposure: 0.01,
        line_time: 20e-6,
    };
    let default = Options::cpu().cache;
    let case = |name, tissue, optics, focus, motion| Case {
        name,
        tissue,
        optics,
        focus,
        motion,
        cache: default,
    };
    let large = |c: Case| Case { cache: LARGE, ..c };
    vec![
        case("blobs, 10×, in focus", false, ten, 0.0, Motion::STILL),
        case("blobs, 10×, 30 µm off", false, ten, 30.0, Motion::STILL),
        case("blobs, 10×, moving", false, ten, 0.0, moving),
        case("tissue, 10×, in focus", true, ten, 2.0, Motion::STILL),
        case("tissue, 40×, in focus", true, forty, 2.0, Motion::STILL),
        case("tissue, 40×, 8 µm off", true, forty, 10.0, Motion::STILL),
        case("tissue, 40×, moving", true, forty, 2.0, moving),
        large(case(
            "tissue, 40×, in focus, 512 MiB",
            true,
            forty,
            2.0,
            Motion::STILL,
        )),
        large(case(
            "tissue, 40×, moving, 512 MiB",
            true,
            forty,
            2.0,
            moving,
        )),
    ]
}

/// What draws a frame: the GPU's renderer or the CPU's.
type Draw<'a> = &'a dyn Fn(&Scene<'_>, &Framing, &Shot<'_>) -> Result<Vec<u16>>;

/// The first frame's time, and the median and 95th percentile of the rest.
struct Times {
    first: Duration,
    median: Duration,
    p95: Duration,
}

impl Times {
    fn of(first: Duration, mut rest: Vec<Duration>) -> Self {
        rest.sort();
        let at = |q: usize| rest[(rest.len() * q / 100).min(rest.len() - 1)];
        Self {
            first,
            median: at(50),
            p95: at(95),
        }
    }
}

fn ms(d: Duration) -> String {
    format!("{:7.1}", d.as_secs_f64() * 1e3)
}

/// Times `case`'s frames, each drawn by `frame`, its specimen made with `options`.
fn time(
    clock: &dyn Clock,
    case: &Case,
    options: &Options,
    runs: usize,
    frame: Draw<'_>,
) -> Result<Times> {
    let options = Options {
        cache: case.cache,
        ..options.clone()
    };
    let specimen: Box<dyn Specimen> = if case.tissue {
        Box::new(Tissue::with(TissueConfig::default(), &options)?)
    } else {
        Box::new(Blobs::with(BlobConfig::default(), &options)?)
    };
    let model = SensorModel::default();
    let start = PointUm::new(1_000.0, 1_000.0);
    let mut times = Vec::with_capacity(runs + 1);
    for n in 0..=runs {
        // The stage's travel since the first frame, at the frame rate.
        let t = n as f64 / FPS;
        let (vx, vy) = case.motion.velocity;
        let centre = PointUm::new(start.x + vx * t, start.y + vy * t);
        let framing = Framing::whole(centre, (1_600, 1_200), 2.4);
        let scene = Scene {
            specimen: Some(specimen.as_ref()),
            optics: case.optics,
            light: Light::default(),
            focus: case.focus,
            motion: case.motion,
            dust: &[],
        };
        let shot = Shot {
            model: &model,
            exposure: Exposure {
                time: Duration::from_millis(10),
                gain: 1.0,
                bits: 12,
                binning: (1, 1),
                averaged: 1,
            },
            pattern: BayerPattern::Rggb,
            seed: 1,
            frame: n as u64,
        };
        let began = clock.now();
        let raw = frame(&scene, &framing, &shot)?;
        times.push(clock.now().saturating_since(began));
        assert_eq!(raw.len(), 1_600 * 1_200);
    }
    let first = times.remove(0);
    Ok(Times::of(first, times))
}

fn main() -> Result<()> {
    let clock = SystemClock::new();
    let cache = std::env::temp_dir()
        .join("tetera-sim-camera")
        .join("kernels");
    let compute = Compute::detect(&cache)?;
    println!("compute: {}", compute.why());
    let sim = match compute.cuda() {
        Some(cuda) => {
            println!("GPU: {} ({})", cuda.name(), cuda.info().name);
            Some(Sim::new(cuda)?)
        }
        None => None,
    };
    println!(
        "\n{:<30} {:>23}   {:>23}",
        "1,600 × 1,200, ms", "GPU: first median p95", "CPU: first median p95"
    );
    for case in cases() {
        let gpu_times = match &sim {
            Some(sim) => {
                let options = Options {
                    renderer: Some(Arc::new(GpuRenderer::new(sim.clone()))),
                    ..Options::cpu()
                };
                let draw = |scene: &Scene<'_>, framing: &Framing, shot: &Shot<'_>| {
                    (gpu::raw(sim, scene, framing, shot)?).ok_or_else(|| {
                        tetera_core::Error::busy("the simulator's VRAM hasn't the room")
                    })
                };
                Some(time(&clock, &case, &options, RUNS.0, &draw)?)
            }
            None => None,
        };
        let cpu_times = time(&clock, &case, &Options::cpu(), RUNS.1, &render::raw)?;
        let row = |t: &Times| format!("{} {} {}", ms(t.first), ms(t.median), ms(t.p95));
        println!(
            "{:<30} {:>23}   {:>23}",
            case.name,
            gpu_times.as_ref().map_or("-".into(), row),
            row(&cpu_times)
        );
    }
    Ok(())
}
