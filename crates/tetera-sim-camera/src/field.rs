//! The field (ADR-0016): what reaches the sensor, each frame pixel's irradiance in red, green
//! and blue, photoelectrons a ms at quantum efficiency 1, a site's worth.
//!
//! **Where each pixel looks.** The sensor's middle is on the optical axis, which looks at the
//! stage's x and y as the frame's first row begins; the slide's plane is as the camera sees
//! it, x to the right and y down, so the stage moved by +d moves the image by −d over the
//! pixel. A frame is a part of the sensor, its pixels each one site or several binned: the
//! light's unevenness and the vignetting are reckoned from its place on the whole sensor.
//!
//! **What it sees.** The specimen in groups of its depths, each as thick as the depth of
//! field and one centred on the focal plane at the frame's middle level ([`depth_groups`]),
//! drawn through [`Specimen::render`] on the frame's own pixels with a margin for the blur, as
//! the share of the light it lets through. Moving, each pixel averages its row's path through
//! its exposure, row by row as a rolling shutter reads them. Each group's light is blurred for
//! its distance from focus, at each of the frame's [`Levels`] where the slide is not flat, and
//! each pixel takes its share of each blur's optical density; the groups' densities add, and
//! the light comes through them. Groups blurred alike at every level, as all are far from
//! focus, are drawn as one. Blurring the light, not the stains, keeps the light a frame lets
//! through as it focuses, as a lens does. With no specimen, the field is the light alone.
//!
//! Ported from Tetera's simulator (`optics.rs`: the field, the motion and their tests); the
//! drawing through P1.02's specimens, and the margin drawn for the blur, are new.

use crate::levels::{Levels, footprint, heights};
use crate::light::{Light, blackbody};
use crate::optics::{DepthGroup, Optics, blur, depth_groups, reach};
use rayon::prelude::*;
use tetera_core::{PointUm, Result};
use tetera_sim_sample::{Depth, MOST_PIXELS, Specimen, View};

/// The blurriest a frame gets, a Gaussian's σ in pixels: past it, further defocus changes
/// nothing, as Tetera's camera held it.
pub const MOST_BLUR: f32 = 48.0;

/// The most points a side the specimen's thickness is sampled at over a frame.
const THICKNESS_POINTS: u32 = 64;

/// The stage's motion during a frame: its velocity, how long each row exposes, and the
/// rolling shutter's line time, row r starting r line times after row 0. The frame's middle
/// looks at where the stage was as row 0 began.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    /// µm a second, each way.
    pub velocity: (f64, f64),
    /// Each row's exposure, s.
    pub exposure: f64,
    /// From one row's start to the next's, s.
    pub line_time: f64,
}

impl Motion {
    /// Still.
    pub const STILL: Motion = Motion {
        velocity: (0.0, 0.0),
        exposure: 0.0,
        line_time: 0.0,
    };

    /// Whether no pixel moves over the frame.
    pub fn is_still(&self) -> bool {
        self.velocity == (0.0, 0.0) || (self.exposure == 0.0 && self.line_time == 0.0)
    }

    /// How far row `row`'s `k`th of `n` samples has moved, µm: at its share of the row's
    /// exposure.
    pub fn offset(&self, row: f64, k: u32, n: u32) -> (f64, f64) {
        let t = row * self.line_time + (f64::from(k) + 0.5) / f64::from(n) * self.exposure;
        (self.velocity.0 * t, self.velocity.1 * t)
    }

    /// How many samples a pixel averages along its path: one for each `pixel` µm the stage
    /// moves during an exposure, from 1 to 16.
    pub fn samples(&self, pixel: f64) -> u32 {
        let travel = self.velocity.0.hypot(self.velocity.1) * self.exposure / pixel;
        (travel.ceil() as u32).clamp(1, 16)
    }

    /// How far the field moves over a frame of `rows`, µm, each way: from the first row's
    /// start to the last row's end.
    pub fn travel(&self, rows: u32) -> (f64, f64) {
        let t = f64::from(rows) * self.line_time + self.exposure;
        (self.velocity.0 * t, self.velocity.1 * t)
    }
}

/// Where a frame's pixels lie on the sensor, and so where they look on the slide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Framing {
    /// Where the sensor's middle looks on the slide as the frame's first row begins, µm.
    pub centre: PointUm,
    /// The sensor's sites, across and down: its middle is on the optical axis.
    pub sensor: (u32, u32),
    /// A site's pitch, µm.
    pub pitch: f64,
    /// The frame's first pixel's first site, across and down.
    pub first: (u32, u32),
    /// Sites to a frame pixel, each way.
    pub binning: u32,
    /// The frame's width, pixels.
    pub width: u32,
    /// The frame's height, pixels.
    pub height: u32,
}

impl Framing {
    /// The whole of a sensor of `sensor` sites of `pitch` µm, a pixel a site, its middle
    /// looking at `centre`.
    pub fn whole(centre: PointUm, sensor: (u32, u32), pitch: f64) -> Self {
        Self {
            centre,
            sensor,
            pitch,
            first: (0, 0),
            binning: 1,
            width: sensor.0,
            height: sensor.1,
        }
    }

    /// A frame pixel's pitch on the sensor, µm: its sites' together.
    pub fn pixel_pitch(&self) -> f64 {
        self.pitch * f64::from(self.binning)
    }

    /// A frame pixel's side on the slide through `optics`, µm.
    pub fn pixel(&self, optics: &Optics) -> f64 {
        optics.pixel(self.pixel_pitch())
    }

    /// Where the middle of frame pixel (`col`, `row`) looks through `optics`, µm.
    pub fn position(&self, optics: &Optics, col: f64, row: f64) -> (f64, f64) {
        let site = optics.pixel(self.pitch);
        let b = f64::from(self.binning);
        let u = f64::from(self.first.0) + (col + 0.5) * b - f64::from(self.sensor.0) / 2.0;
        let v = f64::from(self.first.1) + (row + 0.5) * b - f64::from(self.sensor.1) / 2.0;
        (self.centre.x + u * site, self.centre.y + v * site)
    }

    /// Frame pixel (`col`, `row`)'s middle on the whole sensor, from −1 to 1 each way: where
    /// the light's unevenness and the vignetting are reckoned.
    pub fn place(&self, col: u32, row: u32) -> (f32, f32) {
        let b = f64::from(self.binning);
        let across = |first: u32, k: u32, size: u32| {
            ((f64::from(first) + (f64::from(k) + 0.5) * b) / f64::from(size) * 2.0 - 1.0) as f32
        };
        (
            across(self.first.0, col, self.sensor.0),
            across(self.first.1, row, self.sensor.1),
        )
    }

    /// The frame on the slide through `optics`, as the specimen draws it: its pixels, from
    /// its first pixel's corner, of the whole specimen.
    pub fn view(&self, optics: &Optics) -> View {
        let (x, y) = self.position(optics, -0.5, -0.5);
        View::new(
            PointUm::new(x, y),
            self.width,
            self.height,
            self.pixel(optics),
        )
    }

    /// The box on the slide the frame covers through `optics`: (x0, y0, x1, y1), µm.
    pub fn bounds(&self, optics: &Optics) -> (f64, f64, f64, f64) {
        let area = self.view(optics).area();
        (area.min.x, area.min.y, area.max.x, area.max.y)
    }
}

/// The field: each frame pixel's irradiance in red, green and blue, photoelectrons a ms at
/// quantum efficiency 1, a site's worth, row by row.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// Its width, pixels.
    pub width: u32,
    /// Its height, pixels.
    pub height: u32,
    /// Each pixel's irradiance.
    pub rgb: Vec<[f32; 3]>,
}

/// What a frame sees.
#[derive(Debug, Clone, Copy)]
pub struct Scene<'a> {
    /// The specimen; none when the slide is off the stage.
    pub specimen: Option<&'a dyn Specimen>,
    /// The objective.
    pub optics: Optics,
    /// The light.
    pub light: Light,
    /// The focal plane's height, µm above the slide's plane at the specimen's pivot.
    pub focus: f64,
    /// The stage's motion over the frame.
    pub motion: Motion,
}

/// The optical density of `light`, a share of the light that is blurred: held above 0 for
/// the logarithm.
fn density(light: f32) -> f32 {
    -light.max(f32::MIN_POSITIVE).log10()
}

/// Bilinear: `plane` (`w` × `h`) at (`x`, `y`) in its pixels, its pixels' middles at whole
/// numbers plus a half, held at its edges.
fn bilinear(plane: &[[f32; 3]], w: u32, h: u32, x: f64, y: f64) -> [f32; 3] {
    let (fx, fy) = (x - 0.5, y - 0.5);
    let (ix, iy) = (fx.floor(), fy.floor());
    let (tx, ty) = ((fx - ix) as f32, (fy - iy) as f32);
    let at = |i: f64, j: f64| {
        let c = (i as i64).clamp(0, i64::from(w) - 1) as usize;
        let r = (j as i64).clamp(0, i64::from(h) - 1) as usize;
        plane[r * w as usize + c]
    };
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn(|c| a[c] + t * (b[c] - a[c]));
    mix(
        mix(at(ix, iy), at(ix + 1.0, iy), tx),
        mix(at(ix, iy + 1.0), at(ix + 1.0, iy + 1.0), tx),
        ty,
    )
}

/// The thickest `specimen` is over the box (`x0`, `y0`, `x1`, `y1`), sampled every 16 pixels
/// of `pixel` µm, at most [`THICKNESS_POINTS`] points a side.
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

/// The share of the light `specimen` lets through at `depth`, on the frame's pixels and
/// `margin` more each way, row by row, the stage moving as `motion` says: still, drawn on the
/// frame's own pixels; moving, drawn wider by the travel and each pixel averaged along its
/// row's path through its exposure.
fn transmitted(
    specimen: &dyn Specimen,
    optics: &Optics,
    framing: &Framing,
    motion: &Motion,
    depth: Depth,
    margin: u32,
) -> Result<Vec<[f32; 3]>> {
    let p = framing.pixel(optics);
    let m = f64::from(margin);
    let (w, h) = (framing.width + 2 * margin, framing.height + 2 * margin);
    let (x, y) = framing.position(optics, -m - 0.5, -m - 0.5);
    if motion.is_still() {
        let view = View::new(PointUm::new(x, y), w, h, p).at(depth);
        return Ok(specimen.render(&view)?.rgb);
    }
    // Moving: a grid wider by the travel each way the rows go, and a pixel more for the
    // bilinear; at the frame's pixel, or coarser where a long smear would take more pixels
    // than the specimen draws at once.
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
    let (q, gw, gh) = grid_at;
    let origin = PointUm::new(x - (-tx).max(0.0) - q, y - (-ty).max(0.0) - q);
    let grid = specimen.render(&View::new(origin, gw, gh, q).at(depth))?;
    let samples = motion.samples(p);
    Ok((0..w as usize * h as usize)
        .into_par_iter()
        .map(|k| {
            let (i, j) = ((k % w as usize) as f64, (k / w as usize) as f64);
            let row = j - m;
            let mut sum = [0f32; 3];
            for s in 0..samples {
                let (dx, dy) = motion.offset(row, s, samples);
                let at = bilinear(
                    &grid.rgb,
                    gw,
                    gh,
                    (x + (i + 0.5) * p + dx - origin.x) / q,
                    (y + (j + 0.5) * p + dy - origin.y) / q,
                );
                for (s, t) in sum.iter_mut().zip(at) {
                    *s += t;
                }
            }
            sum.map(|s| s / samples as f32)
        })
        .collect())
}

/// The field `framing`'s frame sees of `scene`, on the CPU: the reference for the GPU's
/// (P1.22).
pub fn field(scene: &Scene<'_>, framing: &Framing) -> Result<Field> {
    scene.optics.check()?;
    scene.light.check()?;
    let (w, h) = (framing.width as usize, framing.height as usize);
    let mut od = vec![[0f32; 3]; w * h];
    if let Some(specimen) = scene.specimen {
        add_density(specimen, scene, framing, &mut od)?;
    }
    let warmth = blackbody(scene.light.colour_temperature);
    let rgb = (0..w * h)
        .into_par_iter()
        .map(|k| {
            let (u, v) = framing.place((k % w) as u32, (k / w) as u32);
            scene.light.at(warmth, scene.optics.vignetting, od[k], u, v)
        })
        .collect();
    Ok(Field {
        width: framing.width,
        height: framing.height,
        rgb,
    })
}

/// Adds the optical density of `specimen` to each of the frame's pixels in `od`: each depth
/// group's light, blurred for its distance from focus at each level, each pixel weighing the
/// levels by its own height.
fn add_density(
    specimen: &dyn Specimen,
    scene: &Scene<'_>,
    framing: &Framing,
    od: &mut [[f32; 3]],
) -> Result<()> {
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
    // The focal plane above the specimen's lower face at each level.
    let focus = |k: u32| scene.focus - levels.height(k);
    // The depth's groups, centred on the focal plane at the middle level; the other levels
    // take the same groups, each blurred for its own distance from focus.
    let sigma = |g: &DepthGroup, k: u32| {
        let (low, high) = g.range();
        let middle = f64::from(low + high) / 2.0;
        ((optics.blur(middle - focus(k)) / pixel) as f32).min(MOST_BLUR)
    };
    let mut groups: Vec<(DepthGroup, Vec<f32>)> = Vec::new();
    for g in depth_groups(optics, pitch, focus(levels.count / 2), thickness) {
        let blurs: Vec<f32> = (0..levels.count).map(|k| sigma(&g, k)).collect();
        match groups.last_mut() {
            // Blurred alike at every level, as all are far from focus: drawn as one.
            Some((last, alike)) if *alike == blurs => last.count += g.count,
            _ => groups.push((g, blurs)),
        }
    }
    let widest = (groups.iter())
        .flat_map(|(_, blurs)| blurs.iter().copied())
        .fold(0.0, f32::max);
    let margin = reach(widest) + 1;
    let heights = (levels.count > 1).then(|| heights(&surface, optics, framing, motion));
    let (w, padded) = (framing.width as usize, framing.width + 2 * margin);
    for (group, blurs) in &groups {
        let through = transmitted(specimen, optics, framing, motion, group.depth(), margin)?;
        for (k, &sigma) in blurs.iter().enumerate() {
            let blurred = blur(&through, padded, framing.height + 2 * margin, sigma);
            od.par_chunks_mut(w).enumerate().for_each(|(row, line)| {
                let from = (row + margin as usize) * padded as usize + margin as usize;
                for (col, (t, b)) in line.iter_mut().zip(&blurred[from..from + w]).enumerate() {
                    let weight = heights
                        .as_ref()
                        .map_or(1.0, |hs| levels.weight(k as u32, hs[row * w + col]));
                    if weight > 0.0 {
                        for (t, b) in t.iter_mut().zip(b) {
                            *t += weight * density(*b);
                        }
                    }
                }
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::light::{unevenness, vignette};
    use tetera_sim_sample::{Glass, GlassConfig, SpecimenConfig, Surface, Tissue, TissueConfig};

    fn near(a: f64, b: f64, tolerance: f64) -> bool {
        (a - b).abs() <= tolerance
    }

    /// A tissue section, as P1.02 makes it by default but for its surface.
    fn tissue(surface: Surface) -> Tissue {
        let config = TissueConfig {
            surface,
            ..TissueConfig::default()
        };
        Tissue::new(config).expect("a section")
    }

    /// A frame of `w` × `h` sites of 2.4 µm about (1,000, 1,000) µm.
    fn framing(w: u32, h: u32) -> Framing {
        Framing::whole(PointUm::new(1_000.0, 1_000.0), (w, h), 2.4)
    }

    fn even() -> Light {
        Light {
            unevenness: 0.0,
            ..Light::default()
        }
    }

    fn scene<'a>(specimen: &'a dyn Specimen, optics: Optics, focus: f64) -> Scene<'a> {
        Scene {
            specimen: Some(specimen),
            optics,
            light: even(),
            focus,
            motion: Motion::STILL,
        }
    }

    fn sharpness(f: &Field) -> f64 {
        let w = f.width as usize;
        (0..f.rgb.len() - 1)
            .filter(|k| (k + 1) % w != 0)
            .map(|k| f64::from(f.rgb[k + 1][1] - f.rgb[k][1]).powi(2))
            .sum()
    }

    fn mean(f: &Field) -> f64 {
        f.rgb.iter().map(|p| f64::from(p[1])).sum::<f64>() / f.rgb.len() as f64
    }

    /// Where on the default section a field of `w` × `h` µm about it is all tissue.
    fn all_tissue(section: &Tissue, w: f64, h: f64) -> PointUm {
        (0..400)
            .map(|i| {
                PointUm::new(
                    1_000.0 + f64::from(i % 20) * 150.0,
                    1_000.0 + f64::from(i / 20) * 150.0,
                )
            })
            .find(|c| {
                (0..49).all(|k| {
                    let at = PointUm::new(
                        c.x + (f64::from(k % 7) / 6.0 - 0.5) * w,
                        c.y + (f64::from(k / 7) / 6.0 - 0.5) * h,
                    );
                    section.tissue(at) > 0.5
                })
            })
            .expect("tissue")
    }

    #[test]
    fn a_frames_pixels_look_about_the_stage_and_its_place_is_the_sensors() {
        let o = Optics::dry(20.0, 0.42);
        let f = framing(192, 128);
        assert_eq!(f.position(&o, 95.5, 63.5), (1_000.0, 1_000.0), "the middle");
        let (x, y) = f.position(&o, 0.0, 0.0);
        assert!(near(x, 1_000.0 - 95.5 * 0.12, 1e-9) && near(y, 1_000.0 - 63.5 * 0.12, 1e-9));
        assert_eq!(f.place(0, 0), (-1.0 + 1.0 / 192.0, -1.0 + 1.0 / 128.0));
        let view = f.view(&o);
        assert!(near(view.origin.x, 1_000.0 - 96.0 * 0.12, 1e-9) && view.width == 192);
        // Binned 2 × 2 from site (64, 32): a pixel of two sites, where they look.
        let part = Framing {
            first: (64, 32),
            binning: 2,
            width: 16,
            height: 8,
            ..f
        };
        assert!(near(part.pixel(&o), 0.24, 1e-12) && part.pixel_pitch() == 4.8);
        let (x, y) = part.position(&o, 0.0, 0.0);
        assert!(near(x, 1_000.0 + (65.0 - 96.0) * 0.12, 1e-9), "{x}");
        assert!(near(y, 1_000.0 + (33.0 - 64.0) * 0.12, 1e-9), "{y}");
        let (u, v) = part.place(0, 0);
        assert!((u - (65.0 / 96.0 - 1.0)).abs() < 1e-6 && (v - (33.0 / 64.0 - 1.0)).abs() < 1e-6);
    }

    #[test]
    fn the_field_is_sharpest_in_focus_and_bare_glass_is_the_light() {
        let section = tissue(Surface::FLAT);
        let f = framing(192, 128);
        let o = Optics::dry(50.0, 0.55);
        let focused = field(&scene(&section, o, 2.0), &f).unwrap();
        assert_eq!(
            (focused.width, focused.height, focused.rgb.len()),
            (192, 128, 192 * 128)
        );
        let blurred = field(&scene(&section, o, 12.0), &f).unwrap();
        assert!(
            sharpness(&focused) > 2.0 * sharpness(&blurred),
            "{} against {}",
            sharpness(&focused),
            sharpness(&blurred)
        );
        assert_eq!(
            field(&scene(&section, o, 2.0), &f).unwrap(),
            focused,
            "the same twice"
        );
        // Glass: the light itself, dimmed only by the vignetting.
        let glass = Glass::new(GlassConfig::default()).unwrap();
        let bare = field(&scene(&glass, Optics::dry(20.0, 0.42), 2.0), &f).unwrap();
        let middle = bare.rgb[64 * 192 + 96];
        let warmth = blackbody(3_200.0);
        for c in 0..3 {
            let want = 1_000.0 * warmth[c] * vignette(1.0 / 192.0, 1.0 / 128.0, 0.15);
            assert!(
                near(f64::from(middle[c]), f64::from(want), 1e-2),
                "{middle:?}"
            );
        }
        assert!(bare.rgb[0][1] < middle[1] * 0.9, "the corners darker");
        // And with the slide off the stage, the same.
        let off = Scene {
            specimen: None,
            ..scene(&glass, Optics::dry(20.0, 0.42), 2.0)
        };
        assert_eq!(field(&off, &f).unwrap(), bare);
    }

    #[test]
    fn with_no_slide_the_field_is_the_light_its_unevenness_and_the_vignetting() {
        let light = Light::default();
        let f = framing(192, 128);
        let off = Scene {
            specimen: None,
            optics: Optics::dry(20.0, 0.42),
            light,
            focus: 0.0,
            motion: Motion::STILL,
        };
        let bare = field(&off, &f).unwrap();
        let warmth = blackbody(light.colour_temperature);
        let (u, v) = (1.0 / 192.0, 1.0 / 128.0);
        let middle = bare.rgb[64 * 192 + 96];
        for c in 0..3 {
            let expected = light.intensity
                * warmth[c]
                * unevenness(u, v, light.unevenness)
                * vignette(u, v, 0.15);
            assert!(
                near(f64::from(middle[c]), f64::from(expected), 1e-3),
                "{middle:?}"
            );
        }
        assert!(bare.rgb[0][1] < middle[1], "the corners darker");
        let dark = Scene {
            light: Light::DARK,
            ..off
        };
        assert!(field(&dark, &f).unwrap().rgb.iter().all(|p| *p == [0.0; 3]));
    }

    #[test]
    fn defocus_keeps_the_light_and_the_contrast_is_highest_in_focus() {
        // A lens spreads the light a section lets through, and neither makes nor takes any: a
        // frame's mean light is the same at any focus but for what the blur carries across its
        // edges, either way, and its contrast falls away from focus, at any scale. So the
        // normalised variance of its green, binned as autofocus bins it, is highest in focus.
        let section = tissue(Surface::FLAT);
        let o = Optics::dry(10.0, 0.25);
        let (w, h) = (480u32, 320u32);
        let p = o.pixel(2.4);
        let centre = all_tissue(&section, f64::from(w) * p, f64::from(h) * p);
        let f = Framing::whole(centre, (w, h), 2.4);
        let middle = f64::from(section.thickness(centre)) / 2.0;
        let at = |defocus: f64| {
            let field = field(&scene(&section, o, middle + defocus), &f).unwrap();
            let green: Vec<f64> = field.rgb.iter().map(|p| f64::from(p[1])).collect();
            let m = green.iter().sum::<f64>() / green.len() as f64;
            let (bw, bh) = (w as usize / 8, h as usize / 8);
            let binned: Vec<f64> = (0..bw * bh)
                .map(|k| {
                    let (bx, by) = (k % bw, k / bw);
                    (0..64)
                        .map(|j| green[(8 * by + j / 8) * w as usize + 8 * bx + j % 8])
                        .sum::<f64>()
                        / 64.0
                })
                .collect();
            let bm = binned.iter().sum::<f64>() / binned.len() as f64;
            let variance =
                binned.iter().map(|v| (v - bm).powi(2)).sum::<f64>() / binned.len() as f64;
            (m, variance / bm)
        };
        let (light_in_focus, in_focus) = at(0.0);
        for defocus in [-12.0, -6.0, -2.0, 2.0, 6.0, 12.0] {
            let (light, measure) = at(defocus);
            assert!(
                ((light - light_in_focus) / light_in_focus).abs() < 1e-3,
                "{defocus} µm out: {light} against {light_in_focus} in focus"
            );
            assert!(
                measure < in_focus,
                "{defocus} µm out: {measure} against {in_focus} in focus"
            );
        }
    }

    #[test]
    fn far_from_focus_a_frame_is_as_blurred_as_it_gets() {
        let section = tissue(Surface::FLAT);
        let o = Optics::dry(20.0, 0.42);
        let f = framing(96, 64);
        let far = field(&scene(&section, o, 400.0), &f).unwrap();
        let farther = field(&scene(&section, o, 4_000.0), &f).unwrap();
        assert_eq!(far, farther, "held at the most blur");
        let below = field(&scene(&section, o, -4_000.0), &f).unwrap();
        assert_eq!(far, below, "the same below");
        let reach = o.defocus_for_blur(f64::from(MOST_BLUR), o.pixel(2.4));
        assert!(reach > 20.0 && reach < 400.0, "{reach}");
    }

    #[test]
    fn a_binned_frame_sees_the_same_field_in_bigger_pixels() {
        let section = tissue(Surface::FLAT);
        let o = Optics::dry(20.0, 0.42);
        let fine = framing(192, 128);
        let coarse = Framing {
            binning: 2,
            width: 96,
            height: 64,
            ..fine
        };
        let a = field(&scene(&section, o, 2.0), &fine).unwrap();
        let b = field(&scene(&section, o, 2.0), &coarse).unwrap();
        assert_eq!((b.width, b.height), (96, 64));
        assert!(
            near(mean(&a), mean(&b), 0.01 * mean(&a)),
            "{} against {}",
            mean(&a),
            mean(&b)
        );
        // Each binned pixel's light is about its four sites' mean: a site's worth.
        let quad = |c: usize, r: usize| {
            (0..4)
                .map(|k| f64::from(a.rgb[(2 * r + k / 2) * 192 + 2 * c + k % 2][1]))
                .sum::<f64>()
                / 4.0
        };
        let diffs: Vec<f64> = (0..64 * 96)
            .map(|k| (quad(k % 96, k / 96) - f64::from(b.rgb[k][1])).abs())
            .collect();
        let average = diffs.iter().sum::<f64>() / diffs.len() as f64;
        let worst = diffs.iter().copied().fold(0.0, f64::max);
        assert!(
            average < 0.02 * mean(&a) && worst < 0.15 * mean(&a),
            "{average}, {worst}"
        );
    }

    #[test]
    fn a_part_of_the_sensor_is_the_wholes_field_there() {
        let section = tissue(Surface::FLAT);
        let o = Optics::dry(20.0, 0.42);
        let whole = framing(192, 128);
        let part = Framing {
            first: (40, 24),
            width: 64,
            height: 32,
            ..whole
        };
        let a = field(&scene(&section, o, 1.0), &whole).unwrap();
        let b = field(&scene(&section, o, 1.0), &part).unwrap();
        let mut worst = 0.0f32;
        for (k, p) in b.rgb.iter().enumerate() {
            let (c, r) = (k % 64 + 40, k / 64 + 24);
            for (x, y) in p.iter().zip(a.rgb[r * 192 + c]) {
                worst = worst.max((x / y - 1.0).abs());
            }
        }
        assert!(worst < 1e-3, "within {worst}");
    }

    #[test]
    fn motion_is_sampled_along_each_rows_exposure() {
        let m = Motion {
            velocity: (300.0, -400.0),
            exposure: 0.01,
            line_time: 1e-5,
        };
        // Row 0's four samples at the middles of their quarters of 10 ms; row 100 a ms later.
        let (x, y) = m.offset(0.0, 0, 4);
        assert!(near(x, 300.0 * 0.00125, 1e-12) && near(y, -400.0 * 0.00125, 1e-12));
        let (x, _) = m.offset(100.0, 3, 4);
        assert!(near(x, 300.0 * (0.001 + 0.00875), 1e-12), "{x}");
        // 5 µm over the exposure: one sample a pixel, at most 16.
        assert_eq!(m.samples(1.0), 5);
        assert_eq!(m.samples(1.25), 4);
        assert_eq!(m.samples(0.1), 16);
        assert_eq!(Motion::STILL.samples(0.1), 1);
        let (x, y) = m.travel(100);
        assert!(near(x, 300.0 * 0.011, 1e-9) && near(y, -400.0 * 0.011, 1e-9));
        assert_eq!(Motion::STILL.travel(3_648), (0.0, 0.0));
        assert!(Motion::STILL.is_still() && !m.is_still());
        let fast_shutter = Motion {
            exposure: 0.0,
            line_time: 0.0,
            ..m
        };
        assert!(fast_shutter.is_still());
    }

    #[test]
    fn motion_averages_the_light_along_its_path() {
        let section = tissue(Surface::FLAT);
        // At 10× the section is one depth group, whose light the path averages.
        let o = Optics::dry(10.0, 0.25);
        assert_eq!(depth_groups(&o, 2.4, 2.0, 4.0).len(), 1);
        let f = framing(192, 128);
        let pixel = f.pixel(&o);
        // 11.5 pixels over 10 ms, aslant: twelve samples.
        let speed = 11.5 * pixel / 0.01;
        let motion = Motion {
            velocity: (0.6 * speed, 0.8 * speed),
            exposure: 0.01,
            line_time: 0.0,
        };
        assert_eq!(motion.samples(pixel), 12);
        let moving = field(
            &Scene {
                motion,
                ..scene(&section, o, 2.0)
            },
            &f,
        )
        .unwrap();
        let still: Vec<Field> = (0..12)
            .map(|k| {
                let (dx, dy) = motion.offset(0.0, k, 12);
                let at = Framing {
                    centre: PointUm::new(1_000.0 + dx, 1_000.0 + dy),
                    ..f
                };
                field(&scene(&section, o, 2.0), &at).unwrap()
            })
            .collect();
        // The sensor adds up the light, so a moving frame is the still ones' mean, as the blur
        // is linear in the light; but for the path's samples, read bilinearly between the
        // pixels drawn, which smooths the sharpest edges a little more.
        let (mut worst, mut sum) = (0.0f32, 0.0f64);
        for (k, m) in moving.rgb.iter().enumerate() {
            for (c, v) in m.iter().enumerate() {
                let mean = still.iter().map(|f| f.rgb[k][c]).sum::<f32>() / 12.0;
                let apart = (v / mean).ln().abs();
                worst = worst.max(apart);
                sum += f64::from(apart);
            }
        }
        let average = sum / (moving.rgb.len() * 3) as f64;
        eprintln!("moving: {average:.1e} apart on average, {worst:.1e} at most");
        assert!(
            average < 2e-3 && worst < 3e-2,
            "the path's average, within {average} and {worst}"
        );
        assert!(
            sharpness(&moving) < 0.8 * sharpness(&still[0]),
            "smeared: {} against {}",
            sharpness(&moving),
            sharpness(&still[0])
        );
    }

    /// The whole-pixel shift that best lays row `row` of `a` over `b`'s: a's pixel c shows
    /// what b's c + shift does.
    fn shift(a: &Field, b: &Field, row: u32) -> i32 {
        let w = a.width as usize;
        let at = |f: &Field, c: usize| f.rgb[row as usize * w + c][1];
        (-4..=8)
            .map(|s: i32| {
                let d: f32 = (12..w - 12)
                    .map(|c| (at(a, c) - at(b, (c as i32 + s) as usize)).abs())
                    .sum();
                (s, d)
            })
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .expect("shifts")
            .0
    }

    #[test]
    fn a_rolling_shutter_skews_the_field() {
        let section = tissue(Surface::FLAT);
        let o = Optics::dry(20.0, 0.42);
        let f = framing(192, 128);
        // Each row 10 µs after the one above, at no exposure, the stage moving along x: a
        // pixel every 40 rows.
        let motion = Motion {
            velocity: (f.pixel(&o) / (40.0 * 1e-5), 0.0),
            exposure: 0.0,
            line_time: 1e-5,
        };
        let skewed = field(
            &Scene {
                motion,
                ..scene(&section, o, 2.0)
            },
            &f,
        )
        .unwrap();
        let still = field(&scene(&section, o, 2.0), &f).unwrap();
        for (row, expected) in [(0, 0), (40, 1), (80, 2), (120, 3)] {
            assert_eq!(shift(&skewed, &still, row), expected, "row {row}");
            assert_eq!(shift(&still, &still, row), 0);
        }
    }

    #[test]
    fn the_stage_moved_moves_the_image_back_by_its_pixels() {
        let section = tissue(Surface::FLAT);
        let o = Optics::dry(20.0, 0.42);
        let f = framing(192, 128);
        let p = f.pixel(&o);
        let here = field(&scene(&section, o, 2.0), &f).unwrap();
        // The stage 3 pixels to the right, the image 3 to the left: what was at c + 3 is at c.
        let moved = Framing {
            centre: PointUm::new(1_000.0 + 3.0 * p, 1_000.0),
            ..f
        };
        let there = field(&scene(&section, o, 2.0), &moved).unwrap();
        for row in [10, 60, 110] {
            assert_eq!(shift(&there, &here, row), 3, "row {row}");
        }
    }

    #[test]
    fn a_frame_across_a_tilt_is_sharp_where_its_surface_is_in_focus() {
        // At 50×, 1,920 pixels of 0.048 µm, 92 µm across, tilted 20 µm a mm: the section's
        // lower face 1.8 µm higher at the right than at the left.
        let tilt = Surface {
            tilt: [20.0, 0.0],
            pivot: (1_000.0, 1_000.0),
            ..Surface::FLAT
        };
        let tilted = tissue(tilt);
        let o = Optics::dry(50.0, 0.55);
        let f = framing(1_920, 48);
        let (x0, _) = f.position(&o, 0.0, 0.0);
        let left = tilt.height(x0, 1_000.0);
        let sharp = |f: &Field, from: usize, to: usize| {
            let w = f.width as usize;
            (0..f.height as usize)
                .flat_map(|row| (from..to - 1).map(move |col| row * w + col))
                .map(|k| f64::from(f.rgb[k + 1][1] - f.rgb[k][1]).powi(2))
                .sum::<f64>()
        };
        let on_left = field(&scene(&tilted, o, left + 2.0), &f).unwrap();
        let on_right = field(&scene(&tilted, o, -left + 2.0), &f).unwrap();
        let (a, b) = (sharp(&on_left, 0, 480), sharp(&on_left, 1_440, 1_920));
        let (c, d) = (sharp(&on_right, 0, 480), sharp(&on_right, 1_440, 1_920));
        assert!(
            a > 1.3 * c && d > 1.3 * b,
            "each side sharper focused on it: {a} {b} {c} {d}"
        );
    }

    #[test]
    fn each_specimen_shows_and_the_glass_lets_all_the_light_through() {
        let o = Optics::dry(10.0, 0.28);
        let f = framing(96, 64);
        for config in [
            SpecimenConfig::default(),
            SpecimenConfig::Tissue(TissueConfig::default()),
        ] {
            let specimen = config.build().unwrap();
            let lit = field(&scene(specimen.as_ref(), o, 0.25), &f).unwrap();
            assert!(
                lit.rgb
                    .iter()
                    .all(|p| p.iter().all(|v| v.is_finite() && *v >= 0.0))
            );
        }
        let glass = SpecimenConfig::Glass(GlassConfig::default())
            .build()
            .unwrap();
        let bare = field(&scene(glass.as_ref(), o, 0.0), &f).unwrap();
        let off = field(
            &Scene {
                specimen: None,
                ..scene(glass.as_ref(), o, 0.0)
            },
            &f,
        )
        .unwrap();
        assert_eq!(bare, off);
    }
}
