//! The camera's rendering on the GPU (P1.22, ADR-0016): a frame's defocus, light, sensor
//! noise and mosaic drawn by `tetera-compute`'s simulator kernels, each the twin of the CPU's
//! in [`crate::field`], [`crate::optics`], [`crate::light`] and [`crate::sensor`], within the
//! bounds its tests hold it to.
//!
//! The camera asks [`renderer`] for what draws its frames as it is made. None is there until
//! the host installs one with [`install`], once it has a GPU; the server does, after it finds
//! its compute. Tests never install it, so the CPU draws theirs, and the twin tests make
//! their own [`GpuCamera`].
//!
//! **What runs where.** The host plans a frame as [`crate::field::field`] does: its levels,
//! the specimen's depth groups and their blurs, the margin, and each pixel's height. The
//! specimen draws each group's light as it always does, through its cache of tiles, which
//! `tetera-sim-sample`'s renderer draws on the GPU too, for tissue. The rest is the device's:
//! the light averaged along each row's path as the stage moves, each level's blur, the
//! densities, the light through them, and the sensor's exposure of it. The frame comes back
//! as its raw counts.
//!
//! Ported from Tetera's `tetera-sim` `gpu.rs` and its `field.rs` and `sensor.rs` launches.

use crate::field::{Field, Framing, MOST_BLUR, Motion, Scene};
use crate::levels::{Levels, footprint, heights};
use crate::light::blackbody;
use crate::optics::{DepthGroup, EXACT, Optics, depth_groups, gaussian, reach};
use crate::render::{Renderer, Shot};
use crate::sensor::{SensorModel, offset};
use rayon::prelude::*;
use std::sync::{Arc, Mutex, PoisonError};
use tetera_compute::CudaBackend;
use tetera_compute::kernels::sim::{
    Blur, Fixed, Frame, FrameShape, Level, Lighting, Path, Readout, Sim, Through, Weight,
};
use tetera_core::{PointUm, Result};
use tetera_sim_sample::gpu::Hook;
use tetera_sim_sample::noise::Seed;
use tetera_sim_sample::{Depth, MOST_PIXELS, Specimen, View};

/// The renderer [`install`] gave.
static RENDERER: Hook<dyn Renderer> = Hook::new();

/// Held while [`install`] makes the simulator's kernels, so that two never make them at once.
static INSTALLING: Mutex<()> = Mutex::new(());

/// What draws the camera's frames on the GPU: the one [`install`] gave, if it has been
/// called, and otherwise none, so the CPU draws them.
pub fn renderer() -> Option<Arc<dyn Renderer>> {
    RENDERER.get()
}

/// Makes `gpu` draw the frames of every simulated camera made from now on, and the tiles of
/// every H&E specimen: the simulator's kernels, made once, with a VRAM budget of their own
/// ([`tetera_compute::kernels::sim::BUDGET`]). Whether it did: not if it had already. An
/// error if the device can't take the kernels or the budget, and then the CPU draws.
pub fn install(gpu: &CudaBackend) -> Result<bool> {
    let _one = INSTALLING.lock().unwrap_or_else(PoisonError::into_inner);
    if RENDERER.get().is_some() {
        return Ok(false);
    }
    let sim = Sim::new(gpu)?;
    tetera_sim_sample::gpu::install(&sim);
    Ok(RENDERER.install(Arc::new(GpuCamera::new(sim))))
}

/// What draws the camera's frames on the GPU.
#[derive(Debug, Clone)]
pub struct GpuCamera {
    sim: Sim,
}

impl GpuCamera {
    /// One drawing with `sim`'s kernels.
    pub fn new(sim: Sim) -> Self {
        Self { sim }
    }
}

impl Renderer for GpuCamera {
    fn name(&self) -> &str {
        "the GPU"
    }

    fn raw(
        &self,
        scene: &Scene<'_>,
        framing: &Framing,
        shot: &Shot<'_>,
    ) -> Option<Result<Vec<u16>>> {
        raw(&self.sim, scene, framing, shot).transpose()
    }
}

/// The raw frame `shot` makes of `scene` through `framing`, drawn by `sim`:
/// [`crate::render::raw`]'s twin. None where the GPU leaves it to the CPU: a frame larger
/// than the specimen draws at once, or one its VRAM hasn't the room for.
pub fn raw(
    sim: &Sim,
    scene: &Scene<'_>,
    framing: &Framing,
    shot: &Shot<'_>,
) -> Result<Option<Vec<u16>>> {
    scene.optics.check()?;
    scene.light.check()?;
    shot.exposure.check()?;
    let Some(frame) = lit(sim, scene, framing)? else {
        return Ok(None);
    };
    frame.expose(&readout(shot, framing)).map(Some)
}

/// The field `framing`'s frame sees of `scene`, drawn by `sim`: [`crate::field::field`]'s
/// twin. None where the GPU leaves it to the CPU, as [`raw`] does.
pub fn field(sim: &Sim, scene: &Scene<'_>, framing: &Framing) -> Result<Option<Field>> {
    scene.optics.check()?;
    scene.light.check()?;
    let Some(frame) = lit(sim, scene, framing)? else {
        return Ok(None);
    };
    Ok(Some(Field {
        width: framing.width,
        height: framing.height,
        rgb: frame.field()?,
    }))
}

/// The frame on the device, its density added and its light through it.
fn lit<'a>(sim: &'a Sim, scene: &Scene<'_>, framing: &Framing) -> Result<Option<Frame<'a>>> {
    let plan = scene.specimen.map(|s| Plan::new(s, scene, framing));
    let shape = match &plan {
        Some(plan) => plan.shape(framing),
        None => FrameShape {
            width: framing.width,
            height: framing.height,
            padded: (framing.width, framing.height),
            grid: None,
            weighted: false,
        },
    };
    if shape.check().is_err() {
        // Larger than the specimen draws at once: the CPU says so as it always has.
        return Ok(None);
    }
    let Some(mut frame) = sim.frame(shape)? else {
        return Ok(None);
    };
    if let Some(plan) = &plan {
        plan.add(&mut frame, scene, framing)?;
    }
    let light = &scene.light;
    frame.light(&Lighting {
        intensity: light.intensity,
        warmth: blackbody(light.colour_temperature),
        unevenness: light.unevenness,
        vignetting: scene.optics.vignetting,
        first: framing.first,
        binning: framing.binning,
        sensor: framing.sensor,
    })?;
    Ok(Some(frame))
}

/// The most points a side the specimen's thickness is sampled at over a frame: the CPU's.
const THICKNESS_POINTS: u32 = 64;

/// A frame of a specimen, planned as the CPU's `add_density` plans it.
struct Plan<'a> {
    specimen: &'a dyn Specimen,
    levels: Levels,
    /// The depth groups, each with its blur at each level, merged where alike.
    groups: Vec<(DepthGroup, Vec<f32>)>,
    /// The margin drawn about the frame for the widest blur.
    margin: u32,
    /// Each pixel's height, where there are levels to weigh.
    heights: Option<Vec<f32>>,
    /// Where the stage moves: the grid each group is drawn on, its pixel and size.
    grid: Option<(f64, u32, u32)>,
}

impl<'a> Plan<'a> {
    fn new(specimen: &'a dyn Specimen, scene: &Scene<'_>, framing: &Framing) -> Self {
        let (optics, motion) = (&scene.optics, &scene.motion);
        let surface = specimen.surface();
        let levels = Levels::for_frame(&surface, optics, framing, motion);
        let thickness = thickest(
            specimen,
            footprint(optics, framing, motion),
            framing.pixel(optics),
        );
        let pitch = framing.pixel_pitch();
        let pixel = optics.pixel(pitch);
        let focus = |k: u32| scene.focus - levels.height(k);
        let sigma = |g: &DepthGroup, k: u32| {
            let (low, high) = g.range();
            let middle = f64::from(low + high) / 2.0;
            ((optics.blur(middle - focus(k)) / pixel) as f32).min(MOST_BLUR)
        };
        let mut groups: Vec<(DepthGroup, Vec<f32>)> = Vec::new();
        for g in depth_groups(optics, pitch, focus(levels.count / 2), thickness) {
            let blurs: Vec<f32> = (0..levels.count).map(|k| sigma(&g, k)).collect();
            match groups.last_mut() {
                Some((last, alike)) if *alike == blurs => last.count += g.count,
                _ => groups.push((g, blurs)),
            }
        }
        let widest = (groups.iter())
            .flat_map(|(_, blurs)| blurs.iter().copied())
            .fold(0.0, f32::max);
        let margin = reach(widest) + 1;
        let heights = (levels.count > 1).then(|| heights(&surface, optics, framing, motion));
        let grid = (!motion.is_still()).then(|| grid(optics, framing, motion, margin));
        Self {
            specimen,
            levels,
            groups,
            margin,
            heights,
            grid,
        }
    }

    /// What the frame takes on the device.
    fn shape(&self, framing: &Framing) -> FrameShape {
        // A specimen of no thickness, as bare glass is, adds nothing: no planes for it.
        let margin = if self.groups.is_empty() {
            0
        } else {
            self.margin
        };
        FrameShape {
            width: framing.width,
            height: framing.height,
            padded: (framing.width + 2 * margin, framing.height + 2 * margin),
            grid: self.grid.filter(|_| margin > 0).map(|(_, gw, gh)| (gw, gh)),
            weighted: self.heights.is_some() && margin > 0,
        }
    }

    /// Adds each group's density to `frame`.
    fn add(&self, frame: &mut Frame<'_>, scene: &Scene<'_>, framing: &Framing) -> Result<()> {
        if self.groups.is_empty() {
            return Ok(());
        }
        if let Some(heights) = &self.heights {
            frame.heights(heights)?;
        }
        let levels = &self.levels;
        for (group, blurs) in &self.groups {
            let drawn = self.transmitted(scene, framing, group.depth())?;
            let weights: Vec<Vec<f32>> = (blurs.iter())
                .map(|&sigma| {
                    if sigma <= EXACT {
                        gaussian(sigma)
                    } else {
                        Vec::new()
                    }
                })
                .collect();
            let at: Vec<Level<'_>> = (blurs.iter().zip(&weights).enumerate())
                .map(|(k, (&sigma, weights))| Level {
                    blur: if sigma <= EXACT {
                        Blur::Gaussian(weights)
                    } else {
                        Blur::Boxes(box_radii(f64::from(sigma)))
                    },
                    weight: self.heights.is_some().then(|| {
                        let k = k as u32;
                        Weight {
                            level: levels.height(k) as f32,
                            inv_step: (1.0 / levels.step) as f32,
                            lowest: k == 0,
                            highest: k + 1 == levels.count,
                        }
                    }),
                })
                .collect();
            match &drawn {
                Drawn::Still(through) => frame.add(Through::Still(through), &at)?,
                Drawn::Moving(grid, path) => frame.add(Through::Moving(grid, *path), &at)?,
            }
        }
        Ok(())
    }

    /// The light the specimen lets through at `depth`, as the CPU's `transmitted` draws it:
    /// still, on the frame's own pixels and the margin; moving, on the grid, for the device
    /// to average along each row's path.
    fn transmitted(&self, scene: &Scene<'_>, framing: &Framing, depth: Depth) -> Result<Drawn> {
        let (optics, motion) = (&scene.optics, &scene.motion);
        let p = framing.pixel(optics);
        let margin = self.margin;
        let m = f64::from(margin);
        let (w, h) = (framing.width + 2 * margin, framing.height + 2 * margin);
        let (x, y) = framing.position(optics, -m - 0.5, -m - 0.5);
        let Some((q, gw, gh)) = self.grid else {
            let view = View::new(PointUm::new(x, y), w, h, p).at(depth);
            return Ok(Drawn::Still(self.specimen.render(&view)?.rgb));
        };
        let (tx, ty) = motion.travel(framing.height);
        let origin = PointUm::new(x - (-tx).max(0.0) - q, y - (-ty).max(0.0) - q);
        let grid = self
            .specimen
            .render(&View::new(origin, gw, gh, q).at(depth))?;
        let path = Path {
            corner: (x, y),
            pixel: p,
            origin: (origin.x, origin.y),
            grid_pixel: q,
            grid: (gw, gh),
            velocity: motion.velocity,
            exposure: motion.exposure,
            line_time: motion.line_time,
            margin,
            samples: motion.samples(p),
        };
        Ok(Drawn::Moving(grid.rgb, path))
    }
}

/// A depth group's light, as the specimen drew it.
enum Drawn {
    /// On the padded frame's pixels.
    Still(Vec<[f32; 3]>),
    /// On the grid, and the path through it.
    Moving(Vec<[f32; 3]>, Path),
}

/// The grid a moving frame's groups are drawn on, as the CPU's `transmitted` lays it out:
/// wider by the travel each way the rows go, and a pixel more for the bilinear; at the
/// frame's pixel, or coarser where a long smear would take more pixels than the specimen
/// draws at once. Its pixel, µm, and its pixels across and down.
fn grid(optics: &Optics, framing: &Framing, motion: &Motion, margin: u32) -> (f64, u32, u32) {
    let p = framing.pixel(optics);
    let (w, h) = (framing.width + 2 * margin, framing.height + 2 * margin);
    let (tx, ty) = motion.travel(framing.height);
    let (span_x, span_y) = (f64::from(w) * p + tx.abs(), f64::from(h) * p + ty.abs());
    let grid_of = |q: f64| {
        let cells = |span: f64| (span / q).ceil() as u32 + 2;
        (q, cells(span_x), cells(span_y))
    };
    let fits = |(_, gw, gh): (f64, u32, u32)| u64::from(gw) * u64::from(gh) <= MOST_PIXELS;
    let mut grid_at = grid_of(p);
    while !fits(grid_at) {
        grid_at = grid_of(grid_at.0 * 1.25);
    }
    grid_at
}

/// The thickest `specimen` is over the box (`x0`, `y0`, `x1`, `y1`), sampled every 16 pixels
/// of `pixel` µm, at most [`THICKNESS_POINTS`] points a side: the CPU's `thickest`.
fn thickest(specimen: &dyn Specimen, (x0, y0, x1, y1): (f64, f64, f64, f64), pixel: f64) -> f32 {
    let points = |extent: f64| ((extent / (16.0 * pixel)).ceil() as u32).clamp(1, THICKNESS_POINTS);
    let (nx, ny) = (points(x1 - x0), points(y1 - y0));
    (0..=nx)
        .into_par_iter()
        .map(|i| {
            let x = x0 + (x1 - x0) * f64::from(i) / f64::from(nx);
            (0..=ny)
                .map(|j| {
                    let y = y0 + (y1 - y0) * f64::from(j) / f64::from(ny);
                    specimen.thickness(PointUm::new(x, y))
                })
                .fold(0.0, f32::max)
        })
        .reduce(|| 0.0, f32::max)
}

/// The radii of three box blurs that together blur about as a Gaussian of σ `sigma`: the
/// CPU's `optics::box_radii`.
fn box_radii(sigma: f64) -> [u32; 3] {
    let n = 3.0;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut lower = ideal.floor() as i64;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let lower = lower.max(1);
    let l = lower as f64;
    let narrow = ((12.0 * sigma * sigma - n * l * l - 4.0 * n * l - 3.0 * n) / (-4.0 * l - 4.0))
        .round()
        .clamp(0.0, n) as usize;
    std::array::from_fn(|i| {
        let width = if i < narrow { lower } else { lower + 2 };
        (width as u32 - 1) / 2
    })
}

/// How `shot` reads out a frame placed as `framing` is, as the kernels take it.
fn readout(shot: &Shot<'_>, framing: &Framing) -> Readout {
    let (model, exposure): (&SensorModel, _) = (shot.model, &shot.exposure);
    let f = model.fixed;
    // As the CPU's `FixedPattern::is_none`: a hot site's current alone draws no pattern.
    let none = f.offset == 0.0 && f.response == 0.0 && f.hot_fraction == 0.0;
    Readout {
        quantum_efficiency: model.quantum_efficiency,
        full_well: model.full_well,
        read_noise: model.read_noise,
        dark_current: model.dark_current,
        black_level: f32::from(model.black_level),
        electrons_per_count: model.electrons_per_count,
        fixed: (!none).then_some(Fixed {
            offset: f.offset,
            response: f.response,
            hot_fraction: f.hot_fraction,
            hot_dark_current: f.hot_dark_current,
        }),
        crosstalk: model.crosstalk,
        ms: exposure.time.as_secs_f32() * 1e3,
        gain: exposure.gain,
        bits: exposure.bits,
        binning: exposure.binning,
        averaged: exposure.averaged,
        pattern: offset(shot.pattern),
        seed: Seed::new(shot.seed).0,
        frame: shot.frame,
        first: framing.first,
    }
}

#[cfg(test)]
mod tests;
