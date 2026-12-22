//! The H&E model: a section of stained tissue on a slide, as each stain's density at a
//! position and depth, and its colour by absorbance. Ported from Tetera's simulator, whose
//! numbers these are; [`Stain`] scales them, and at its defaults leaves every one as it was.
//! [`crate::Tissue`] draws it as a specimen.
//!
//! Positions are in µm on the slide, depths in µm above the section's lower face, densities
//! in optical density per µm of the light's path.

use crate::noise::{Seed, cellular, fbm, hash, improved, smoothstep, unit};
use crate::surface::Surface;
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::{Error, Result};

/// Each stain's amount: optical density per µm at a point, or summed over a path.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stains {
    /// Haematoxylin: nuclei, blue-purple.
    pub haematoxylin: f32,
    /// Eosin: cytoplasm, collagen and red cells, pink.
    pub eosin: f32,
}

impl Stains {
    fn add(self, other: Stains) -> Stains {
        Stains {
            haematoxylin: self.haematoxylin + other.haematoxylin,
            eosin: self.eosin + other.eosin,
        }
    }

    fn scale(self, k: f32) -> Stains {
        Stains {
            haematoxylin: self.haematoxylin * k,
            eosin: self.eosin * k,
        }
    }
}

/// Haematoxylin's optical density per unit amount in red, green and blue (Ruifrok and
/// Johnston, 2001).
pub const HAEMATOXYLIN: [f32; 3] = [0.650, 0.704, 0.286];
/// Eosin's (Ruifrok and Johnston, 2001).
pub const EOSIN: [f32; 3] = [0.072, 0.990, 0.105];

/// The light that passes `stains`, summed over its path, in red, green and blue: Beer–Lambert,
/// `10^(−OD)` in each channel.
pub fn transmittance(stains: Stains) -> [f32; 3] {
    std::array::from_fn(|c| {
        let od = stains.haematoxylin * HAEMATOXYLIN[c] + stains.eosin * EOSIN[c];
        10f32.powf(-od)
    })
}

pub use crate::colour::srgb8;

/// How the section is cut and laid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SectionConfig {
    /// Its thickness, µm: 3 to 5.
    pub thickness: f32,
    /// Its lower face: flat, or tilted and bowed.
    pub surface: Surface,
    /// Whether it lies folded in places.
    pub folds: bool,
    /// The pieces it is in: none, for a section over the whole slide.
    pub pieces: Pieces,
}

impl Default for SectionConfig {
    fn default() -> Self {
        Self {
            thickness: 4.0,
            surface: Surface::FLAT,
            folds: false,
            pieces: Pieces::NONE,
        }
    }
}

/// The most pieces a section is in.
pub const MOST_PIECES: usize = 4;

/// How far a piece's edge wanders from its ellipse, µm, at most, either way.
pub const EDGE_UM: f64 = 120.0;

/// The wavelength of the noise that roughens a piece's edge, µm.
const EDGE_WAVELENGTH: f64 = 700.0;

/// A piece of a section, as a slide holds a section's pieces apart: an ellipse, its
/// axes along the slide's, its edge roughened by noise. The tissue within it is the sample's,
/// its glass among it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    /// Its middle on the slide, µm.
    pub centre: [f64; 2],
    /// Its half-widths along x and y, µm: 200 to 50,000.
    pub radii: [f64; 2],
}

impl Piece {
    /// How much of (`x`, `y`) is within it, 0 to 1: its edge, `d` µm beyond the ellipse along
    /// its smaller half-width, moved by up to [`EDGE_UM`] by noise, and 4 µm wide.
    fn within(&self, seed: Seed, x: f64, y: f64) -> f32 {
        let ([cx, cy], [a, b]) = (self.centre, self.radii);
        let (u, v) = ((x - cx) / a, (y - cy) / b);
        let d = ((u * u + v * v).sqrt() - 1.0) * a.min(b);
        // The noise is about −1 to 1: held to it, so that the edge keeps within its reach.
        let noise = improved(seed, OUTLINE, x, y, EDGE_WAVELENGTH).clamp(-1.0, 1.0);
        let rough = EDGE_UM * f64::from(noise);
        1.0 - smoothstep(-2.0, 2.0, (d + rough) as f32)
    }
}

/// The pieces a section is in: at most [`MOST_PIECES`], or none, for a section over
/// the whole slide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pieces {
    pieces: [Piece; MOST_PIECES],
    len: usize,
}

impl Pieces {
    /// None: the section covers the whole slide.
    pub const NONE: Pieces = Pieces {
        pieces: [Piece {
            centre: [0.0, 0.0],
            radii: [0.0, 0.0],
        }; MOST_PIECES],
        len: 0,
    };

    /// `pieces`, each checked: at most [`MOST_PIECES`], each in the slide's reach, its
    /// half-widths 200 to 50,000 µm.
    pub fn new(pieces: &[Piece]) -> Result<Self> {
        if pieces.len() > MOST_PIECES {
            return Err(Error::invalid_argument(format!(
                "a section in {} pieces: at most {MOST_PIECES}",
                pieces.len()
            )));
        }
        let mut out = Self::NONE;
        for (k, p) in pieces.iter().enumerate() {
            let centre = p.centre.iter().all(|c| c.is_finite() && c.abs() <= 1e6);
            if !centre || !p.radii.iter().all(|r| (200.0..=50_000.0).contains(r)) {
                return Err(Error::invalid_argument(format!(
                    "piece {} at {:?} µm, its half-widths {:?}: a middle on the slide, and half-widths of 200 to 50,000 µm",
                    k + 1,
                    p.centre,
                    p.radii
                )));
            }
            out.pieces[k] = *p;
        }
        out.len = pieces.len();
        Ok(out)
    }

    /// Each piece.
    pub fn as_slice(&self) -> &[Piece] {
        &self.pieces[..self.len]
    }

    /// How much of (`x`, `y`) is within a piece, 0 to 1: the most of any; 1 with none.
    pub(crate) fn within(&self, seed: Seed, x: f64, y: f64) -> f32 {
        if self.len == 0 {
            return 1.0;
        }
        self.as_slice()
            .iter()
            .map(|p| p.within(seed, x, y))
            .fold(0.0, f32::max)
    }
}

/// A nucleus: where it is and its shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeNucleus {
    /// Its centre on the slide, µm.
    pub centre: (f64, f64),
    /// Its centre's depth in the section, µm.
    pub depth: f32,
    /// Its semi-axes, µm: along its orientation, across it, and in depth.
    pub axes: [f32; 3],
    /// Its orientation, radians.
    pub angle: f32,
    /// Its haematoxylin at its darkest, OD/µm.
    pub darkness: f32,
}

/// A red cell in a vessel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RedCell {
    /// Its centre on the slide, µm.
    pub centre: (f64, f64),
    /// Its centre's depth in the section, µm.
    pub depth: f32,
}

// Salts, one for each use of the hash.
const MASK: u32 = 1;
const GLANDS: u32 = 10;
const FAT: u32 = 11;
const ANGLE: u32 = 12;
const WAVER: u32 = 13;
const CLEFT: u32 = 14;
const GLAND_CELLS: u32 = 15;
const GLAND_EDGE: u32 = 16;
const FAT_CELLS: u32 = 17;
const VESSELS: u32 = 18;
const NUCLEI: u32 = 20;
const NUCLEUS_EDGE: u32 = 21;
const CHROMATIN: u32 = 22;
const RED_CELLS: u32 = 23;
const FOLDS: u32 = 24;
const OUTLINE: u32 = 25;

/// The nuclei's grid, µm.
pub const NUCLEUS_CELL: f64 = 10.0;
/// The red cells' grid, µm.
pub const RED_CELL_CELL: f64 = 7.0;
const RED_CELL_RADIUS: f32 = 3.6;
/// The fibres' grid of orientations, µm.
const FIBRE_CELL: f64 = 40.0;

/// What the section holds at a point of the slide's plane, through its depth: everything but
/// nuclei and red cells is the same at every depth.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Column {
    /// The stains that don't vary with depth, OD/µm.
    pub stains: Stains,
    /// How much a nucleus is likely here, 0 to 1.
    pub nuclei: f32,
    /// How much this is a vessel's lumen, 0 to 1.
    pub vessel: f32,
    /// A nucleus's orientation here, radians.
    pub angle: f32,
}

/// How strongly the section is stained, and how many nuclei it holds: each a factor on the
/// model's own amounts. At [`Stain::MODEL`], every factor 1, each density is the model's
/// exactly, to the bit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Stain {
    /// Haematoxylin's amount: the nuclei's darkness, and the faint blue of stroma and glands.
    pub haematoxylin: f32,
    /// Eosin's amount: cytoplasm, collagen, vessels' walls and red cells.
    pub eosin: f32,
    /// How likely a nucleus is, wherever the tissue holds them: 0 for none, up to a nucleus
    /// wherever one may be.
    pub nuclei: f32,
}

impl Stain {
    /// The model's own stain: every factor 1.
    pub const MODEL: Stain = Stain {
        haematoxylin: 1.0,
        eosin: 1.0,
        nuclei: 1.0,
    };

    /// The most each factor may be.
    pub const MOST: f32 = 4.0;

    /// Whether it is one the model takes: each factor from 0 to [`Stain::MOST`].
    pub fn check(&self) -> Result<()> {
        let factors = [self.haematoxylin, self.eosin, self.nuclei];
        if !factors.iter().all(|f| (0.0..=Self::MOST).contains(f)) {
            return Err(Error::invalid_argument(format!(
                "a stain of haematoxylin {}, eosin {} and nuclei {}: each from 0 to {}",
                self.haematoxylin,
                self.eosin,
                self.nuclei,
                Self::MOST
            )));
        }
        Ok(())
    }
}

impl Default for Stain {
    fn default() -> Self {
        Self::MODEL
    }
}

/// A procedural H&E sample, from a seed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeSample {
    pub(crate) seed: Seed,
    pub(crate) section: SectionConfig,
    pub(crate) stain: Stain,
}

impl HeSample {
    /// The sample from `seed`, its section cut and laid as `section` says, stained as the
    /// model has it.
    pub fn new(seed: u64, section: SectionConfig) -> Result<Self> {
        if !(3.0..=5.0).contains(&section.thickness) {
            return Err(Error::invalid_argument(format!(
                "a section {} µm thick: it is 3 to 5 µm thick",
                section.thickness
            )));
        }
        section.surface.check()?;
        Ok(Self {
            seed: Seed::new(seed),
            section,
            stain: Stain::MODEL,
        })
    }

    /// The same sample, stained as `stain` says.
    pub fn stained(self, stain: Stain) -> Result<Self> {
        stain.check()?;
        Ok(Self { stain, ..self })
    }

    /// How its section is cut and laid.
    pub fn section(&self) -> SectionConfig {
        self.section
    }

    /// How it is stained.
    pub fn stain(&self) -> Stain {
        self.stain
    }

    /// Its seed, folded to 32 bits, as the hashes take it.
    pub fn seed(&self) -> Seed {
        self.seed
    }

    /// The section's lower face at (`x`, `y`), µm above the slide's plane at the surface's
    /// pivot.
    pub fn lower_face(&self, x: f64, y: f64) -> f64 {
        self.section.surface.height(x, y)
    }

    /// Whether (`x`, `y`) lies in a fold, where the section is doubled.
    pub fn folded(&self, x: f64, y: f64) -> bool {
        self.section.folds && improved(self.seed, FOLDS, x, y, 2_000.0).abs() < 0.03
    }

    /// The section's thickness at (`x`, `y`): doubled in a fold.
    pub fn thickness(&self, x: f64, y: f64) -> f32 {
        if self.folded(x, y) {
            2.0 * self.section.thickness
        } else {
            self.section.thickness
        }
    }

    /// How much of the column at (`x`, `y`) is tissue: 0 over glass, 1 over
    /// tissue, and between them over the few micrometres of its edge. A vessel's lumen is
    /// tissue: the section holds it. Only within its pieces, if it has any.
    pub fn tissue(&self, x: f64, y: f64) -> f32 {
        let within = self.section.pieces.within(self.seed, x, y);
        if within == 0.0 {
            return 0.0;
        }
        within * smoothstep(-0.152, -0.148, fbm(self.seed, MASK, x, y, 800.0, 4))
    }

    /// The column at (`x`, `y`).
    pub fn column(&self, x: f64, y: f64) -> Column {
        let s = self.seed;
        let tissue = self.tissue(x, y);
        if tissue == 0.0 {
            return Column::default();
        }
        let glands = smoothstep(0.175, 0.225, improved(s, GLANDS, x, y, 450.0));
        let fat = smoothstep(0.275, 0.325, improved(s, FAT, x, y, 350.0)) * (1.0 - glands);
        let mut stroma = 1.0 - glands - fat;
        let mut stains = Stains::default();
        let mut epithelium = 0.0;
        let mut angle = self.fibre_angle(x, y);
        if glands > 0.0 {
            let g = cellular(s, GLAND_CELLS, x, y, 180.0);
            let radius = 180.0 * (0.30 + 0.12 * unit(g.hash));
            let d = g.f1 * (1.0 + 0.06 * improved(s, GLAND_EDGE, x, y, 25.0));
            let lumen = 1.0 - smoothstep(radius - 17.0, radius - 15.0, d);
            let epi = smoothstep(radius - 17.0, radius - 15.0, d)
                * (1.0 - smoothstep(radius - 1.0, radius + 1.0, d));
            epithelium = glands * epi;
            stroma += glands * (1.0 - lumen - epi);
            stains = stains.add(
                Stains {
                    haematoxylin: 0.02,
                    eosin: 0.10,
                }
                .scale(epithelium),
            );
            if epi > 0.0 {
                // Columnar cells: nuclei along the radius.
                angle = g.offset.1.atan2(g.offset.0);
            }
        }
        // Vessels run through stroma and fat.
        let v = improved(s, VESSELS, x, y, 350.0).abs();
        let vessel = (1.0 - smoothstep(0.022, 0.028, v)) * (1.0 - glands);
        let wall =
            smoothstep(0.022, 0.028, v) * (1.0 - smoothstep(0.030, 0.034, v)) * (1.0 - glands);
        // What is neither lumen nor wall; rounding may leave a hair below zero.
        let open = (1.0 - vessel - wall).max(0.0);
        if stroma > 0.0 {
            stains = stains.add(
                Stains {
                    haematoxylin: 0.0,
                    eosin: self.collagen(x, y),
                }
                .scale(stroma * open),
            );
        }
        if fat > 0.0 {
            let c = cellular(s, FAT_CELLS, x, y, 70.0);
            let membrane = 1.0 - smoothstep(0.9, 1.5, c.f2 - c.f1);
            stains.eosin += 0.12 * membrane * fat * open;
        }
        stains.eosin += 0.16 * wall;
        let nuclei = (0.30 * stroma + 0.85 * epithelium + 0.06 * fat) * open;
        // The stain's factors last, each on its own, so that at 1 they change no bit.
        let stains = stains.scale(tissue);
        Column {
            stains: Stains {
                haematoxylin: stains.haematoxylin * self.stain.haematoxylin,
                eosin: stains.eosin * self.stain.eosin,
            },
            nuclei: (nuclei * tissue * self.stain.nuclei).min(1.0),
            vessel: vessel * tissue,
            angle,
        }
    }

    /// The fibres' direction at (`x`, `y`), radians.
    fn fibre_angle(&self, x: f64, y: f64) -> f32 {
        std::f32::consts::PI * improved(self.seed, ANGLE, x, y, 250.0)
    }

    /// Collagen's eosin at (`x`, `y`): stripes across the fibres' direction, which sweeps in
    /// bundles, with pale clefts.
    fn collagen(&self, x: f64, y: f64) -> f32 {
        // Stripes on each corner of a 40 µm grid, in that corner's direction and its own
        // coordinates, blended across the cell, so the direction can turn without the
        // stripes tearing.
        let (fx, fy) = (x / FIBRE_CELL, y / FIBRE_CELL);
        let (cx, cy) = (fx.floor(), fy.floor());
        let (tx, ty) = ((fx - cx) as f32, (fy - cy) as f32);
        let waver = 2.5 * improved(self.seed, WAVER, x, y, 30.0);
        let stripe = |kx: f64, ky: f64| {
            let (ox, oy) = ((cx + kx) * FIBRE_CELL, (cy + ky) * FIBRE_CELL);
            let theta = self.fibre_angle(ox, oy);
            let (dx, dy) = ((x - ox) as f32, (y - oy) as f32);
            let across = -theta.sin() * dx + theta.cos() * dy;
            let bundle = 0.5 + 0.5 * (std::f32::consts::TAU * across / 6.0 + waver).sin();
            let fibril = 0.5 + 0.5 * (std::f32::consts::TAU * across / 1.7 + 2.0 * waver).sin();
            let s = 0.65 * bundle + 0.35 * fibril;
            s * s * s
        };
        let top = stripe(0.0, 0.0) * (1.0 - tx) + stripe(1.0, 0.0) * tx;
        let bottom = stripe(0.0, 1.0) * (1.0 - tx) + stripe(1.0, 1.0) * tx;
        let f = top * (1.0 - ty) + bottom * ty;
        let cleft = smoothstep(-0.44, -0.46, improved(self.seed, CLEFT, x, y, 40.0));
        let grain = 0.85 + 0.15 * improved(self.seed, WAVER + 100, x, y, 0.8);
        0.16 * (0.45 + 0.55 * f) * grain * (1.0 - cleft)
    }

    /// The nucleus in grid cell (`i`, `j`), if one is there: decided at its own centre.
    pub fn nucleus(&self, i: i32, j: i32) -> Option<HeNucleus> {
        let h = hash(self.seed, NUCLEI, i, j, 0);
        let u = |k: u32| unit(hash(self.seed, NUCLEI + 100 + k, i, j, 0));
        let centre = (
            (f64::from(i) + 0.5 + 0.35 * f64::from(2.0 * u(0) - 1.0)) * NUCLEUS_CELL,
            (f64::from(j) + 0.5 + 0.35 * f64::from(2.0 * u(1) - 1.0)) * NUCLEUS_CELL,
        );
        let column = self.column(centre.0, centre.1);
        if unit(h) >= column.nuclei {
            return None;
        }
        let a = 2.2 + 1.6 * u(2);
        Some(HeNucleus {
            centre,
            depth: self.thickness(centre.0, centre.1) * u(3),
            axes: [a, a * (0.55 + 0.45 * u(4)), 2.0 + u(5)],
            angle: column.angle,
            darkness: 0.50 * (0.8 + 0.4 * u(6)) * self.stain.haematoxylin,
        })
    }

    /// The red cell in grid cell (`i`, `j`), if one is there: decided at its own centre.
    pub fn red_cell(&self, i: i32, j: i32) -> Option<RedCell> {
        let u = |k: u32| unit(hash(self.seed, RED_CELLS + k, i, j, 0));
        let centre = (
            (f64::from(i) + 0.5 + 0.25 * f64::from(2.0 * u(1) - 1.0)) * RED_CELL_CELL,
            (f64::from(j) + 0.5 + 0.25 * f64::from(2.0 * u(2) - 1.0)) * RED_CELL_CELL,
        );
        if u(0) >= 0.7 * self.column(centre.0, centre.1).vessel {
            return None;
        }
        let t = self.thickness(centre.0, centre.1);
        Some(RedCell {
            centre,
            depth: 1.0 + (t - 2.0) * u(3),
        })
    }

    /// The nuclei whose centres lie in [`x0`, `x1`) × [`y0`, `y1`), row of cells by row of
    /// cells, each row's from the least x.
    pub fn nuclei(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<HeNucleus> {
        // A nucleus's centre lies within its own cell, jittered less than half a cell, so
        // the cells the rectangle touches hold every nucleus in it. Rows are found in
        // parallel, and kept in their order.
        let cell = |v: f64| (v / NUCLEUS_CELL).floor() as i32;
        (cell(y0)..=cell(y1))
            .into_par_iter()
            .flat_map_iter(|j| {
                (cell(x0)..=cell(x1)).filter_map(move |i| {
                    self.nucleus(i, j).filter(|n| {
                        (x0..x1).contains(&n.centre.0) && (y0..y1).contains(&n.centre.1)
                    })
                })
            })
            .collect()
    }

    /// A nucleus's haematoxylin at (`x`, `y`) and `depth` in the section, OD/µm.
    pub fn nucleus_density(&self, n: &HeNucleus, x: f64, y: f64, depth: f32) -> f32 {
        let (dx, dy) = ((x - n.centre.0) as f32, (y - n.centre.1) as f32);
        let (sin, cos) = n.angle.sin_cos();
        let (along, across) = (cos * dx + sin * dy, -sin * dx + cos * dy);
        let dz = depth - n.depth;
        let [a, b, c] = n.axes;
        let lateral = (along / a).powi(2) + (across / b).powi(2);
        let q = lateral + (dz / c).powi(2);
        if q > 1.2 {
            return 0.0;
        }
        let edge = q * (1.0 + 0.08 * improved(self.seed, NUCLEUS_EDGE, x, y, 2.0));
        // Densest at its centre, fading toward its edge. Its membrane is a darker ring around
        // each depth's cross-section, not a shell, so its centre stays darkest at its depth.
        let body = smoothstep(1.0, 0.82, edge) * (1.0 - 0.25 * q);
        let cross_section = (1.0 - (dz / c).powi(2)).max(1e-3);
        let rim = 1.0 + 0.3 * smoothstep(0.6, 0.85, lateral / cross_section);
        let clumps = 1.0 - smoothstep(0.0, 0.35, cellular(self.seed, CHROMATIN, x, y, 0.7).f1);
        let grain = improved(self.seed, CHROMATIN + 100, x, y, 0.5);
        let chromatin = 0.62 + 0.25 * clumps + 0.13 * grain;
        n.darkness * body * rim * chromatin
    }

    /// A red cell's eosin at (`x`, `y`) and `depth` in the section, OD/µm: a disc 2 µm thick,
    /// paler at its centre.
    pub fn red_cell_density(&self, cell: &RedCell, x: f64, y: f64, depth: f32) -> f32 {
        let (dx, dy) = ((x - cell.centre.0) as f32, (y - cell.centre.1) as f32);
        let r = (dx * dx + dy * dy).sqrt() / RED_CELL_RADIUS;
        if r > 1.0 {
            return 0.0;
        }
        let disc = smoothstep(1.0, 0.9, r) * smoothstep(1.0, 0.8, (depth - cell.depth).abs());
        0.40 * (1.0 - 0.35 * (1.0 - r * r)) * disc * self.stain.eosin
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> HeSample {
        HeSample::new(7, SectionConfig::default()).unwrap()
    }

    #[test]
    fn colour_is_by_absorbance() {
        assert_eq!(
            transmittance(Stains::default()),
            [1.0, 1.0, 1.0],
            "no stain is white"
        );
        let h = transmittance(Stains {
            haematoxylin: 1.0,
            eosin: 0.0,
        });
        assert!(h[2] > h[0] && h[0] > h[1], "blue-purple: {h:?}");
        let e = transmittance(Stains {
            haematoxylin: 0.0,
            eosin: 1.0,
        });
        assert!(e[1] < e[2] && e[1] < e[0], "pink, green the darkest: {e:?}");
        let more = transmittance(Stains {
            haematoxylin: 2.0,
            eosin: 0.0,
        });
        assert!((0..3).all(|c| more[c] < h[c]), "more stain is darker");
        assert!((h[0] - 10f32.powf(-0.650)).abs() < 1e-6);
        assert_eq!(srgb8([1.0, 0.0, 0.5]), [255, 0, 188]);
        assert_eq!(srgb8([0.002, 2.0, -1.0]), [7, 255, 0]);
    }

    #[test]
    fn a_section_is_three_to_five_micrometres_thick_and_tilted_finitely() {
        let tilt = |tilt| Surface {
            tilt,
            pivot: (2_000.0, 1_000.0),
            ..Surface::FLAT
        };
        for (thickness, surface) in [
            (2.9, Surface::FLAT),
            (5.1, Surface::FLAT),
            (4.0, tilt([f64::NAN, 0.0])),
            (4.0, tilt([0.0, 21.0])),
        ] {
            assert!(
                HeSample::new(
                    1,
                    SectionConfig {
                        thickness,
                        surface,
                        folds: false,
                        pieces: Pieces::NONE,
                    }
                )
                .is_err()
            );
        }
        let tilted = HeSample::new(
            1,
            SectionConfig {
                surface: tilt([0.5, -1.0]),
                ..SectionConfig::default()
            },
        )
        .unwrap();
        assert_eq!(tilted.lower_face(2_000.0, 1_000.0), 0.0);
        assert!((tilted.lower_face(4_000.0, 0.0) - 2.0).abs() < 1e-12);
        assert_eq!(sample().section(), SectionConfig::default());
        assert_eq!(tilted.section().surface.tilt, [0.5, -1.0]);
    }

    #[test]
    fn a_fold_doubles_the_section_within_its_band() {
        let folded = HeSample::new(
            7,
            SectionConfig {
                folds: true,
                ..SectionConfig::default()
            },
        )
        .unwrap();
        let mut inside = 0;
        for i in 0..4_000 {
            let x = f64::from(i) * 5.0;
            if folded.folded(x, 0.0) {
                inside += 1;
                assert_eq!(folded.thickness(x, 0.0), 8.0);
                assert_eq!(sample().thickness(x, 0.0), 4.0, "without folds, never");
            }
        }
        assert!(
            (1..4_000).contains(&inside),
            "{inside} of 4000 points in a fold"
        );
    }

    #[test]
    fn bare_glass_holds_nothing_and_tissue_its_parts() {
        let s = sample();
        let (mut glass, mut tissue, mut vessel, mut fat_or_lumen) = (0, 0, 0, 0);
        for j in 0..200 {
            for i in 0..200 {
                let c = s.column(f64::from(i) * 20.0, f64::from(j) * 20.0);
                if c == Column::default() {
                    glass += 1;
                } else {
                    tissue += 1;
                }
                if c.vessel > 0.95 {
                    vessel += 1;
                    assert!(c.stains.eosin < 0.02, "a lumen's own stain is faint: {c:?}");
                }
                if c.stains.eosin < 0.02 && c.stains.haematoxylin < 0.002 && c != Column::default()
                {
                    fat_or_lumen += 1;
                }
            }
        }
        let fraction = f64::from(tissue) / 40_000.0;
        assert!(
            (0.30..=0.85).contains(&fraction),
            "tissue covers {fraction}"
        );
        assert!(
            glass > 0 && vessel > 0 && fat_or_lumen > 0,
            "{glass} {vessel} {fat_or_lumen}"
        );
    }

    #[test]
    fn its_tissue_is_0_over_glass_1_over_tissue_and_between_at_its_edge() {
        let s = sample();
        let (mut glass, mut inside) = (None, None);
        for k in 0..40_000 {
            let (x, y) = (f64::from(k % 200) * 20.0, f64::from(k / 200) * 20.0);
            let t = s.tissue(x, y);
            assert!((0.0..=1.0).contains(&t), "{t} at ({x}, {y})");
            if t == 0.0 {
                assert_eq!(s.column(x, y), Column::default(), "glass at ({x}, {y})");
            }
            if t == 0.0 {
                glass.get_or_insert((x, y));
            } else if t == 1.0 {
                inside.get_or_insert((x, y));
            }
        }
        let (mut a, mut b) = (glass.expect("glass"), inside.expect("tissue"));
        // Halved between glass and tissue down to 0.01 µm: its edge between, and narrow.
        let mut between = 0.0;
        while (a.0 - b.0).hypot(a.1 - b.1) > 0.01 {
            let m = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            let t = s.tissue(m.0, m.1);
            if t > 0.0 && t < 1.0 {
                between = t;
            }
            if t < 0.5 { a = m } else { b = m }
        }
        assert!(between > 0.0 && between < 1.0, "an edge between: {between}");
        let at = |p: (f64, f64), dx: f64| s.tissue(p.0 + dx, p.1);
        assert!(
            (-20..=20).any(|k| at(a, f64::from(k)) == 0.0)
                && (-20..=20).any(|k| at(a, f64::from(k)) == 1.0),
            "glass and tissue within 20 µm of the edge, across it or along"
        );
    }

    #[test]
    fn every_column_keeps_its_densities_in_range() {
        use rayon::prelude::*;
        let s = sample();
        // 250,000 columns 4 µm apart over 2 mm: tissue edges, vessels and glands meeting.
        let worst = (0..500)
            .into_par_iter()
            .map(|j| {
                (0..500).fold([0.0f32; 4], |m, i| {
                    let c = s.column(f64::from(i) * 4.0 + 0.3, f64::from(j) * 4.0 + 0.7);
                    for v in [c.nuclei, c.vessel, c.stains.eosin, c.stains.haematoxylin] {
                        assert!(v >= 0.0, "{c:?}");
                    }
                    [
                        m[0].max(c.nuclei),
                        m[1].max(c.vessel),
                        m[2].max(c.stains.eosin),
                        m[3].max(c.stains.haematoxylin),
                    ]
                })
            })
            .reduce(|| [0.0; 4], |a, b| std::array::from_fn(|k| a[k].max(b[k])));
        assert!(worst[0] <= 1.0 && worst[1] <= 1.0, "likelihoods: {worst:?}");
        assert!(
            worst[2] <= 0.25 && worst[3] <= 0.025,
            "densities, OD/µm: {worst:?}"
        );
        assert!(worst.iter().all(|&v| v > 0.0), "each present: {worst:?}");
    }

    #[test]
    fn a_rectangle_lists_the_nuclei_whose_centres_lie_in_it() {
        let s = sample();
        let around = s.nuclei(900.0, 900.0, 1_200.0, 1_200.0);
        for (x0, y0, x1, y1) in [
            (1_000.0, 1_000.0, 1_100.0, 1_100.0),
            (1_000.4, 999.6, 1_009.9, 1_030.1),
            (995.1, 1_004.9, 1_090.0, 1_010.0),
        ] {
            let mut expected: Vec<HeNucleus> = around
                .iter()
                .filter(|n| (x0..x1).contains(&n.centre.0) && (y0..y1).contains(&n.centre.1))
                .copied()
                .collect();
            let mut listed = s.nuclei(x0, y0, x1, y1);
            let key = |n: &HeNucleus| (n.centre.0.to_bits(), n.centre.1.to_bits());
            expected.sort_by_key(key);
            listed.sort_by_key(key);
            assert_eq!(listed, expected, "({x0}, {y0}) to ({x1}, {y1})");
        }
    }

    #[test]
    fn nuclei_are_dense_enough_and_darkest_at_their_own_depth() {
        let s = sample();
        let nuclei = s.nuclei(0.0, 0.0, 2_000.0, 2_000.0);
        let per_mm2 = nuclei.len() as f64 / 4.0;
        assert!(
            (1_000.0..=10_000.0).contains(&per_mm2),
            "{per_mm2} nuclei a mm²"
        );
        for n in nuclei.iter().take(200) {
            let (x, y) = n.centre;
            let at = s.nucleus_density(n, x, y, n.depth);
            assert!(at > 0.15, "{at} at its centre: {n:?}");
            for dz in [1.0, 2.0] {
                assert!(s.nucleus_density(n, x, y, n.depth + dz) < at);
                assert!(s.nucleus_density(n, x, y, n.depth - dz) < at);
            }
            assert_eq!(s.nucleus_density(n, x, y, n.depth + 4.0), 0.0, "beyond it");
            assert!((0.0..=s.thickness(x, y)).contains(&n.depth));
            let [a, b, c] = n.axes;
            assert!((2.2..=3.8).contains(&a) && b <= a && (2.0..=3.0).contains(&c));
        }
    }

    #[test]
    fn red_cells_fill_lumens_paler_at_their_centres() {
        let s = sample();
        let mut found = 0;
        for j in 0..400 {
            for i in 0..400 {
                if let Some(cell) = s.red_cell(i, j) {
                    found += 1;
                    let (x, y) = cell.centre;
                    assert!(s.column(x, y).vessel > 0.0);
                    let centre = s.red_cell_density(&cell, x, y, cell.depth);
                    let rim = s.red_cell_density(&cell, x + 2.5, y, cell.depth);
                    assert!(rim > centre && centre > 0.2, "{centre} then {rim}");
                    assert_eq!(s.red_cell_density(&cell, x + 4.0, y, cell.depth), 0.0);
                    assert_eq!(s.red_cell_density(&cell, x, y, cell.depth + 1.5), 0.0);
                }
            }
        }
        assert!(found > 0, "no red cells in 2.8 mm²");
    }

    #[test]
    fn a_section_in_pieces_has_tissue_only_within_them_its_edges_rough() {
        let pieces = [
            Piece {
                centre: [2_000.0, 3_000.0],
                radii: [800.0, 500.0],
            },
            Piece {
                centre: [5_000.0, 3_000.0],
                radii: [300.0, 1_200.0],
            },
        ];
        let cut = HeSample::new(
            7,
            SectionConfig {
                pieces: Pieces::new(&pieces).unwrap(),
                ..SectionConfig::default()
            },
        )
        .unwrap();
        let whole = sample();
        // On a grid 10 µm apart over both: beyond each ellipse by more than the edge's reach,
        // glass; within it by more, the whole section's tissue; between, some of each.
        let (mut inside, mut outside, mut edge_in, mut edge_out) = (0, 0, 0, 0);
        for j in 0..400 {
            for i in 0..600 {
                let (x, y) = (1_000.0 + 10.0 * f64::from(i), 1_500.0 + 10.0 * f64::from(j));
                let beyond = pieces
                    .iter()
                    .map(|p| {
                        let (u, v) = (
                            (x - p.centre[0]) / p.radii[0],
                            (y - p.centre[1]) / p.radii[1],
                        );
                        ((u * u + v * v).sqrt() - 1.0) * p.radii[0].min(p.radii[1])
                    })
                    .fold(f64::INFINITY, f64::min);
                let (t, w) = (cut.tissue(x, y), whole.tissue(x, y));
                if beyond > EDGE_UM + 2.0 {
                    assert_eq!(t, 0.0, "glass at ({x}, {y}), {beyond} µm out");
                    outside += 1;
                } else if beyond < -(EDGE_UM + 2.0) {
                    assert_eq!(t, w, "the whole section's tissue at ({x}, {y})");
                    inside += 1;
                } else if w == 1.0 {
                    if t == 1.0 {
                        edge_in += 1
                    } else if t == 0.0 {
                        edge_out += 1
                    }
                }
            }
        }
        assert!(
            inside > 10_000 && outside > 10_000,
            "{inside} in, {outside} out"
        );
        // The edge wanders: the whole section's tissue is cut within the edge's reach, and
        // kept in places, both.
        assert!(
            edge_in > 500 && edge_out > 500,
            "{edge_in} kept, {edge_out} cut"
        );
        // The column follows: no stain beyond the pieces.
        assert_eq!(cut.column(500.0, 500.0), Column::default());
        // With none, the section is the whole slide's.
        assert_eq!(Pieces::new(&[]).unwrap(), Pieces::NONE);
        assert_eq!(SectionConfig::default().pieces.as_slice(), []);
        assert_eq!(Pieces::new(&pieces).unwrap().as_slice(), pieces);
    }

    #[test]
    fn a_pieces_edge_is_4_um_wide_wherever_the_noise_moves_it() {
        // A round piece, its edge crossed along 16 rays from its middle a twentieth of a µm at a
        // time: within it, wholly; beyond, not at all; and between, falling, over 4 µm of the
        // edge's own distance, which the noise's slope along a ray squeezes or stretches.
        let pieces = Pieces::new(&[Piece {
            centre: [3_000.0, 2_000.0],
            radii: [1_000.0, 1_000.0],
        }])
        .unwrap();
        let seed = Seed::new(7);
        let mut moved = Vec::new();
        for ray in 0..16 {
            let angle = f64::from(ray) * std::f64::consts::TAU / 16.0;
            let (c, s) = (angle.cos(), angle.sin());
            let at = |r: f64| pieces.within(seed, 3_000.0 + r * c, 2_000.0 + r * s);
            assert_eq!(at(1_000.0 - EDGE_UM - 2.5), 1.0);
            assert_eq!(at(1_000.0 + EDGE_UM + 2.5), 0.0);
            let steps: Vec<f64> = (0..=5_000)
                .map(|k| 1_000.0 - EDGE_UM - 2.5 + 0.05 * f64::from(k))
                .collect();
            let partly: Vec<f64> = steps
                .iter()
                .copied()
                .filter(|&r| {
                    let w = at(r);
                    w > 0.0 && w < 1.0
                })
                .collect();
            let (first, last) = (partly[0], partly[partly.len() - 1]);
            assert!(
                (2.5..=8.0).contains(&(last - first)),
                "ray {ray}: {first} to {last}"
            );
            assert!(steps.windows(2).all(|w| at(w[1]) <= at(w[0])), "ray {ray}");
            moved.push(f64::midpoint(first, last) - 1_000.0);
        }
        // The noise moves the edge in and out, by no more than its reach.
        assert!(moved.iter().all(|m| m.abs() <= EDGE_UM), "{moved:?}");
        assert!(
            moved.iter().any(|m| *m > 10.0) && moved.iter().any(|m| *m < -10.0),
            "{moved:?}"
        );
    }

    #[test]
    fn a_sections_pieces_are_refused_too_many_too_small_too_large_or_nowhere() {
        let piece = |centre: [f64; 2], radii: [f64; 2]| Piece { centre, radii };
        let ok = piece([0.0, 0.0], [200.0, 50_000.0]);
        assert!(Pieces::new(&[ok; MOST_PIECES]).is_ok());
        let refused = |pieces: &[Piece], why: &str| {
            let e = Pieces::new(pieces).unwrap_err();
            assert!(e.message().contains(why), "{pieces:?}: {e}");
        };
        refused(&[ok; MOST_PIECES + 1], "a section in 5 pieces: at most 4");
        refused(&[ok, piece([0.0, 0.0], [199.0, 500.0])], "piece 2 at");
        refused(
            &[piece([0.0, 0.0], [500.0, 50_001.0])],
            "half-widths of 200 to 50,000 µm",
        );
        refused(
            &[piece([f64::NAN, 0.0], [500.0, 500.0])],
            "a middle on the slide",
        );
        refused(
            &[piece([0.0, 2e6], [500.0, 500.0])],
            "a middle on the slide",
        );
    }
}
