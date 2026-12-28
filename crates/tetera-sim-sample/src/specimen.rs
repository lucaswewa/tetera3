//! The [`Specimen`] trait: what lies on the slide, drawn at any place, scale and depth, with
//! its ground truth. After microscope's `Specimen`, which drew a region at a scale; here a
//! specimen gives its transmittance, linear light, at any depth, with the truth beside it.
//!
//! **The slide's plane** is in µm, x to the right and y down, as the camera sees it. Every
//! specimen is endless: it covers the whole plane, as far as a stage could go, by tiles.
//!
//! **Depth** is in µm above the section's lower face, which lies on its [`Surface`]. A thin
//! specimen, a smear or a print, lies in one layer, the first.
//!
//! **Two ways to draw:**
//! - [`Specimen::render`] gives a [`View`], any rectangle at any pixel size, from the tiles it
//!   keeps: each pixel the average of what it covers, from the level of detail just finer.
//! - [`Specimen::draw`] gives a [`Patch`], a rectangle of one level's own pixels, drawn on the
//!   CPU and kept nowhere: the twin a GPU's drawing is held to, and what a tile is.

use crate::surface::Surface;
use crate::tiles::{COARSEST, CacheStats, FINEST, level_for};
use rayon::prelude::*;
use std::any::Any;
use std::fmt;
use tetera_core::{Error, PointUm, Result};

/// Depth is drawn in layers this thick, µm.
pub const LAYER: f32 = 0.5;

/// How thick a thin specimen is, µm: one layer, the first above its lower face.
pub const THIN: f32 = LAYER;

/// The most pixels a view or a patch holds: 2²⁵, a frame of 32 megapixels.
pub const MOST_PIXELS: u64 = 1 << 25;

/// The smallest pixel a view may have, µm: a nanometre.
pub const LEAST_PIXEL: f64 = 1e-3;

/// How far from the slide's origin anything is drawn, µm, each way: a metre.
pub const REACH: f64 = 1e6;

/// The largest area whose nuclei are listed at once, mm².
pub const MOST_AREA_MM2: f64 = 100.0;

/// Which of a section's depths are drawn, as layers of [`LAYER`] µm above its lower face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Depth {
    /// The whole section, however thick it is there: what a lens sees with every depth in
    /// focus.
    Whole,
    /// `count` layers from the `first`: a slice, as a lens's depth of field takes one.
    Layers {
        /// The first layer: 0 begins at the lower face.
        first: u8,
        /// How many, 1 at least.
        count: u8,
    },
}

impl Depth {
    /// Whether it is one to draw: at least one layer, and the last no further than layer 255.
    pub fn check(&self) -> Result<()> {
        if let Depth::Layers { first, count } = *self
            && (count == 0 || u16::from(first) + u16::from(count) > 256)
        {
            return Err(Error::invalid_argument(format!(
                "{count} layers from layer {first}: one layer at least, and none past layer 255"
            )));
        }
        Ok(())
    }

    /// Its depths in a section `thickness` µm thick, µm above the lower face: from, to. Empty,
    /// from and to the same, if it lies beyond the section.
    pub fn span(&self, thickness: f32) -> (f32, f32) {
        match *self {
            Depth::Whole => (0.0, thickness),
            Depth::Layers { first, count } => {
                let from = (f32::from(first) * LAYER).min(thickness);
                let to = ((f32::from(first) + f32::from(count)) * LAYER).min(thickness);
                (from, to)
            }
        }
    }

    /// The share of a specimen `thickness` µm thick, its matter spread evenly through it, that
    /// these depths take in: 0 to 1.
    pub fn share(&self, thickness: f32) -> f32 {
        if thickness <= 0.0 {
            return 0.0;
        }
        let (from, to) = self.span(thickness);
        ((to - from) / thickness).clamp(0.0, 1.0)
    }
}

/// A view of the slide: a rectangle of pixels at any pixel size, what [`Specimen::render`]
/// draws. Pixel (`i`, `j`) covers the square from `origin` + (`i`, `j`) × `pixel` to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Its first pixel's corner on the slide, µm.
    pub origin: PointUm,
    /// Its width, pixels.
    pub width: u32,
    /// Its height, pixels.
    pub height: u32,
    /// Its pixels' side, µm.
    pub pixel: f64,
    /// The depths it takes in.
    pub depth: Depth,
}

impl View {
    /// `width` × `height` pixels of `pixel` µm, from `origin`, of the whole section.
    pub fn new(origin: PointUm, width: u32, height: u32, pixel: f64) -> Self {
        Self {
            origin,
            width,
            height,
            pixel,
            depth: Depth::Whole,
        }
    }

    /// `width` × `height` pixels of `pixel` µm, centred on `centre`, as a camera sees the
    /// slide under it, of the whole section.
    pub fn centred(centre: PointUm, width: u32, height: u32, pixel: f64) -> Self {
        let origin = PointUm::new(
            centre.x - f64::from(width) * pixel / 2.0,
            centre.y - f64::from(height) * pixel / 2.0,
        );
        Self::new(origin, width, height, pixel)
    }

    /// The same view, of `depth`.
    pub fn at(self, depth: Depth) -> Self {
        Self { depth, ..self }
    }

    /// What it covers on the slide.
    pub fn area(&self) -> Area {
        Area::new(
            self.origin,
            PointUm::new(
                self.origin.x + f64::from(self.width) * self.pixel,
                self.origin.y + f64::from(self.height) * self.pixel,
            ),
        )
    }

    /// The level of detail its tiles come from: the one just finer than its pixel.
    pub fn level(&self) -> u8 {
        level_for(self.pixel)
    }

    /// The middle of pixel (`i`, `j`), µm.
    pub fn centre_of(&self, i: u32, j: u32) -> PointUm {
        PointUm::new(
            self.origin.x + (f64::from(i) + 0.5) * self.pixel,
            self.origin.y + (f64::from(j) + 0.5) * self.pixel,
        )
    }

    /// Whether it is one to draw: some pixels, but no more than [`MOST_PIXELS`]; a pixel's
    /// side a number of [`LEAST_PIXEL`] at least; and all of it within [`REACH`] of the
    /// origin.
    pub fn check(&self) -> Result<()> {
        self.depth.check()?;
        let area = self.area();
        let pixels = u64::from(self.width) * u64::from(self.height);
        let placed = [area.min.x, area.min.y, area.max.x, area.max.y]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= REACH);
        if pixels == 0
            || pixels > MOST_PIXELS
            || !(self.pixel.is_finite() && self.pixel >= LEAST_PIXEL)
            || !placed
        {
            return Err(Error::invalid_argument(format!(
                "a view of {} × {} pixels of {} µm from ({}, {}) µm: some pixels and at most {MOST_PIXELS}, a pixel's side of {LEAST_PIXEL} µm at least, and within {REACH} µm of the slide's origin",
                self.width, self.height, self.pixel, self.origin.x, self.origin.y
            )));
        }
        Ok(())
    }
}

/// A rectangle of one level of detail's own pixels, from pixel `first` of the level: what
/// [`Specimen::draw`] draws, exactly, and a tile is one. Level ℓ's pixel is
/// [`FINEST`] × 2^ℓ µm, and its pixel (`k`, `l`) covers the square from (`k`, `l`) × the pixel to
/// the next, so each pixel has its place on the level, whatever patch holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Patch {
    /// Its level of detail, 0 to [`COARSEST`].
    pub level: u8,
    /// Its first pixel's place on the level: column, row.
    pub first: (i64, i64),
    /// How many pixels: across, down.
    pub size: (u32, u32),
    /// The depths it takes in.
    pub depth: Depth,
}

impl Patch {
    /// Its pixels' side, µm.
    pub fn pixel(&self) -> f64 {
        FINEST * f64::from(1u32 << self.level.min(COARSEST))
    }

    /// Its first pixel's corner on the slide, µm.
    pub fn origin(&self) -> PointUm {
        let p = self.pixel();
        PointUm::new(self.first.0 as f64 * p, self.first.1 as f64 * p)
    }

    /// What it covers on the slide.
    pub fn area(&self) -> Area {
        let p = self.pixel();
        Area::new(
            self.origin(),
            PointUm::new(
                self.first.0.saturating_add(i64::from(self.size.0)) as f64 * p,
                self.first.1.saturating_add(i64::from(self.size.1)) as f64 * p,
            ),
        )
    }

    /// Whether it is one to draw: a level there is, some pixels but no more than
    /// [`MOST_PIXELS`], and all of it within [`REACH`] of the origin.
    pub fn check(&self) -> Result<()> {
        self.depth.check()?;
        let pixels = u64::from(self.size.0) * u64::from(self.size.1);
        let area = self.area();
        let placed = [area.min.x, area.min.y, area.max.x, area.max.y]
            .iter()
            .all(|v| v.abs() <= REACH);
        if self.level > COARSEST || pixels == 0 || pixels > MOST_PIXELS || !placed {
            return Err(Error::invalid_argument(format!(
                "a patch of {} × {} pixels from ({}, {}) at level {}: a level from 0 to {COARSEST}, some pixels and at most {MOST_PIXELS}, and within {REACH} µm of the slide's origin",
                self.size.0, self.size.1, self.first.0, self.first.1, self.level
            )));
        }
        Ok(())
    }
}

/// A rectangle on the slide, µm: from `min`, which it holds, to `max`, which it doesn't.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    /// Its corner of least x and y.
    pub min: PointUm,
    /// Its corner of most x and y, just outside it.
    pub max: PointUm,
}

impl Area {
    /// From `min` to `max`.
    pub fn new(min: PointUm, max: PointUm) -> Self {
        Self { min, max }
    }

    /// Whether `p` lies in it.
    pub fn contains(&self, p: PointUm) -> bool {
        (self.min.x..self.max.x).contains(&p.x) && (self.min.y..self.max.y).contains(&p.y)
    }

    /// Its area, mm².
    pub fn square_mm(&self) -> f64 {
        (self.max.x - self.min.x).max(0.0) * (self.max.y - self.min.y).max(0.0) / 1e6
    }

    /// Whether its nuclei may be listed: its corners numbers within [`REACH`], `max` beyond
    /// `min`, and no more than [`MOST_AREA_MM2`].
    pub fn check(&self) -> Result<()> {
        let placed = [self.min.x, self.min.y, self.max.x, self.max.y]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= REACH);
        if !placed
            || self.max.x <= self.min.x
            || self.max.y <= self.min.y
            || self.square_mm() > MOST_AREA_MM2
        {
            return Err(Error::invalid_argument(format!(
                "an area from ({}, {}) to ({}, {}) µm: its corners within {REACH} µm of the slide's origin, the second beyond the first, and at most {MOST_AREA_MM2} mm²",
                self.min.x, self.min.y, self.max.x, self.max.y
            )));
        }
        Ok(())
    }
}

/// The share of the light a specimen lets through, in linear red, green and blue, for each
/// pixel, row by row: 1 is clear glass.
#[derive(Debug, Clone, PartialEq)]
pub struct Transmittance {
    /// Its width, pixels.
    pub width: u32,
    /// Its height, pixels.
    pub height: u32,
    /// Each pixel's share of the light, row by row.
    pub rgb: Vec<[f32; 3]>,
}

impl Transmittance {
    /// `width` × `height` pixels of clear glass.
    pub fn clear(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgb: vec![[1.0; 3]; width as usize * height as usize],
        }
    }

    /// Pixel (`x`, `y`).
    pub fn at(&self, x: u32, y: u32) -> [f32; 3] {
        self.rgb[y as usize * self.width as usize + x as usize]
    }

    /// As 8-bit sRGB, red, green and blue for each pixel: how it shows over white light.
    pub fn srgb8(&self) -> Vec<u8> {
        self.rgb
            .iter()
            .flat_map(|t| crate::colour::srgb8(*t))
            .collect()
    }

    /// The bytes its pixels take.
    pub fn bytes(&self) -> u64 {
        self.rgb.len() as u64 * std::mem::size_of::<[f32; 3]>() as u64
    }
}

/// A nucleus, or what stands for one, as the specimen drew it: the ground truth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nucleus {
    /// Its centre on the slide, µm.
    pub centre: PointUm,
    /// Its centre's depth, µm above the section's lower face.
    pub depth: f32,
    /// Its semi-axes, µm: along its orientation, across it, and in depth.
    pub axes: [f32; 3],
    /// Its orientation, radians, from the slide's x toward its y.
    pub angle: f32,
}

/// Which kind of specimen one is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    /// A section of tissue stained with haematoxylin and eosin: [`crate::Tissue`].
    Tissue,
    /// Sparse blobs on clear glass: [`crate::Blobs`].
    Blobs,
    /// A picture laid on the slide: [`crate::SlideImage`].
    Image,
    /// Clear glass and nothing on it: [`crate::Glass`].
    Glass,
    /// A stage micrometer, a calibration target: [`crate::Target`] (P3.08).
    Micrometer,
    /// A colour chart, a calibration target: [`crate::Target`] (P3.08).
    ColourChart,
}

impl Kind {
    /// Its name, as a configuration gives it: `tissue`, `blobs`, `image`, `glass`,
    /// `micrometer` or `colour_chart`.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Tissue => "tissue",
            Kind::Blobs => "blobs",
            Kind::Image => "image",
            Kind::Glass => "glass",
            Kind::Micrometer => "micrometer",
            Kind::ColourChart => "colour_chart",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What lies on the slide: drawn at any place, scale and depth, the same each time for the
/// same configuration, with its ground truth. A camera holds one as `Arc<dyn Specimen>` and
/// draws it from any thread; a simulation swaps one for another.
pub trait Specimen: Send + Sync + fmt::Debug {
    /// Which kind it is.
    fn kind(&self) -> Kind;

    /// `view`'s transmittance: each pixel the average of what it covers, from tiles of the
    /// level just finer, which it keeps in its cache, and which its renderer draws, if it has
    /// one, or the CPU.
    fn render(&self, view: &View) -> Result<Transmittance>;

    /// `patch`, drawn on the CPU and kept nowhere: the twin of any other renderer's.
    fn draw(&self, patch: &Patch) -> Result<Transmittance>;

    /// The ground truth: every nucleus whose centre lies in `area`, at most
    /// [`MOST_AREA_MM2`] of it.
    fn nuclei(&self, area: &Area) -> Result<Vec<Nucleus>>;

    /// The ground truth: how much of the column at `at` holds the specimen, its outline. 0
    /// over bare glass, 1 within it.
    fn tissue(&self, at: PointUm) -> f32;

    /// The surface its lower face lies on.
    fn surface(&self) -> Surface;

    /// Its thickness at `at`, µm: a section's, doubled in a fold; [`THIN`] for a thin
    /// specimen; 0 for bare glass.
    fn thickness(&self, at: PointUm) -> f32;

    /// What its cache of tiles has done, and holds.
    fn cache(&self) -> CacheStats;

    /// The renderer that draws its tiles, by name, or none if the CPU draws them.
    fn renderer(&self) -> Option<&str>;

    /// Itself, so that a caller who knows its kind can reach its own type.
    fn as_any(&self) -> &dyn Any;

    /// The ground truth: its lower face's height at `at`, µm above the slide's plane at the
    /// surface's pivot.
    fn lower_face(&self, at: PointUm) -> f64 {
        self.surface().height(at.x, at.y)
    }

    /// The ground truth: its outline over `view`, [`Specimen::tissue`] at each pixel's middle,
    /// row by row.
    fn outline(&self, view: &View) -> Result<Vec<f32>> {
        view.check()?;
        Ok((0..view.height)
            .into_par_iter()
            .flat_map_iter(|j| (0..view.width).map(move |i| self.tissue(view.centre_of(i, j))))
            .collect())
    }
}

/// What draws a specimen's tiles somewhere other than the CPU, as the GPU's renderer does
/// (P1.22). [`crate::gpu::renderer`] gives it; each specimen asks once, as it is made.
pub trait Renderer: Send + Sync + fmt::Debug {
    /// Its name, for people.
    fn name(&self) -> &str;

    /// `patch` of `specimen`, drawn here: [`Specimen::draw`]'s twin, within the bound its
    /// tests hold it to. None if it doesn't draw this kind of specimen, which the CPU then
    /// draws.
    fn draw(&self, specimen: &dyn Specimen, patch: &Patch) -> Option<Result<Transmittance>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_depth_is_layers_from_the_lower_face_held_to_the_section() {
        let slice = Depth::Layers { first: 2, count: 3 };
        assert_eq!(slice.span(4.0), (1.0, 2.5));
        assert_eq!(slice.span(2.0), (1.0, 2.0), "cut by the section's top");
        assert_eq!(slice.span(0.8), (0.8, 0.8), "beyond it, empty");
        assert_eq!(Depth::Whole.span(4.0), (0.0, 4.0));
        assert_eq!(slice.share(4.0), 1.5 / 4.0);
        assert_eq!(Depth::Whole.share(THIN), 1.0);
        let first = Depth::Layers { first: 0, count: 1 };
        assert_eq!((first.share(THIN), slice.share(THIN)), (1.0, 0.0));
        assert_eq!(Depth::Whole.share(0.0), 0.0, "bare glass holds nothing");
        assert!(slice.check().is_ok());
        assert!(
            Depth::Layers {
                first: 200,
                count: 56
            }
            .check()
            .is_ok()
        );
        for wrong in [
            Depth::Layers { first: 3, count: 0 },
            Depth::Layers {
                first: 200,
                count: 57,
            },
        ] {
            let e = wrong.check().unwrap_err();
            assert!(e.message().contains("one layer at least"), "{wrong:?}: {e}");
        }
    }

    #[test]
    fn a_view_covers_its_pixels_from_its_corner_or_about_its_centre() {
        let v = View::centred(PointUm::new(100.0, -50.0), 200, 100, 0.5);
        assert_eq!(v.origin, PointUm::new(50.0, -75.0));
        assert_eq!(v.area(), Area::new(v.origin, PointUm::new(150.0, -25.0)));
        assert_eq!(v.centre_of(0, 0), PointUm::new(50.25, -74.75));
        assert_eq!(v.depth, Depth::Whole);
        let slice = Depth::Layers { first: 1, count: 2 };
        assert_eq!(v.at(slice).depth, slice);
        assert!(v.check().is_ok());
        // 0.5 µm is level 3's 0.32 µm, just finer.
        assert_eq!(v.level(), 3);
    }

    #[test]
    fn a_view_must_be_somewhere_and_something() {
        let ok = View::new(PointUm::new(0.0, 0.0), 64, 64, 0.5);
        for wrong in [
            View { width: 0, ..ok },
            View { height: 0, ..ok },
            View { pixel: 0.0, ..ok },
            View { pixel: 1e-4, ..ok },
            View { pixel: -1.0, ..ok },
            View {
                pixel: f64::NAN,
                ..ok
            },
            View {
                pixel: f64::INFINITY,
                ..ok
            },
            View {
                origin: PointUm::new(f64::NAN, 0.0),
                ..ok
            },
            View {
                origin: PointUm::new(0.0, REACH - 10.0),
                ..ok
            },
            View {
                width: 1 << 14,
                height: 1 << 13,
                ..ok
            },
        ] {
            let e = wrong.check().unwrap_err();
            assert!(e.message().contains("a view of"), "{wrong:?}: {e}");
        }
        assert!(
            View {
                width: 1 << 13,
                height: 1 << 12,
                pixel: 0.04,
                ..ok
            }
            .check()
            .is_ok(),
            "{MOST_PIXELS} pixels, the most"
        );
        assert!(
            View {
                pixel: LEAST_PIXEL,
                ..ok
            }
            .check()
            .is_ok()
        );
        assert!(
            ok.at(Depth::Layers { first: 0, count: 0 }).check().is_err(),
            "no layers"
        );
    }

    #[test]
    fn a_patch_is_its_levels_pixels_placed_by_their_index() {
        let p = Patch {
            level: 3,
            first: (-512, 256),
            size: (256, 128),
            depth: Depth::Whole,
        };
        assert!((p.pixel() - 0.32).abs() < 1e-12);
        assert_eq!(
            p.origin(),
            PointUm::new(-512.0 * p.pixel(), 256.0 * p.pixel())
        );
        assert_eq!(
            p.area().max,
            PointUm::new(-256.0 * p.pixel(), 384.0 * p.pixel())
        );
        assert!(p.check().is_ok());
        for wrong in [
            Patch {
                level: COARSEST + 1,
                ..p
            },
            Patch { size: (0, 4), ..p },
            Patch {
                size: (1 << 14, 1 << 13),
                ..p
            },
            Patch {
                first: (i64::from(i32::MAX), 0),
                ..p
            },
        ] {
            let e = wrong.check().unwrap_err();
            assert!(e.message().contains("a patch of"), "{wrong:?}: {e}");
        }
    }

    #[test]
    fn an_area_holds_its_first_corner_and_not_its_last() {
        let a = Area::new(PointUm::new(0.0, 0.0), PointUm::new(2_000.0, 500.0));
        assert!(a.contains(PointUm::new(0.0, 0.0)) && a.contains(PointUm::new(1_999.9, 499.9)));
        assert!(!a.contains(PointUm::new(2_000.0, 10.0)) && !a.contains(PointUm::new(10.0, -0.1)));
        assert_eq!(a.square_mm(), 1.0);
        assert!(a.check().is_ok());
        let wide = Area::new(PointUm::new(0.0, 0.0), PointUm::new(10_001.0, 10_000.0));
        for wrong in [
            Area::new(PointUm::new(5.0, 0.0), PointUm::new(5.0, 10.0)),
            Area::new(PointUm::new(0.0, 10.0), PointUm::new(10.0, 0.0)),
            Area::new(PointUm::new(f64::NAN, 0.0), PointUm::new(10.0, 10.0)),
            Area::new(PointUm::new(0.0, 0.0), PointUm::new(10.0, 2.0 * REACH)),
            wide,
        ] {
            let e = wrong.check().unwrap_err();
            assert!(e.message().contains("an area from"), "{wrong:?}: {e}");
        }
    }

    #[test]
    fn transmittance_is_clear_glass_by_default_and_shows_as_srgb() {
        let mut t = Transmittance::clear(3, 2);
        assert_eq!(t.rgb.len(), 6);
        assert_eq!(t.at(2, 1), [1.0; 3]);
        t.rgb[5] = [0.0, 0.5, 1.0];
        assert_eq!(t.at(2, 1), [0.0, 0.5, 1.0]);
        assert_eq!(&t.srgb8()[15..], &[0, 188, 255]);
        assert_eq!(t.bytes(), 72);
        assert_eq!(Kind::Image.to_string(), "image");
    }
}
