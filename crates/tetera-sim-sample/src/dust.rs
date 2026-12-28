//! Dust on the slide (P3.08): specks over whatever specimen lies there, moving with it as the
//! stage moves, for a flat field's calibration to tell from the dust on the optics, which
//! stays where it is in the image.
//!
//! **The specks** are scattered over square cells of [`CELL`] µm: each cell's count is a
//! Poisson draw of the density's mean, and each speck's place, radius and depth come from
//! hashes of the seed, the cell and the speck, so any part of the slide has the same specks
//! without storing them. A speck is grey, a Gaussian shadow: at `d` µm from its middle it
//! stops `depth × exp(−d² / 2r²)` of the light, its radius `r` from [`SPECK_RADIUS`] and its
//! depth from [`SPECK_DEPTH`]. Where two overlap, the light they let through multiplies.
//!
//! **A pixel** of `p` µm sees a speck blurred by its own width, `p / √12`, as the targets'
//! pixels do: its shadow as wide as `√(r² + p²/12)` and as much shallower, the light it stops
//! in all kept, so that a coarse view sees each speck as its share of a pixel.
//!
//! **[`Dusted`]** lays the dust over a specimen, in the thin layer at its lower face, as
//! [`crate::Blobs`] lie: a view or a tile that takes in part of that layer takes that power
//! of the dust's shade. Everything else is the specimen's own.

use crate::noise::{Seed, hash, unit};
use crate::specimen::{Area, Kind, Nucleus, Patch, Specimen, THIN, Transmittance, View};
use crate::surface::Surface;
use crate::tiles::CacheStats;
use std::any::Any;
use std::sync::Arc;
use tetera_core::{Error, PointUm, Result};

/// The most specks a mm² of the slide may hold.
pub const MOST_DUST: f64 = 100.0;
/// A speck's radius, its shadow's σ, µm: from, to.
pub const SPECK_RADIUS: [f32; 2] = [1.5, 6.0];
/// How much of the light a speck stops at its middle: from, to.
pub const SPECK_DEPTH: [f32; 2] = [0.3, 0.8];
/// The side of the cells the specks are scattered over, µm.
pub const CELL: f64 = 50.0;
/// A shadow is taken to end this many of its σ from its middle, where it stops less than a
/// three-thousandth of the light.
const SHADOW: f64 = 4.0;

/// The hashes' uses.
const COUNT: u32 = 70;
const PLACE_X: u32 = 71;
const PLACE_Y: u32 = 72;
const RADIUS: u32 = 73;
const DEPTH: u32 = 74;

/// The dust on a slide: how much, and which.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlideDust {
    /// The same seed scatters the same specks.
    pub seed: u64,
    /// Specks a mm², on average: from 0, none, to [`MOST_DUST`].
    pub density: f64,
}

impl SlideDust {
    /// No dust.
    pub const NONE: SlideDust = SlideDust {
        seed: 0,
        density: 0.0,
    };

    /// Whether there is none.
    pub fn is_none(&self) -> bool {
        self.density == 0.0
    }

    /// Whether it is dust there can be: a density from 0 to [`MOST_DUST`] a mm².
    pub fn check(&self) -> Result<()> {
        if !(self.density.is_finite() && (0.0..=MOST_DUST).contains(&self.density)) {
            return Err(Error::invalid_argument(format!(
                "{} specks of dust a mm² of the slide: from 0 to {MOST_DUST}",
                self.density
            )));
        }
        Ok(())
    }

    /// The specks whose middles lie in cell (`cx`, `cy`).
    fn specks_in(&self, seed: Seed, cx: i32, cy: i32, specks: &mut Vec<Speck>) {
        let mean = self.density * CELL * CELL / 1e6;
        let u = f64::from(unit(hash(seed, COUNT, cx, cy, 0)));
        let (mut k, mut p) = (0, (-mean).exp());
        let mut cumulative = p;
        while u > cumulative && k < 64 {
            k += 1;
            p *= mean / f64::from(k);
            cumulative += p;
        }
        for i in 0..k {
            let draw = |salt: u32| unit(hash(seed, salt, cx, cy, i));
            let between = |[low, high]: [f32; 2], t: f32| low + (high - low) * t;
            specks.push(Speck {
                centre: PointUm::new(
                    (f64::from(cx) + f64::from(draw(PLACE_X))) * CELL,
                    (f64::from(cy) + f64::from(draw(PLACE_Y))) * CELL,
                ),
                radius: between(SPECK_RADIUS, draw(RADIUS)),
                depth: between(SPECK_DEPTH, draw(DEPTH)),
            });
        }
    }

    /// The specks whose shadows reach into `area`, seen by pixels of `pixel` µm.
    pub fn specks(&self, area: &Area, pixel: f64) -> Vec<Speck> {
        let mut specks = Vec::new();
        if self.is_none() {
            return specks;
        }
        let seed = Seed::new(self.seed);
        let reach = SHADOW * Speck::width(SPECK_RADIUS[1], pixel);
        let cell = |v: f64| (v / CELL).floor() as i32;
        for cy in cell(area.min.y - reach)..=cell(area.max.y + reach) {
            for cx in cell(area.min.x - reach)..=cell(area.max.x + reach) {
                self.specks_in(seed, cx, cy, &mut specks);
            }
        }
        specks
    }

    /// The share of the light the dust lets through at each of `width` × `height` pixels of
    /// `pixel` µm, row by row, the first's corner at `corner`.
    pub fn shade(&self, corner: PointUm, width: u32, height: u32, pixel: f64) -> Vec<f32> {
        let mut shade = vec![1.0f32; width as usize * height as usize];
        let far = PointUm::new(
            corner.x + f64::from(width) * pixel,
            corner.y + f64::from(height) * pixel,
        );
        for speck in self.specks(&Area::new(corner, far), pixel) {
            let reach = SHADOW * Speck::width(speck.radius, pixel);
            // The pixels whose middles lie within its reach.
            let span = |middle: f64, from: f64, size: u32| {
                let first = ((middle - reach - from) / pixel - 0.5).ceil().max(0.0);
                let last = ((middle + reach - from) / pixel - 0.5)
                    .floor()
                    .min(f64::from(size) - 1.0);
                (first as i64, last as i64)
            };
            let (i0, i1) = span(speck.centre.x, corner.x, width);
            let (j0, j1) = span(speck.centre.y, corner.y, height);
            for j in j0..=j1 {
                let y = corner.y + (j as f64 + 0.5) * pixel;
                for i in i0..=i1 {
                    let x = corner.x + (i as f64 + 0.5) * pixel;
                    shade[j as usize * width as usize + i as usize] *=
                        speck.through(x - speck.centre.x, y - speck.centre.y, pixel);
                }
            }
        }
        shade
    }
}

/// A speck of dust on the slide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Speck {
    /// Its middle on the slide, µm.
    pub centre: PointUm,
    /// Its radius, its shadow's σ, µm.
    pub radius: f32,
    /// How much of the light it stops at its middle, 0 to 1.
    pub depth: f32,
}

impl Speck {
    /// The σ of the shadow of a speck of `radius` µm that a pixel of `pixel` µm sees, µm.
    fn width(radius: f32, pixel: f64) -> f64 {
        (f64::from(radius).powi(2) + pixel * pixel / 12.0).sqrt()
    }

    /// The share of the light it lets through at (`dx`, `dy`) µm from its middle, seen by a
    /// pixel of `pixel` µm: its shadow as wide as the pixel blurs it, and as much shallower.
    pub fn through(&self, dx: f64, dy: f64, pixel: f64) -> f32 {
        let r2 = f64::from(self.radius).powi(2);
        let s2 = r2 + pixel * pixel / 12.0;
        let depth = f64::from(self.depth) * r2 / s2;
        (1.0 - depth * (-(dx * dx + dy * dy) / (2.0 * s2)).exp()) as f32
    }
}

/// A specimen with dust over it (see the module's description).
#[derive(Debug, Clone)]
pub struct Dusted {
    inner: Arc<dyn Specimen>,
    dust: SlideDust,
}

impl Dusted {
    /// `dust` over `inner`.
    pub fn new(inner: Arc<dyn Specimen>, dust: SlideDust) -> Result<Self> {
        dust.check()?;
        Ok(Self { inner, dust })
    }

    /// The specimen under the dust.
    pub fn inner(&self) -> &Arc<dyn Specimen> {
        &self.inner
    }

    /// The dust.
    pub fn dust(&self) -> SlideDust {
        self.dust
    }

    /// `t`, `width` × `height` pixels of `pixel` µm from `corner`, in the dust's shade, as
    /// much of it as `share` of the thin layer takes in.
    fn shaded(
        &self,
        mut t: Transmittance,
        corner: PointUm,
        pixel: f64,
        share: f32,
    ) -> Transmittance {
        if share == 0.0 || self.dust.is_none() {
            return t;
        }
        let shade = self.dust.shade(corner, t.width, t.height, pixel);
        for (rgb, s) in t.rgb.iter_mut().zip(shade) {
            let s = if share < 1.0 { s.powf(share) } else { s };
            for c in rgb {
                *c *= s;
            }
        }
        t
    }
}

impl Specimen for Dusted {
    fn kind(&self) -> Kind {
        self.inner.kind()
    }

    fn render(&self, view: &View) -> Result<Transmittance> {
        let t = self.inner.render(view)?;
        Ok(self.shaded(t, view.origin, view.pixel, view.depth.share(THIN)))
    }

    fn draw(&self, patch: &Patch) -> Result<Transmittance> {
        let t = self.inner.draw(patch)?;
        Ok(self.shaded(t, patch.origin(), patch.pixel(), patch.depth.share(THIN)))
    }

    fn nuclei(&self, area: &Area) -> Result<Vec<Nucleus>> {
        self.inner.nuclei(area)
    }

    fn tissue(&self, at: PointUm) -> f32 {
        self.inner.tissue(at)
    }

    fn surface(&self) -> Surface {
        self.inner.surface()
    }

    fn thickness(&self, at: PointUm) -> f32 {
        self.inner.thickness(at).max(THIN)
    }

    fn cache(&self) -> CacheStats {
        self.inner.cache()
    }

    fn renderer(&self) -> Option<&str> {
        self.inner.renderer()
    }

    /// The specimen under the dust's own, so that a caller who knows its kind still reaches
    /// its type.
    fn as_any(&self) -> &dyn Any {
        self.inner.as_any()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::specimen::Depth;
    use crate::{Glass, GlassConfig};

    fn glass() -> Arc<dyn Specimen> {
        Arc::new(Glass::new(GlassConfig::default()).unwrap())
    }

    fn dust(density: f64) -> SlideDust {
        SlideDust { seed: 7, density }
    }

    #[test]
    fn a_density_is_from_none_to_the_most() {
        assert!(dust(0.0).check().is_ok() && dust(MOST_DUST).check().is_ok());
        for wrong in [-1.0, MOST_DUST * 2.0, f64::NAN] {
            assert!(dust(wrong).check().is_err(), "{wrong}");
            assert!(Dusted::new(glass(), dust(wrong)).is_err());
        }
        assert!(SlideDust::NONE.is_none());
    }

    #[test]
    fn the_specks_are_as_dense_as_asked_and_the_same_each_time() {
        let mm = Area::new(PointUm::new(0.0, 0.0), PointUm::new(10_000.0, 10_000.0));
        let specks = dust(20.0).specks(&mm, 1.0);
        // 100 mm² at 20 a mm², and the cells around: within 5 σ of 2,000-odd.
        let n = specks.len() as f64;
        assert!((n - 2_000.0).abs() < 5.0 * 2_000f64.sqrt() + 150.0, "{n}");
        assert_eq!(specks, dust(20.0).specks(&mm, 1.0), "the same");
        assert_ne!(
            specks,
            SlideDust {
                seed: 8,
                ..dust(20.0)
            }
            .specks(&mm, 1.0)
        );
        assert!(
            specks
                .iter()
                .all(|s| (SPECK_RADIUS[0]..=SPECK_RADIUS[1]).contains(&s.radius)
                    && (SPECK_DEPTH[0]..=SPECK_DEPTH[1]).contains(&s.depth))
        );
        assert!(SlideDust::NONE.specks(&mm, 1.0).is_empty());
    }

    #[test]
    fn a_specks_shadow_is_deepest_at_its_middle_and_a_coarse_pixel_keeps_its_share() {
        let speck = Speck {
            centre: PointUm::new(0.0, 0.0),
            radius: 4.0,
            depth: 0.6,
        };
        assert!((speck.through(0.0, 0.0, 1e-6) - 0.4).abs() < 1e-6);
        assert!(speck.through(4.0, 0.0, 1e-6) > speck.through(2.0, 0.0, 1e-6));
        assert!((speck.through(40.0, 0.0, 1e-6) - 1.0).abs() < 1e-6);
        // The light it stops, summed over pixels, the same at any pixel.
        let stopped = |p: f64| {
            let n = (60.0 / p) as i64;
            let mut sum = 0.0;
            for j in -n..=n {
                for i in -n..=n {
                    let (x, y) = (i as f64 * p, j as f64 * p);
                    sum += f64::from(1.0 - speck.through(x, y, p)) * p * p;
                }
            }
            sum
        };
        let fine = stopped(0.25);
        for p in [1.0, 4.0, 8.0] {
            assert!(
                (stopped(p) - fine).abs() < 0.02 * fine,
                "{p}: {}",
                stopped(p)
            );
        }
    }

    #[test]
    fn dust_shades_a_view_where_its_specks_are_and_moves_with_the_slide() {
        let dusted = Dusted::new(glass(), dust(MOST_DUST)).unwrap();
        let view = View::new(PointUm::new(1_000.0, 2_000.0), 200, 150, 0.5);
        let drawn = dusted.render(&view).unwrap();
        let shade = dust(MOST_DUST).shade(view.origin, 200, 150, 0.5);
        for (t, s) in drawn.rgb.iter().zip(&shade) {
            assert_eq!(*t, [*s; 3], "grey, over clear glass");
        }
        assert!(shade.iter().any(|&s| s < 0.8), "a speck in 100 × 75 µm");
        // The same place in a view 20 pixels further on: the dust is on the slide.
        let on = View {
            origin: PointUm::new(1_010.0, 2_000.0),
            ..view
        };
        let moved = dusted.render(&on).unwrap();
        for j in 0..150 {
            for i in 0..180 {
                let (a, b) = (drawn.rgb[j * 200 + i + 20][0], moved.rgb[j * 200 + i][0]);
                assert!((a - b).abs() < 1e-6, "({i}, {j}): {a} and {b}");
            }
        }
    }

    #[test]
    fn the_dust_lies_in_the_thin_layer_and_the_rest_is_the_specimens() {
        let inner = glass();
        let dusted = Dusted::new(inner.clone(), dust(MOST_DUST)).unwrap();
        let view = View::new(PointUm::new(1_000.0, 2_000.0), 200, 150, 0.5);
        let above = view.at(Depth::Layers { first: 1, count: 2 });
        assert_eq!(
            dusted.render(&above).unwrap(),
            Transmittance::clear(200, 150)
        );
        let patch = Patch {
            level: 4,
            first: (1_000, 3_000),
            size: (64, 64),
            depth: Depth::Whole,
        };
        let drawn = dusted.draw(&patch).unwrap();
        let shade = dust(MOST_DUST).shade(patch.origin(), 64, 64, patch.pixel());
        assert!(drawn.rgb.iter().zip(&shade).all(|(t, s)| *t == [*s; 3]));
        let at = PointUm::new(3.0, 4.0);
        assert_eq!(dusted.thickness(at), THIN, "glass, with dust on it");
        assert_eq!(
            (dusted.kind(), dusted.tissue(at), dusted.surface()),
            (Kind::Glass, 0.0, inner.surface())
        );
        assert!(
            dusted.as_any().downcast_ref::<Glass>().is_some(),
            "the specimen's type"
        );
        let none = Dusted::new(inner, SlideDust::NONE).unwrap();
        assert_eq!(none.render(&view).unwrap(), Transmittance::clear(200, 150));
        assert_eq!(none.dust(), SlideDust::NONE);
        assert!(none.inner().as_any().downcast_ref::<Glass>().is_some());
    }
}
