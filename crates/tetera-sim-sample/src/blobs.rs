//! Coloured blobs on clear glass, like OpenFlexure's default specimen. Ported from
//! microscope's simulator, whose blobs these are, seed for seed.
//!
//! The plane is divided into square cells. Each cell's blobs (how many, where, how big, which
//! colour) come from a hash of the seed and the cell, so any part of the slide draws the same
//! blobs without storing them. Blobs absorb light, as stained cells do in bright field: where
//! they overlap, the light they let through multiplies.
//!
//! Each pixel averages points no more than [`POINT_SPACING`] apart, from 1 to 4 a side, each
//! point's blob fading over the points' spacing at its rim, so detail finer than a pixel
//! shows as its average. A blob smaller than half that spacing darkens the point whose square
//! holds its centre by the share of the square it covers.

use crate::colour;
use crate::specimen::{Area, Kind, Nucleus, Patch, REACH, Specimen, THIN, Transmittance, View};
use crate::surface::Surface;
use crate::tiles::{CacheStats, Options, Tiles};
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::Any;
use tetera_core::{Error, PointUm, Result};

/// The farthest apart a pixel's points may be, µm.
pub const POINT_SPACING: f64 = 1.0;

/// The most blobs a mm² may hold, on average.
pub const MOST_DENSITY: f64 = 20_000.0;

/// The most blobs a cell may hold, on average: its side is four of the largest radius.
pub const MOST_PER_CELL: f64 = 250.0;

/// The most colours a specimen's blobs may take.
pub const MOST_COLOURS: usize = 64;

/// What a [`Blobs`] looks like.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct BlobConfig {
    /// The same seed draws the same blobs.
    pub seed: u64,
    /// How many blobs, on average, per mm²: up to [`MOST_DENSITY`].
    pub density: f64,
    /// The smallest and largest radius, µm: from 0.1 to 100.
    pub radius: [f64; 2],
    /// The colours of the light blobs let through, as 8-bit sRGB over white light; each blob
    /// takes one. One at least, and up to [`MOST_COLOURS`].
    pub colours: Vec<[u8; 3]>,
    /// If it repeats, about how far apart, µm, in x and in y: rounded to a whole number of
    /// its cells. None, for blobs that never repeat.
    pub period: Option<f64>,
    /// The surface it lies on.
    pub surface: Surface,
}

impl Default for BlobConfig {
    /// Purple, pink and blue blobs 4–16 µm across, 1500 to a mm², on flat glass: microscope's,
    /// endless.
    fn default() -> Self {
        Self {
            seed: 1,
            density: 1500.0,
            radius: [2.0, 8.0],
            colours: vec![
                [150, 90, 170],
                [210, 120, 160],
                [110, 120, 190],
                [190, 150, 200],
            ],
            period: None,
            surface: Surface::FLAT,
        }
    }
}

impl BlobConfig {
    /// Whether it is one to draw: as each field says, and no more than [`MOST_PER_CELL`] blobs
    /// to a cell four of the largest radius across.
    pub fn check(&self) -> Result<()> {
        let [low, high] = self.radius;
        if !(self.density.is_finite() && (0.0..=MOST_DENSITY).contains(&self.density)) {
            return Err(Error::invalid_argument(format!(
                "{} blobs to a mm²: from 0 to {MOST_DENSITY}",
                self.density
            )));
        }
        if !(low.is_finite() && high.is_finite() && 0.1 <= low && low <= high && high <= 100.0) {
            return Err(Error::invalid_argument(format!(
                "blobs of radius {low} to {high} µm: from 0.1 to 100 µm, the smallest first"
            )));
        }
        if self.colours.is_empty() || self.colours.len() > MOST_COLOURS {
            return Err(Error::invalid_argument(format!(
                "blobs of {} colours: one at least, and {MOST_COLOURS} at most",
                self.colours.len()
            )));
        }
        if let Some(period) = self.period
            && !(period.is_finite() && period > 0.0 && period <= REACH)
        {
            return Err(Error::invalid_argument(format!(
                "blobs repeating every {period} µm: a period above 0 and at most {REACH} µm"
            )));
        }
        let per_cell = self.density * cell_side(high).powi(2) / 1e6;
        if per_cell > MOST_PER_CELL {
            return Err(Error::invalid_argument(format!(
                "{} blobs to a mm² of up to {high} µm radius: {per_cell:.0} to a cell {} µm across, and at most {MOST_PER_CELL}; fewer blobs, or smaller",
                self.density,
                cell_side(high)
            )));
        }
        self.surface.check()
    }
}

/// The side of a cell, µm: four of the largest radius, so that a blob reaches little beyond
/// its own cell.
fn cell_side(largest: f64) -> f64 {
    (4.0 * largest).max(1.0)
}

/// One blob, in µm, with the share of each channel's light it lets through.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Blob {
    centre: (f64, f64),
    radius: f64,
    transmits: [f32; 3],
}

impl Blob {
    /// How much of the point at (`x`, `y`) it covers, of points `spacing` µm apart: all of it
    /// within, fading over the spacing at its rim; or, if smaller than half the spacing, its
    /// share of the point's square, if that holds its centre.
    fn coverage(&self, x: f64, y: f64, spacing: f64) -> f32 {
        let (dx, dy) = (x - self.centre.0, y - self.centre.1);
        if self.radius < 0.5 * spacing {
            let half = 0.5 * spacing;
            let inside = -half < dx && dx <= half && -half < dy && dy <= half;
            return if inside {
                (std::f64::consts::PI * self.radius * self.radius / (spacing * spacing)).min(1.0)
                    as f32
            } else {
                0.0
            };
        }
        let d = (dx * dx + dy * dy).sqrt();
        ((self.radius - d) / spacing + 0.5).clamp(0.0, 1.0) as f32
    }
}

/// The blobs of a rectangle of cells, each cell's in a run.
struct Cells {
    first: (i64, i64),
    columns: i64,
    starts: Vec<usize>,
    blobs: Vec<Blob>,
}

impl Cells {
    /// The blobs of cell (`cx`, `cy`).
    fn of(&self, cx: i64, cy: i64) -> &[Blob] {
        let k = ((cy - self.first.1) * self.columns + (cx - self.first.0)) as usize;
        &self.blobs[self.starts[k]..self.starts[k + 1]]
    }
}

/// Coloured blobs scattered over clear glass (see the module's description).
#[derive(Debug)]
pub struct Blobs {
    config: BlobConfig,
    /// The side of a cell, µm.
    cell: f64,
    /// The average number of blobs to a cell.
    per_cell: f64,
    /// For blobs that repeat, their period in cells.
    period: Option<i64>,
    /// Each colour's share of the light it lets through, linear.
    colours: Vec<[f32; 3]>,
    tiles: Tiles,
}

impl Blobs {
    /// The blobs `config` describes, with the default cache and renderer.
    pub fn new(config: BlobConfig) -> Result<Self> {
        Self::with(config, &Options::new())
    }

    /// The blobs `config` describes, their tiles kept and drawn as `options` says.
    pub fn with(config: BlobConfig, options: &Options) -> Result<Self> {
        config.check()?;
        let cell = cell_side(config.radius[1]);
        let per_cell = config.density * cell * cell / 1e6;
        let period = config
            .period
            .map(|period| ((period / cell).round() as i64).max(1));
        let colours = config.colours.iter().map(|c| colour::linear(*c)).collect();
        Ok(Self {
            config,
            cell,
            per_cell,
            period,
            colours,
            tiles: Tiles::new(options)?,
        })
    }

    /// What it is.
    pub fn config(&self) -> &BlobConfig {
        &self.config
    }

    /// For blobs that repeat, their period, µm: a whole number of cells.
    pub fn period(&self) -> Option<f64> {
        self.period.map(|cells| cells as f64 * self.cell)
    }

    /// The blobs whose centres are in cell (`cx`, `cy`), as microscope's are.
    fn blobs_in(&self, cx: i64, cy: i64, blobs: &mut Vec<Blob>) {
        let (kx, ky) = match self.period {
            Some(period) => (cx.rem_euclid(period), cy.rem_euclid(period)),
            None => (cx, cy),
        };
        let cell = hash(&[self.config.seed, kx as u64, ky as u64]);
        let [low, high] = self.config.radius;
        for i in 0..poisson(self.per_cell, unit(mix(cell))) {
            let blob = hash(&[cell, i + 1]);
            blobs.push(Blob {
                centre: (
                    (cx as f64 + unit(mix(blob ^ 1))) * self.cell,
                    (cy as f64 + unit(mix(blob ^ 2))) * self.cell,
                ),
                radius: low + (high - low) * unit(mix(blob ^ 3)),
                transmits: self.colours[(mix(blob ^ 4) % self.colours.len() as u64) as usize],
            });
        }
    }

    /// The cells from (`x0`, `y0`) to (`x1`, `y1`) µm, each cell's blobs found once.
    fn cells(&self, (x0, y0): (f64, f64), (x1, y1): (f64, f64)) -> Cells {
        let cell = |v: f64| (v / self.cell).floor() as i64;
        let first = (cell(x0), cell(y0));
        let columns = cell(x1) - first.0 + 1;
        let rows = cell(y1) - first.1 + 1;
        // Each row's blobs, its cells' in order, and where each cell's end.
        let per_row: Vec<(Vec<Blob>, Vec<usize>)> = (0..rows)
            .into_par_iter()
            .map(|r| {
                let (mut blobs, mut ends) = (Vec::new(), Vec::with_capacity(columns as usize));
                for c in 0..columns {
                    self.blobs_in(first.0 + c, first.1 + r, &mut blobs);
                    ends.push(blobs.len());
                }
                (blobs, ends)
            })
            .collect();
        let mut starts = Vec::with_capacity((rows * columns + 1) as usize);
        let mut blobs = Vec::new();
        starts.push(0);
        for (row, ends) in per_row {
            let before = blobs.len();
            starts.extend(ends.into_iter().map(|end| before + end));
            blobs.extend(row);
        }
        Cells {
            first,
            columns,
            starts,
            blobs,
        }
    }

    /// How far a blob may reach from its centre to darken a point of points `spacing` µm
    /// apart.
    fn reach(&self, spacing: f64) -> f64 {
        self.config.radius[1] + spacing
    }

    /// The light that passes the point at (`x`, `y`), of points `spacing` µm apart.
    fn light(&self, cells: &Cells, x: f64, y: f64, spacing: f64) -> [f32; 3] {
        let reach = self.reach(spacing);
        let cell = |v: f64| (v / self.cell).floor() as i64;
        let mut light = [1.0f32; 3];
        for cy in cell(y - reach)..=cell(y + reach) {
            for cx in cell(x - reach)..=cell(x + reach) {
                for blob in cells.of(cx, cy) {
                    let coverage = blob.coverage(x, y, spacing);
                    if coverage > 0.0 {
                        for (l, t) in light.iter_mut().zip(blob.transmits) {
                            *l *= 1.0 - coverage * (1.0 - t);
                        }
                    }
                }
            }
        }
        light
    }
}

/// How many points a side each pixel of `pixel` µm averages: the fewest that keep them at
/// most [`POINT_SPACING`] apart, from 1 to 4.
pub fn points(pixel: f64) -> u32 {
    ((pixel / POINT_SPACING).ceil() as u32).clamp(1, 4)
}

impl Specimen for Blobs {
    fn kind(&self) -> Kind {
        Kind::Blobs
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
        let s = points(pixel);
        let spacing = pixel / f64::from(s);
        let area = patch.area();
        let reach = self.reach(spacing);
        let cells = self.cells(
            (area.min.x - reach, area.min.y - reach),
            (area.max.x + reach, area.max.y + reach),
        );
        let weight = 1.0 / (s * s) as f32;
        let rgb = (0..height)
            .into_par_iter()
            .flat_map_iter(|row| {
                let cells = &cells;
                let j = (patch.first.1 + i64::from(row)) as f64;
                (0..width).map(move |col| {
                    let i = (patch.first.0 + i64::from(col)) as f64;
                    let mut sum = [0.0f32; 3];
                    for k in 0..s * s {
                        let x = (i + (f64::from(k % s) + 0.5) / f64::from(s)) * pixel;
                        let y = (j + (f64::from(k / s) + 0.5) / f64::from(s)) * pixel;
                        for (total, l) in sum.iter_mut().zip(self.light(cells, x, y, spacing)) {
                            *total += l * weight;
                        }
                    }
                    if share < 1.0 {
                        sum.map(|t| t.powf(share))
                    } else {
                        sum
                    }
                })
            })
            .collect();
        Ok(Transmittance { width, height, rgb })
    }

    fn nuclei(&self, area: &Area) -> Result<Vec<Nucleus>> {
        area.check()?;
        // A blob's centre lies within its own cell, so the cells the area touches hold
        // every blob in it.
        let cells = self.cells((area.min.x, area.min.y), (area.max.x, area.max.y));
        Ok(cells
            .blobs
            .iter()
            .filter(|b| area.contains(PointUm::new(b.centre.0, b.centre.1)))
            .map(|b| Nucleus {
                centre: PointUm::new(b.centre.0, b.centre.1),
                depth: THIN / 2.0,
                axes: [b.radius as f32, b.radius as f32, THIN / 2.0],
                angle: 0.0,
            })
            .collect())
    }

    fn tissue(&self, at: PointUm) -> f32 {
        let r = self.config.radius[1];
        let cells = self.cells((at.x - r, at.y - r), (at.x + r, at.y + r));
        let within = cells.blobs.iter().any(|b| {
            let (dx, dy) = (at.x - b.centre.0, at.y - b.centre.1);
            dx * dx + dy * dy <= b.radius * b.radius
        });
        if within { 1.0 } else { 0.0 }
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

/// SplitMix64's finaliser: a well-mixed 64-bit hash of `x`.
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A hash of several numbers, in order.
fn hash(parts: &[u64]) -> u64 {
    parts.iter().fold(0, |acc, &part| mix(acc ^ part))
}

/// A number in [0, 1) from a hash.
fn unit(hash: u64) -> f64 {
    (hash >> 11) as f64 / (1u64 << 53) as f64
}

/// A Poisson-distributed count with mean `mean`, from a uniform number `u`.
fn poisson(mean: f64, u: f64) -> u64 {
    let (mut k, mut p) = (0, (-mean).exp());
    let mut cumulative = p;
    while u > cumulative && k < 1000 {
        k += 1;
        p *= mean / k as f64;
        cumulative += p;
    }
    k
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::specimen::Depth;
    use crate::tiles::FINEST;

    fn blobs(config: BlobConfig) -> Blobs {
        Blobs::with(config, &Options::cpu()).unwrap()
    }

    fn patch(level: u8, first: (i64, i64), size: (u32, u32)) -> Patch {
        Patch {
            level,
            first,
            size,
            depth: Depth::Whole,
        }
    }

    #[test]
    fn its_hash_is_microscopes() {
        // SplitMix64, as microscope's simulator has it: its first output from a state of 0.
        assert_eq!(mix(0), 0xE220_A839_7B1D_CDAF);
        assert_eq!(hash(&[]), 0);
        assert_eq!(hash(&[5]), mix(5));
        assert_eq!(hash(&[1, 2]), mix(mix(1) ^ 2));
        assert!((0.0..1.0).contains(&unit(u64::MAX)));
        assert_eq!(unit(0), 0.0);
    }

    #[test]
    fn a_poisson_count_has_its_mean() {
        let n = 20_000;
        let total: u64 = (0..n).map(|i| poisson(1.5, unit(mix(i)))).sum();
        let mean = total as f64 / n as f64;
        assert!((mean - 1.5).abs() < 0.05, "{mean}");
        assert_eq!(poisson(0.0, 0.999), 0);
        assert_eq!(poisson(1e6, 0.5), 1000, "held to a thousand");
    }

    #[test]
    fn a_configuration_must_draw_something_finite() {
        let ok = BlobConfig::default();
        assert!(ok.check().is_ok());
        let bad = [
            BlobConfig {
                density: -1.0,
                ..ok.clone()
            },
            BlobConfig {
                density: f64::NAN,
                ..ok.clone()
            },
            BlobConfig {
                density: MOST_DENSITY + 1.0,
                ..ok.clone()
            },
            BlobConfig {
                radius: [8.0, 2.0],
                ..ok.clone()
            },
            BlobConfig {
                radius: [0.05, 2.0],
                ..ok.clone()
            },
            BlobConfig {
                radius: [2.0, 200.0],
                ..ok.clone()
            },
            BlobConfig {
                colours: Vec::new(),
                ..ok.clone()
            },
            BlobConfig {
                colours: vec![[0; 3]; MOST_COLOURS + 1],
                ..ok.clone()
            },
            BlobConfig {
                period: Some(0.0),
                ..ok.clone()
            },
            BlobConfig {
                period: Some(f64::INFINITY),
                ..ok.clone()
            },
            // 20,000 to a mm² of up to 100 µm: 3200 to a cell.
            BlobConfig {
                density: MOST_DENSITY,
                radius: [2.0, 100.0],
                ..ok.clone()
            },
            BlobConfig {
                surface: Surface {
                    bow: f64::NAN,
                    ..Surface::FLAT
                },
                ..ok.clone()
            },
        ];
        for config in bad {
            assert!(Blobs::new(config.clone()).is_err(), "{config:?}");
        }
    }

    #[test]
    fn each_cells_blobs_are_found_where_they_lie() {
        let b = blobs(BlobConfig::default());
        let cells = b.cells((-100.0, -70.0), (90.0, 40.0));
        assert_eq!(cells.first, (-4, -3));
        for cy in -3..=1 {
            for cx in -4..=2 {
                let mut own = Vec::new();
                b.blobs_in(cx, cy, &mut own);
                assert_eq!(cells.of(cx, cy), own.as_slice(), "({cx}, {cy})");
                for blob in &own {
                    let (x, y) = blob.centre;
                    assert!(((cx as f64) * 32.0..(cx as f64 + 1.0) * 32.0).contains(&x));
                    assert!(((cy as f64) * 32.0..(cy as f64 + 1.0) * 32.0).contains(&y));
                    assert!((2.0..8.0).contains(&blob.radius));
                }
            }
        }
        assert!(cells.blobs.len() > 20, "{}", cells.blobs.len());
    }

    #[test]
    fn a_blob_covers_its_disc_and_fades_at_its_rim() {
        let blob = Blob {
            centre: (10.0, 10.0),
            radius: 3.0,
            transmits: [0.5; 3],
        };
        assert_eq!(blob.coverage(10.0, 10.0, 0.1), 1.0);
        assert_eq!(blob.coverage(12.9, 10.0, 0.1), 1.0);
        assert!((blob.coverage(13.0, 10.0, 0.1) - 0.5).abs() < 1e-4);
        assert_eq!(blob.coverage(13.1, 10.0, 0.1), 0.0);
        let speck = Blob {
            radius: 0.2,
            ..blob
        };
        let share = (std::f64::consts::PI * 0.04 / 1.0) as f32;
        assert_eq!(
            speck.coverage(10.4, 9.6, 1.0),
            share,
            "its centre in the square"
        );
        assert_eq!(speck.coverage(10.6, 10.0, 1.0), 0.0, "in the next one");
    }

    #[test]
    fn blobs_absorb_their_colour_and_multiply_where_they_overlap() {
        let b = blobs(BlobConfig::default());
        let cells = b.cells((-200.0, -200.0), (200.0, 200.0));
        let blob = cells.blobs[0];
        let (x, y) = blob.centre;
        let light = b.light(&cells, x, y, 0.04);
        for (l, t) in light.iter().zip(blob.transmits) {
            assert!(*l <= t + 1e-6, "{light:?} under {blob:?}");
        }
        // Two blobs over one point let through the product of what each lets through.
        let pair = Cells {
            first: (0, 0),
            columns: 1,
            starts: vec![0, 2],
            blobs: vec![
                Blob {
                    centre: (5.0, 5.0),
                    radius: 3.0,
                    transmits: [0.5, 0.8, 1.0],
                },
                Blob {
                    centre: (6.0, 5.0),
                    radius: 3.0,
                    transmits: [0.5, 0.5, 0.5],
                },
            ],
        };
        let lone = Blobs {
            config: BlobConfig {
                radius: [2.0, 3.0],
                ..BlobConfig::default()
            },
            cell: 1_000.0,
            ..blobs(BlobConfig::default())
        };
        assert_eq!(lone.light(&pair, 5.5, 5.0, 0.04), [0.25, 0.4, 0.5]);
        assert_eq!(lone.light(&pair, 50.0, 50.0, 0.04), [1.0; 3]);
    }

    #[test]
    fn its_blobs_are_drawn_where_its_truth_says() {
        let b = blobs(BlobConfig::default());
        let area = Area::new(PointUm::new(-200.0, -200.0), PointUm::new(200.0, 200.0));
        let nuclei = b.nuclei(&area).unwrap();
        // 1500 to a mm², over 0.16 mm²: about 240.
        assert!((150..350).contains(&nuclei.len()), "{}", nuclei.len());
        // Level 3's 0.32 µm, one point a pixel.
        let p = FINEST * 8.0;
        for n in &nuclei {
            let k = (
                (n.centre.x / p).floor() as i64,
                (n.centre.y / p).floor() as i64,
            );
            let t = b.draw(&patch(3, k, (1, 1))).unwrap().rgb[0];
            assert!(
                t.iter().copied().fold(1.0, f32::min) < 0.6,
                "{t:?} at {:?}",
                n.centre
            );
            assert_eq!(b.tissue(n.centre), 1.0);
            assert_eq!((n.depth, n.axes[2]), (0.25, 0.25));
            assert!((2.0..8.0).contains(&n.axes[0]) && n.axes[0] == n.axes[1]);
        }
        // Away from every blob: clear glass, and no tissue.
        let clear = PointUm::new(5_000.0, 5_000.0);
        let far = (-20..20)
            .flat_map(|i| (-20..20).map(move |j| (i, j)))
            .map(|(i, j)| PointUm::new(clear.x + f64::from(i) * 3.0, clear.y + f64::from(j) * 3.0))
            .find(|at| b.tissue(*at) == 0.0)
            .expect("glass somewhere near");
        let k = ((far.x / p).floor() as i64, (far.y / p).floor() as i64);
        let near = b.nuclei(&Area::new(
            PointUm::new(far.x - 9.0, far.y - 9.0),
            PointUm::new(far.x + 9.0, far.y + 9.0),
        ));
        let touching = near.unwrap().iter().any(|n| {
            let d = ((far.x - n.centre.x).powi(2) + (far.y - n.centre.y).powi(2)).sqrt();
            d <= f64::from(n.axes[0]) + p
        });
        if !touching {
            assert_eq!(b.draw(&patch(3, k, (1, 1))).unwrap().rgb[0], [1.0; 3]);
        }
    }

    #[test]
    fn its_patches_meet_to_the_bit_at_every_level() {
        let b = blobs(BlobConfig::default());
        for level in [0, 3, 5, 8] {
            let whole = b.draw(&patch(level, (-40, 17), (64, 32))).unwrap();
            let left = b.draw(&patch(level, (-40, 17), (24, 32))).unwrap();
            let right = b.draw(&patch(level, (-16, 17), (40, 32))).unwrap();
            for y in 0..32 {
                for x in 0..64 {
                    let part = if x < 24 {
                        left.at(x, y)
                    } else {
                        right.at(x - 24, y)
                    };
                    assert_eq!(whole.at(x, y), part, "level {level}, ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn blobs_smaller_than_a_pixel_still_darken_it() {
        let b = blobs(BlobConfig::default());
        // Level 8's 10.24 µm: every blob is about a pixel or smaller.
        let overview = b.draw(&patch(8, (-100, -100), (200, 200))).unwrap();
        let darkened = overview.rgb.iter().filter(|t| **t != [1.0; 3]).count();
        assert!(darkened > 10_000, "{darkened}");
        // On average, the same light at any scale.
        let mean = |t: &Transmittance| {
            t.rgb.iter().map(|p| f64::from(p[1])).sum::<f64>() / t.rgb.len() as f64
        };
        let coarse = mean(&b.draw(&patch(6, (0, 0), (128, 128))).unwrap());
        let fine = mean(&b.draw(&patch(3, (0, 0), (1024, 1024))).unwrap());
        assert!((coarse - fine).abs() < 0.01, "{coarse} against {fine}");
    }

    #[test]
    fn blobs_lie_in_the_first_layer() {
        let b = blobs(BlobConfig::default());
        let at = |depth| {
            b.draw(&Patch {
                depth,
                ..patch(3, (0, 0), (64, 64))
            })
            .unwrap()
        };
        let whole = at(Depth::Whole);
        assert_eq!(at(Depth::Layers { first: 0, count: 1 }), whole);
        assert_eq!(at(Depth::Layers { first: 0, count: 9 }), whole);
        assert_eq!(
            at(Depth::Layers { first: 1, count: 3 }),
            Transmittance::clear(64, 64)
        );
        assert_eq!(b.thickness(PointUm::new(0.0, 0.0)), THIN);
    }

    #[test]
    fn a_repeating_specimen_repeats() {
        let b = blobs(BlobConfig {
            period: Some(100.0),
            ..BlobConfig::default()
        });
        let period = b.period().expect("repeating");
        assert!((period - 96.0).abs() < 1e-9, "{period}"); // three 32 µm cells
        // 96 µm is 300 pixels of level 3.
        let here = b.draw(&patch(3, (-150, -150), (100, 100))).unwrap();
        let there = b
            .draw(&patch(3, (-150 + 900, -150 - 300), (100, 100)))
            .unwrap();
        for (a, c) in here.rgb.iter().zip(&there.rgb) {
            assert!(
                a.iter().zip(c).all(|(a, c)| (a - c).abs() < 1e-5),
                "{a:?} against {c:?}"
            );
        }
        assert_eq!(blobs(BlobConfig::default()).period(), None);
    }

    #[test]
    fn no_blobs_is_clear_glass() {
        let b = blobs(BlobConfig {
            density: 0.0,
            ..BlobConfig::default()
        });
        assert_eq!(
            b.draw(&patch(2, (0, 0), (32, 32))).unwrap(),
            Transmittance::clear(32, 32)
        );
        let area = Area::new(PointUm::new(0.0, 0.0), PointUm::new(500.0, 500.0));
        assert!(b.nuclei(&area).unwrap().is_empty());
        assert_eq!(b.tissue(PointUm::new(3.0, 3.0)), 0.0);
    }
}
