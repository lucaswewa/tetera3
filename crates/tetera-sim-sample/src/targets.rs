//! Calibration targets (P3.08): a stage micrometer and a 24-patch colour chart, flat on the
//! slide, each a transmittance in red, green and blue. Ported from Tetera's `targets.rs`
//! (its P1.18a), the checkerboard of a later phase of its left out; Tetera lit a sensor's
//! pixels through a target, and here the target is a specimen like the others, drawn in
//! tiles that the camera blurs and lights as it does any specimen's.
//!
//! **The micrometer** is chrome lines on glass, [`MICROMETER_LINE`] µm wide and
//! [`MICROMETER_PITCH`] µm apart, along x and along y, over a square [`MICROMETER_HALF`] µm
//! either way of its centre: a line passes through the centre each way, and the glass
//! beyond the last lines is clear. Where two lines cross, their transmittances multiply.
//!
//! **The chart** is [`CHART_COLUMNS`] × [`CHART_ROWS`] square patches of [`PATCH`] µm,
//! [`PATCH_PITCH`] µm apart, centred on its centre, row by row from the least y, each row
//! from the least x: [`CHART`] holds each one's transmittance, its reference. Between them
//! and around them, clear glass.
//!
//! **Drawing.** A tile's pixel takes the target's transmittance at its middle, blurred by a
//! Gaussian as wide as the pixel's own width, `p / √12`, so that each pixel sees about the
//! share of a line or an edge it covers, at any level. The error function is Abramowitz and
//! Stegun's 7.1.26, good to 1.5 × 10⁻⁷, as Tetera's: the GPU's twin, `tetera-compute`'s
//! `kernels/sim/targets.cu`, does the same arithmetic in the same order.
//!
//! **Depth.** A target is thin, [`THIN`], lying on its surface like [`crate::Blobs`]: a tile
//! that takes in part of its depth takes that power of its transmittance.

use crate::specimen::{Area, Kind, Nucleus, Patch, REACH, Specimen, THIN, Transmittance, View};
use crate::surface::Surface;
use crate::tiles::{CacheStats, Options, Tiles};
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::Any;
use tetera_core::{Error, PointUm, Result};

/// The micrometer's lines, µm apart, along x and along y.
pub const MICROMETER_PITCH: f64 = 10.0;
/// A line's width, µm.
pub const MICROMETER_LINE: f32 = 1.0;
/// A line's transmittance: chrome on glass.
pub const MICROMETER_LINE_T: f32 = 0.05;
/// Half the side of the square its grid covers, µm.
pub const MICROMETER_HALF: f64 = 1_000.0;

/// The chart's patches across.
pub const CHART_COLUMNS: usize = 6;
/// Its patches down.
pub const CHART_ROWS: usize = 4;
/// A patch's side, µm.
pub const PATCH: f32 = 150.0;
/// From one patch's centre to the next's, µm.
pub const PATCH_PITCH: f64 = 180.0;

/// Each patch's transmittance in red, green and blue, linear, row by row from the least y,
/// each row from the least x: strong colours, light ones, the stains', and greys. They are
/// its reference, the simulator's red, green and blue taken as linear sRGB's.
pub const CHART: [[f32; 3]; CHART_COLUMNS * CHART_ROWS] = [
    [0.60, 0.08, 0.06],
    [0.65, 0.55, 0.07],
    [0.08, 0.45, 0.10],
    [0.08, 0.45, 0.55],
    [0.07, 0.10, 0.50],
    [0.55, 0.08, 0.45],
    [0.80, 0.35, 0.30],
    [0.85, 0.78, 0.35],
    [0.35, 0.70, 0.38],
    [0.35, 0.72, 0.78],
    [0.33, 0.38, 0.75],
    [0.78, 0.36, 0.72],
    [0.25, 0.20, 0.45],
    [0.85, 0.45, 0.60],
    [0.35, 0.05, 0.10],
    [0.30, 0.30, 0.08],
    [0.05, 0.25, 0.25],
    [0.25, 0.08, 0.30],
    [0.90, 0.90, 0.90],
    [0.59, 0.59, 0.59],
    [0.36, 0.36, 0.36],
    [0.20, 0.20, 0.20],
    [0.09, 0.09, 0.09],
    [0.03, 0.03, 0.03],
];

/// Which calibration target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetKind {
    /// A stage micrometer: chrome lines 10 µm apart along x and y, over 2 × 2 mm.
    Micrometer,
    /// The 24-patch colour chart.
    ColourChart,
}

impl TargetKind {
    /// The specimen's kind it is.
    pub fn kind(self) -> Kind {
        match self {
            TargetKind::Micrometer => Kind::Micrometer,
            TargetKind::ColourChart => Kind::ColourChart,
        }
    }
}

/// Where a target lies: its centre, and the surface it lies on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TargetConfig {
    /// Its centre on the slide, µm: within [`REACH`] of the origin.
    pub centre: [f64; 2],
    /// The surface it lies on.
    pub surface: Surface,
}

impl TargetConfig {
    /// Whether it is one to draw: its centre a place within [`REACH`], on a surface there is.
    pub fn check(&self) -> Result<()> {
        if !self
            .centre
            .iter()
            .all(|c| c.is_finite() && c.abs() <= REACH)
        {
            return Err(Error::invalid_argument(format!(
                "a target centred at {:?} µm: within {REACH} µm of the origin",
                self.centre
            )));
        }
        self.surface.check()
    }
}

/// The error function, by Abramowitz and Stegun's 7.1.26: within 1.5 × 10⁻⁷.
pub fn erf(x: f32) -> f32 {
    let a = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * a);
    let poly = ((((1.061_405_4 * t - 1.453_152) * t + 1.421_413_8) * t - 0.284_496_74) * t
        + 0.254_829_6)
        * t;
    let y = 1.0 - poly * (-a * a).exp();
    if x < 0.0 { -y } else { y }
}

/// The normal distribution's cumulative at `z`.
pub fn phi(z: f32) -> f32 {
    0.5 * (1.0 + erf(z * std::f32::consts::FRAC_1_SQRT_2))
}

/// How much of a band `half` µm either side of its middle a point `d` µm from that middle
/// sees, blurred by `sigma`.
fn band(d: f32, half: f32, sigma: f32) -> f32 {
    phi((d + half) / sigma) - phi((d - half) / sigma)
}

/// The micrometer's grid ends half a line beyond its last lines.
fn micrometer_reach() -> f32 {
    (MICROMETER_HALF + 0.5) as f32
}

/// The patch of the chart nearest (`rx`, `ry`) µm from its centre, column and row, and how
/// far from that patch's centre the point is.
fn nearest_patch(rx: f32, ry: f32) -> ((f32, f32), (f32, f32)) {
    let pitch = PATCH_PITCH as f32;
    let i = (rx / pitch + 2.5)
        .round()
        .clamp(0.0, (CHART_COLUMNS - 1) as f32);
    let j = (ry / pitch + 1.5)
        .round()
        .clamp(0.0, (CHART_ROWS - 1) as f32);
    ((i, j), (rx - (i - 2.5) * pitch, ry - (j - 1.5) * pitch))
}

/// A target's transmittance at (`rx`, `ry`), µm from its centre, blurred by a Gaussian of
/// `sigma` µm, as `chart` gives the colour chart's patches.
pub fn transmittance(
    kind: TargetKind,
    chart: &[[f32; 3]; CHART_COLUMNS * CHART_ROWS],
    rx: f32,
    ry: f32,
    sigma: f32,
) -> [f32; 3] {
    match kind {
        TargetKind::Micrometer => {
            let reach = micrometer_reach();
            if rx.abs() > reach || ry.abs() > reach {
                return [1.0; 3];
            }
            let pitch = MICROMETER_PITCH as f32;
            let dx = rx - pitch * (rx / pitch).round();
            let dy = ry - pitch * (ry / pitch).round();
            let half = MICROMETER_LINE / 2.0;
            let line = 1.0 - MICROMETER_LINE_T;
            let tx = 1.0 - line * band(dx, half, sigma);
            let ty = 1.0 - line * band(dy, half, sigma);
            [tx * ty; 3]
        }
        TargetKind::ColourChart => {
            let ((i, j), (dx, dy)) = nearest_patch(rx, ry);
            let half = PATCH / 2.0;
            let b = band(dx, half, sigma) * band(dy, half, sigma);
            let patch = chart[j as usize * CHART_COLUMNS + i as usize];
            patch.map(|t| 1.0 + (t - 1.0) * b)
        }
    }
}

/// Where patch (`i`, `j`) of a chart centred at `centre` has its centre, µm: column `i` from
/// the least x, row `j` from the least y.
pub fn patch_centre(centre: [f64; 2], i: usize, j: usize) -> PointUm {
    PointUm::new(
        centre[0] + (i as f64 - 2.5) * PATCH_PITCH,
        centre[1] + (j as f64 - 1.5) * PATCH_PITCH,
    )
}

/// The blur a tile's pixel of `pixel` µm draws a target with, a Gaussian's σ, µm: the pixel's
/// own width, `p / √12`.
pub fn sigma(pixel: f64) -> f32 {
    (pixel / 12f64.sqrt()) as f32
}

/// A calibration target on the slide (see the module's description).
#[derive(Debug)]
pub struct Target {
    kind: TargetKind,
    config: TargetConfig,
    tiles: Tiles,
}

impl Target {
    /// The target `kind` where `config` puts it, with the default cache and renderer.
    pub fn new(kind: TargetKind, config: TargetConfig) -> Result<Self> {
        Self::with(kind, config, &Options::new())
    }

    /// The target `kind` where `config` puts it, its tiles kept and drawn as `options` says.
    pub fn with(kind: TargetKind, config: TargetConfig, options: &Options) -> Result<Self> {
        config.check()?;
        Ok(Self {
            kind,
            config,
            tiles: Tiles::new(options)?,
        })
    }

    /// Which target it is.
    pub fn target(&self) -> TargetKind {
        self.kind
    }

    /// Where it lies.
    pub fn config(&self) -> &TargetConfig {
        &self.config
    }

    /// Its centre on the slide, µm.
    pub fn centre(&self) -> PointUm {
        PointUm::new(self.config.centre[0], self.config.centre[1])
    }

    /// Its transmittance at (`x`, `y`) on the slide, µm, blurred by a Gaussian of `sigma` µm.
    pub fn transmittance(&self, x: f64, y: f64, sigma: f32) -> [f32; 3] {
        let [cx, cy] = self.config.centre;
        transmittance(self.kind, &CHART, (x - cx) as f32, (y - cy) as f32, sigma)
    }
}

impl Specimen for Target {
    fn kind(&self) -> Kind {
        self.kind.kind()
    }

    fn render(&self, view: &View) -> Result<Transmittance> {
        self.tiles.render(self, view)
    }

    fn draw(&self, patch: &Patch) -> Result<Transmittance> {
        patch.check()?;
        let (width, height) = patch.size;
        let share = patch.depth.share(THIN);
        if share == 0.0 {
            return Ok(Transmittance::clear(width, height));
        }
        let pixel = patch.pixel();
        let sigma = sigma(pixel);
        let rgb = (0..height)
            .into_par_iter()
            .flat_map_iter(|row| {
                let y = ((patch.first.1 + i64::from(row)) as f64 + 0.5) * pixel;
                (0..width).map(move |col| {
                    let x = ((patch.first.0 + i64::from(col)) as f64 + 0.5) * pixel;
                    let t = self.transmittance(x, y, sigma);
                    if share < 1.0 {
                        t.map(|t| t.powf(share))
                    } else {
                        t
                    }
                })
            })
            .collect();
        Ok(Transmittance { width, height, rgb })
    }

    fn nuclei(&self, area: &Area) -> Result<Vec<Nucleus>> {
        area.check()?;
        Ok(Vec::new())
    }

    fn tissue(&self, at: PointUm) -> f32 {
        let [cx, cy] = self.config.centre;
        let (rx, ry) = ((at.x - cx) as f32, (at.y - cy) as f32);
        let on = match self.kind {
            TargetKind::Micrometer => {
                let reach = micrometer_reach();
                let pitch = MICROMETER_PITCH as f32;
                let off = |r: f32| (r - pitch * (r / pitch).round()).abs();
                let half = MICROMETER_LINE / 2.0;
                rx.abs() <= reach && ry.abs() <= reach && (off(rx) <= half || off(ry) <= half)
            }
            TargetKind::ColourChart => {
                let (_, (dx, dy)) = nearest_patch(rx, ry);
                dx.abs() <= PATCH / 2.0 && dy.abs() <= PATCH / 2.0
            }
        };
        if on { 1.0 } else { 0.0 }
    }

    fn surface(&self) -> Surface {
        self.config.surface
    }

    fn thickness(&self, _: PointUm) -> f32 {
        THIN
    }

    fn cache(&self) -> CacheStats {
        self.tiles.stats()
    }

    fn renderer(&self) -> Option<&str> {
        self.tiles.renderer()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests;
