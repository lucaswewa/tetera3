//! The field (ADR-0016): what reaches the sensor, each frame pixel's irradiance in red, green
//! and blue, photoelectrons a ms at quantum efficiency 1, a site's worth.
//!
//! **Where each pixel looks.** The sensor's middle is on the optical axis, which looks at the
//! stage's x and y as the frame's first row begins; the slide's plane is as the camera sees
//! it, x to the right and y down, so the stage moved by +d moves the image by −d over the
//! pixel. A frame is a part of the sensor, its pixels each one site or several binned: the
//! light's unevenness, the vignetting and the dust on the optics are reckoned from its place
//! on the whole sensor. A camera turned on its [`Mount`], or mirrored, looks along its turned
//! axes (P3.08).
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
//! through as it focuses, as a lens does. With no specimen, the field is the light alone. A
//! turned frame is drawn as a moving one is, from a grid drawn wider, each pixel read where
//! it looks.
//!
//! Ported from Tetera's simulator (`optics.rs`: the field, the motion and their tests, and
//! the mount's turn); the drawing through P1.02's specimens, and the margin drawn for the
//! blur, are new, as is the mount's flip (P3.08).

use crate::dust::{self, Speck};
use crate::levels::{Levels, footprint, heights};
use crate::light::{Light, blackbody};
use crate::optics::{DepthGroup, Optics, blur, depth_groups, reach};
use rayon::prelude::*;
use tetera_core::{Error, PointUm, Result};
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

/// How the camera sits on its mount against the stage (P3.08): turned, and mirrored or not.
/// Upright, the sensor's columns run along the slide's x and its rows along its y.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mount {
    /// Its turn, degrees: a pixel's offset (u, v) from the sensor's middle looks at
    /// R(θ)·(u, v) from the optical axis on the slide, R(θ) = [[cos θ, −sin θ], [sin θ,
    /// cos θ]], in the slide's plane, x to the right and y down. From −180 to 180.
    pub rotation_deg: f64,
    /// Whether the image is mirrored: the sensor's columns run the other way along the slide,
    /// before the turn.
    pub flipped: bool,
}

impl Mount {
    /// Upright and not mirrored: P1.13's camera.
    pub const UPRIGHT: Mount = Mount {
        rotation_deg: 0.0,
        flipped: false,
    };

    /// Whether it is upright and not mirrored.
    pub fn is_upright(&self) -> bool {
        self.rotation_deg == 0.0 && !self.flipped
    }

    /// Its matrix, row by row: a pixel's offset (u, v) on the sensor looks at M·(u, v) on the
    /// slide, M the turn after the mirror.
    pub fn matrix(&self) -> [[f64; 2]; 2] {
        let (sin, cos) = self.rotation_deg.to_radians().sin_cos();
        let f = if self.flipped { -1.0 } else { 1.0 };
        [[cos * f, -sin], [sin * f, cos]]
    }

    /// Where the sensor's offset (`u`, `v`) looks from the optical axis, in the same units.
    pub fn turn(&self, u: f64, v: f64) -> (f64, f64) {
        let [[a, b], [c, d]] = self.matrix();
        (a * u + b * v, c * u + d * v)
    }

    /// The sensor's offset that looks at (`x`, `y`) from the optical axis: the turn undone.
    pub fn unturn(&self, x: f64, y: f64) -> (f64, f64) {
        // The matrix is orthogonal: its inverse is its transpose.
        let [[a, b], [c, d]] = self.matrix();
        (a * x + c * y, b * x + d * y)
    }

    /// Whether it is a mount there can be: a turn from −180° to 180°.
    pub fn check(&self) -> Result<()> {
        if !(self.rotation_deg.is_finite() && self.rotation_deg.abs() <= 180.0) {
            return Err(Error::invalid_argument(format!(
                "a camera turned {}° on its mount: from -180° to 180°",
                self.rotation_deg
            )));
        }
        Ok(())
    }
}

impl Default for Mount {
    fn default() -> Self {
        Self::UPRIGHT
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
    /// How the camera sits on its mount.
    pub mount: Mount,
}

impl Framing {
    /// The whole of a sensor of `sensor` sites of `pitch` µm, a pixel a site, its middle
    /// looking at `centre`, upright.
    pub fn whole(centre: PointUm, sensor: (u32, u32), pitch: f64) -> Self {
        Self {
            centre,
            sensor,
            pitch,
            first: (0, 0),
            binning: 1,
            width: sensor.0,
            height: sensor.1,
            mount: Mount::UPRIGHT,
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
        if self.mount.is_upright() {
            return (self.centre.x + u * site, self.centre.y + v * site);
        }
        let (x, y) = self.mount.turn(u, v);
        (self.centre.x + x * site, self.centre.y + y * site)
    }

    /// A column's step on the slide through `optics` and a row's, µm, each way: the frame's
    /// pixel along x and along y, upright.
    pub fn steps(&self, optics: &Optics) -> ((f64, f64), (f64, f64)) {
        let p = self.pixel(optics);
        if self.mount.is_upright() {
            return ((p, 0.0), (0.0, p));
        }
        let [[a, b], [c, d]] = self.mount.matrix();
        ((a * p, c * p), (b * p, d * p))
    }

    /// The sensor's site under frame pixel (`col`, `row`)'s middle, across and down, from its
    /// first site's corner: where the dust on the optics is reckoned.
    pub fn site(&self, col: u32, row: u32) -> (f32, f32) {
        let b = f64::from(self.binning);
        (
            (f64::from(self.first.0) + (f64::from(col) + 0.5) * b) as f32,
            (f64::from(self.first.1) + (f64::from(row) + 0.5) * b) as f32,
        )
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
    /// its first pixel's corner, of the whole specimen. Turned on its mount, the frame runs
    /// from that corner along the mount's axes, not the view's.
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
        if self.mount.is_upright() {
            let area = self.view(optics).area();
            return (area.min.x, area.min.y, area.max.x, area.max.y);
        }
        self.corners(optics, 0)
    }

    /// The box on the slide the frame covers through `optics` and `margin` pixels more each
    /// way, from its corners: (x0, y0, x1, y1), µm.
    fn corners(&self, optics: &Optics, margin: u32) -> (f64, f64, f64, f64) {
        let m = f64::from(margin);
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        let corners = [(-m, -m), (w + m, -m), (-m, h + m), (w + m, h + m)]
            .map(|(col, row)| self.position(optics, col - 0.5, row - 0.5));
        let (xs, ys) = (corners.map(|c| c.0), corners.map(|c| c.1));
        let least = |v: [f64; 4]| v.into_iter().fold(f64::INFINITY, f64::min);
        let most = |v: [f64; 4]| v.into_iter().fold(f64::NEG_INFINITY, f64::max);
        (least(xs), least(ys), most(xs), most(ys))
    }

    /// Whether the point (`x`, `y`) on the slide, µm, lies within the frame through `optics`.
    pub fn holds(&self, optics: &Optics, x: f64, y: f64) -> bool {
        let site = optics.pixel(self.pitch);
        let (u, v) = self
            .mount
            .unturn((x - self.centre.x) / site, (y - self.centre.y) / site);
        let b = f64::from(self.binning);
        let col = (u + f64::from(self.sensor.0) / 2.0 - f64::from(self.first.0)) / b;
        let row = (v + f64::from(self.sensor.1) / 2.0 - f64::from(self.first.1)) / b;
        (0.0..f64::from(self.width)).contains(&col) && (0.0..f64::from(self.height)).contains(&row)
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
    /// The dust on the optics, fixed on the sensor.
    pub dust: &'a [Speck],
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

/// The grid a moving or turned frame's light is drawn on, before each pixel reads it where it
/// looks: over the box the frame and its margin cover, wider by the travel each way the rows
/// go, and a pixel more for the bilinear; at the frame's pixel, or coarser where a long smear
/// would take more pixels than the specimen draws at once. The GPU's plan takes the same.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Grid {
    /// Its pixel, µm.
    pub pixel: f64,
    /// Its pixels, across and down.
    pub size: (u32, u32),
    /// Its first pixel's corner on the slide, µm.
    pub origin: PointUm,
}

/// Whether a frame's light is drawn on a [`Grid`]: as the stage moves, or with the camera
/// turned on its mount.
pub(crate) fn on_grid(framing: &Framing, motion: &Motion) -> bool {
    !motion.is_still() || !framing.mount.is_upright()
}

/// The [`Grid`] `framing`'s frame and `margin` pixels more each way are drawn on, through
/// `optics`, the stage moving as `motion` says.
pub(crate) fn grid(optics: &Optics, framing: &Framing, motion: &Motion, margin: u32) -> Grid {
    let p = framing.pixel(optics);
    let m = f64::from(margin);
    let (w, h) = (framing.width + 2 * margin, framing.height + 2 * margin);
    let (left, top, wide, tall) = if framing.mount.is_upright() {
        let (x, y) = framing.position(optics, -m - 0.5, -m - 0.5);
        (x, y, f64::from(w) * p, f64::from(h) * p)
    } else {
        let (x0, y0, x1, y1) = framing.corners(optics, margin);
        (x0, y0, x1 - x0, y1 - y0)
    };
    let (tx, ty) = motion.travel(framing.height);
    let (span_x, span_y) = (wide + tx.abs(), tall + ty.abs());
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
    Grid {
        pixel: q,
        size: (gw, gh),
        origin: PointUm::new(left - (-tx).max(0.0) - q, top - (-ty).max(0.0) - q),
    }
}

/// The share of the light `specimen` lets through at `depth`, on the frame's pixels and
/// `margin` more each way, row by row, the stage moving as `motion` says: still and upright,
/// drawn on the frame's own pixels; moving or turned on its mount, drawn on a [`Grid`], each
/// pixel averaged along its row's path through its exposure from where it looks.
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
    if !on_grid(framing, motion) {
        let view = View::new(PointUm::new(x, y), w, h, p).at(depth);
        return Ok(specimen.render(&view)?.rgb);
    }
    let Grid {
        pixel: q,
        size: (gw, gh),
        origin,
    } = grid(optics, framing, motion, margin);
    let grid = specimen.render(&View::new(origin, gw, gh, q).at(depth))?;
    let samples = motion.samples(p);
    let (across, down) = framing.steps(optics);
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
                    (x + (i + 0.5) * across.0 + (j + 0.5) * down.0 + dx - origin.x) / q,
                    (y + (i + 0.5) * across.1 + (j + 0.5) * down.1 + dy - origin.y) / q,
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
    framing.mount.check()?;
    dust::check(scene.dust)?;
    let (w, h) = (framing.width as usize, framing.height as usize);
    let mut od = vec![[0f32; 3]; w * h];
    if let Some(specimen) = scene.specimen {
        add_density(specimen, scene, framing, &mut od)?;
    }
    let warmth = blackbody(scene.light.colour_temperature);
    let rgb = (0..w * h)
        .into_par_iter()
        .map(|k| {
            let (col, row) = ((k % w) as u32, (k / w) as u32);
            let (u, v) = framing.place(col, row);
            let shade = dust::shade(scene.dust, framing.site(col, row));
            (scene.light).shaded(warmth, scene.optics.vignetting, shade, od[k], u, v)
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
            dust: &[],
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
            dust: &[],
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
                dust: &[],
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
                dust: &[],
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
    // The mount and the dust on the optics (P3.08).

    /// A camera turned `degrees` on its mount, mirrored or not.
    fn mounted(f: Framing, degrees: f64, flipped: bool) -> Framing {
        Framing {
            mount: Mount {
                rotation_deg: degrees,
                flipped,
            },
            ..f
        }
    }

    #[test]
    fn a_mounts_turn_is_its_matrix_and_undone_by_its_inverse() {
        assert!(Mount::UPRIGHT.is_upright() && Mount::default() == Mount::UPRIGHT);
        assert_eq!(Mount::UPRIGHT.matrix(), [[1.0, -0.0], [0.0, 1.0]]);
        let quarter = Mount {
            rotation_deg: 90.0,
            flipped: false,
        };
        let (x, y) = quarter.turn(1.0, 0.0);
        assert!(near(x, 0.0, 1e-12) && near(y, 1.0, 1e-12), "x turns to y");
        let mirrored = Mount {
            rotation_deg: 0.0,
            flipped: true,
        };
        assert_eq!(mirrored.turn(2.0, 3.0), (-2.0, 3.0));
        for mount in [
            quarter,
            mirrored,
            Mount {
                rotation_deg: -33.3,
                flipped: true,
            },
        ] {
            let (x, y) = mount.turn(5.0, -7.0);
            let (u, v) = mount.unturn(x, y);
            assert!(near(u, 5.0, 1e-12) && near(v, -7.0, 1e-12), "{mount:?}");
            mount.check().unwrap();
        }
        for wrong in [181.0, -200.0, f64::NAN] {
            let mount = Mount {
                rotation_deg: wrong,
                flipped: false,
            };
            assert!(mount.check().is_err(), "{wrong}");
            let glass = Glass::new(GlassConfig::default()).unwrap();
            let s = scene(&glass, Optics::default(), 0.0);
            assert!(field(&s, &mounted(framing(64, 64), wrong, false)).is_err());
        }
    }

    #[test]
    fn a_turned_frames_pixels_look_along_its_turned_axes() {
        let o = Optics::dry(20.0, 0.42);
        let f = mounted(framing(192, 128), 30.0, false);
        // The middle still looks at the stage.
        let (x, y) = f.position(&o, 95.5, 63.5);
        assert!(near(x, 1_000.0, 1e-9) && near(y, 1_000.0, 1e-9));
        // A pixel ten columns on looks 1.2 µm along the turned x.
        let (x, y) = f.position(&o, 105.5, 63.5);
        let (sin, cos) = 30f64.to_radians().sin_cos();
        assert!(near(x, 1_000.0 + 1.2 * cos, 1e-9) && near(y, 1_000.0 + 1.2 * sin, 1e-9));
        let ((ax, ay), (bx, by)) = f.steps(&o);
        assert!(near(ax, 0.12 * cos, 1e-12) && near(ay, 0.12 * sin, 1e-12));
        assert!(near(bx, -0.12 * sin, 1e-12) && near(by, 0.12 * cos, 1e-12));
        assert_eq!(framing(192, 128).steps(&o), ((0.12, 0.0), (0.0, 0.12)));
        // Each pixel's middle is within the frame, and what lies past its corners isn't.
        for (col, row) in [(0.0, 0.0), (191.0, 0.0), (37.0, 100.0), (191.0, 127.0)] {
            let (x, y) = f.position(&o, col, row);
            assert!(f.holds(&o, x, y), "({col}, {row})");
        }
        let (x, y) = f.position(&o, -1.0, 64.0);
        assert!(!f.holds(&o, x, y));
        let (x, y) = f.position(&o, 96.0, 128.0);
        assert!(!f.holds(&o, x, y));
        // The box it covers holds its corners, and is wider than the upright frame's.
        let (x0, y0, x1, y1) = f.bounds(&o);
        let (w, h) = (192.0 * 0.12, 128.0 * 0.12);
        assert!(near(x1 - x0, w * cos + h * sin, 1e-9) && near(y1 - y0, w * sin + h * cos, 1e-9));
        // Mirrored, column k looks where the upright frame's last column but k does.
        let m = mounted(framing(192, 128), 0.0, true);
        let upright = framing(192, 128);
        for col in [0.0, 17.0, 191.0] {
            let (x, y) = m.position(&o, col, 40.0);
            let (ux, uy) = upright.position(&o, 191.0 - col, 40.0);
            assert!(near(x, ux, 1e-9) && near(y, uy, 1e-9), "{col}");
        }
    }

    /// The centres of the dark runs along `line`, a transmittance a sample, by the centroid of
    /// their darkness, in samples: each run of samples darker than `below`. A run the line's
    /// ends cut has none. Tetera's.
    fn dark_centres(line: &[f32], below: f32) -> Vec<f64> {
        let mut centres = Vec::new();
        let mut run: Vec<(usize, f64)> = Vec::new();
        for (k, &t) in line.iter().enumerate() {
            if t < below {
                run.push((k, f64::from(1.0 - t)));
            } else if !run.is_empty() {
                if run[0].0 > 0 {
                    let w: f64 = run.iter().map(|(_, d)| d).sum();
                    centres.push(run.iter().map(|(k, d)| *k as f64 * d).sum::<f64>() / w);
                }
                run.clear();
            }
        }
        centres
    }

    #[test]
    fn the_micrometers_lines_fall_where_the_true_pixel_and_the_mounts_turn_put_them() {
        // Tetera's: 10× at its true magnification, 0.988 of the nominal; the mount at 0.6°;
        // 400 × 300 sites of 2.4 µm, the middle row and column 5 µm from the lines.
        use tetera_sim_sample::{Options, Target, TargetConfig, TargetKind};
        let (w, h) = (400u32, 300u32);
        let target = [2_000.0, 3_000.0];
        let micrometer = Target::with(
            TargetKind::Micrometer,
            TargetConfig {
                centre: target,
                ..TargetConfig::default()
            },
            &Options::cpu(),
        )
        .unwrap();
        let o = Optics::dry(10.0 * 0.988, 0.28);
        let p = o.pixel(2.4);
        assert!((p - 0.242_915).abs() < 1e-6);
        let degrees = 0.6;
        let centre = PointUm::new(target[0] + 5.0, target[1] + 5.0);
        let f = Framing {
            mount: Mount {
                rotation_deg: degrees,
                flipped: false,
            },
            ..Framing::whole(centre, (w, h), 2.4)
        };
        let lines = Scene {
            optics: Optics {
                vignetting: 0.0,
                ..o
            },
            ..scene(&micrometer, o, 0.25)
        };
        let glass = Glass::new(GlassConfig::default()).unwrap();
        let bare = Scene {
            specimen: Some(&glass),
            ..lines
        };
        let (lit, clear) = (field(&lines, &f).unwrap(), field(&bare, &f).unwrap());
        let t = |col: u32, row: u32| {
            let k = (row * w + col) as usize;
            lit.rgb[k][1] / clear.rgb[k][1]
        };
        let (sin, cos) = f64::to_radians(degrees).sin_cos();
        let offset = |k: u32, n: u32| (f64::from(k) + 0.5 - f64::from(n) / 2.0) * p;
        // Along the middle row and 82 pixels, about 20 µm, either side, where the turn moves
        // each line most of a pixel: the lines x = tx + 10 k, where cx + u cos − v sin falls
        // on one. A test at the middle alone passed with the turn's sign wrong.
        for row in [h / 2 - 82, h / 2, h / 2 + 82] {
            let v = offset(row, h);
            let along: Vec<f32> = (0..w).map(|c| t(c, row)).collect();
            let found = dark_centres(&along, 0.9);
            assert!(found.len() >= 8, "{found:?}");
            for c in &found {
                let x = centre.x + offset(c.round() as u32, w) * cos - v * sin;
                let k = ((x - target[0]) / 10.0).round();
                let u = (target[0] + 10.0 * k - centre.x + v * sin) / cos;
                let want = u / p - 0.5 + f64::from(w) / 2.0;
                assert!(
                    (c - want).abs() < 0.1,
                    "row {row}: a line at {c}, not {want}"
                );
            }
        }
        // Down the middle column and either side: the lines y = ty + 10 k, where
        // cy + u sin + v cos falls on one.
        for col in [w / 2 - 82, w / 2, w / 2 + 82] {
            let u = offset(col, w);
            let down: Vec<f32> = (0..h).map(|r| t(col, r)).collect();
            let found = dark_centres(&down, 0.9);
            assert!(found.len() >= 6, "{found:?}");
            for r in &found {
                let y = centre.y + u * sin + offset(r.round() as u32, h) * cos;
                let k = ((y - target[1]) / 10.0).round();
                let v = (target[1] + 10.0 * k - centre.y - u * sin) / cos;
                let want = v / p - 0.5 + f64::from(h) / 2.0;
                assert!(
                    (r - want).abs() < 0.1,
                    "column {col}: a line at {r}, not {want}"
                );
            }
        }
    }

    #[test]
    fn a_mirrored_frame_is_the_upright_one_mirrored() {
        let section = tissue(Surface::FLAT);
        let o = Optics::dry(20.0, 0.42);
        let f = framing(128, 96);
        let s = scene(&section, o, 2.0);
        let upright = field(&s, &f).unwrap();
        let mirrored = field(&s, &mounted(f, 0.0, true)).unwrap();
        let (w, h) = (128usize, 96usize);
        // The light is even and the vignetting the same either side of the sensor's middle:
        // each pixel sees what the upright frame's pixel across from it sees.
        for row in 0..h {
            for col in 0..w {
                let (a, b) = (
                    mirrored.rgb[row * w + col],
                    upright.rgb[row * w + (w - 1 - col)],
                );
                for c in 0..3 {
                    assert!(
                        (a[c] - b[c]).abs() <= 1e-4 * b[c],
                        "({col}, {row}): {a:?}, {b:?}"
                    );
                }
            }
        }
        assert_ne!(mirrored, upright, "tissue isn't the same mirrored");
    }

    #[test]
    fn the_dust_on_the_optics_shades_the_light_where_it_lies_on_the_sensor() {
        let glass = Glass::new(GlassConfig::default()).unwrap();
        let f = Framing {
            first: (32, 16),
            binning: 2,
            width: 64,
            height: 48,
            ..framing(192, 128)
        };
        let specks = [
            Speck {
                centre: (80.0, 60.0),
                radius: 12.0,
                depth: 0.3,
            },
            Speck {
                centre: (150.0, 40.0),
                radius: 20.0,
                depth: 0.1,
            },
        ];
        let clean = scene(&glass, Optics::default(), 0.0);
        let dusty = Scene {
            dust: &specks,
            ..clean
        };
        let (a, b) = (field(&clean, &f).unwrap(), field(&dusty, &f).unwrap());
        for row in 0..48u32 {
            for col in 0..64u32 {
                let k = (row * 64 + col) as usize;
                let shade = dust::shade(&specks, f.site(col, row));
                for c in 0..3 {
                    assert!(
                        (b.rgb[k][c] - a.rgb[k][c] * shade).abs() <= 1e-4 * a.rgb[k][c],
                        "({col}, {row})"
                    );
                }
            }
        }
        // Pixel (24, 22)'s middle, site (81, 61), is a site and a half from the first speck's:
        // about 30 % darker, and a little more for the second's edge.
        let k = 22 * 64 + 24;
        let at = b.rgb[k][1] / a.rgb[k][1];
        assert!((0.70..0.705).contains(&at), "{at}");
        // Fixed on the sensor: the same shade wherever the stage is.
        let moved = Framing {
            centre: PointUm::new(4_000.0, -2_000.0),
            ..f
        };
        let (a2, b2) = (
            field(&clean, &moved).unwrap(),
            field(&dusty, &moved).unwrap(),
        );
        assert!((b2.rgb[k][1] / a2.rgb[k][1] - at).abs() < 1e-6);
        let too_many = vec![specks[0]; 17];
        let crowded = Scene {
            dust: &too_many,
            ..clean
        };
        assert!(field(&crowded, &f).is_err());
    }
}
