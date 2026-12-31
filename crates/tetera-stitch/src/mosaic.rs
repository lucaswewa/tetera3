//! The mosaic (ADR-0049, decisions 15 and 16): tiles, once placed, blended into one picture a
//! band of rows at a time, each band from only the tiles over it. Tetera's (its P3.02e and
//! P3.09b).
//!
//! - **Each tile is resampled to its place,** between its four nearest pixels, and each mosaic
//!   pixel is the mean of the tiles over it, each weighted by its distance to its own tile's
//!   nearest edge ([`weight`]): a tile fades out toward its edges, so seams don't show
//!   (feathering; Szeliski, 2006). Where no tile is, the mosaic is [`BACKGROUND`].
//! - **[`Mosaic`] is the picture,** of its size, any band of it drawn on request as rows of
//!   RGB. It asks for each tile, developed, as a band first needs it, and drops it once a band
//!   is past its last row: drawn in order, each tile is asked for once, and a band holds a row
//!   of tiles at most. So its memory is bounded by its width, not its area (plan R13).

use crate::solve::Placed;
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::ops::Range;
use tetera_ext_api::core::{Cancel, Error, PointPx, Result};
use tetera_imaging::{Image, ImageRef};

/// The colour where no tile is: white, as glass in bright field (microscope's), so that a
/// site passed by as glass shows as glass.
pub const BACKGROUND: [u8; 3] = [255, 255, 255];

/// The mosaic's pixels along an axis that a tile `n` pixels long, its first at `at`, covers
/// whole, before `end`: from its first whole pixel to its last. Both from `at`'s floor, as
/// [`Band::add`] reads the tile, since `at` a hair under a whole pixel plus `n − 1` may round
/// up to the next, one pixel past the tile (Tetera's P3.09b′).
fn reach(at: f64, n: u32, end: u32) -> Range<u32> {
    let whole = at.floor();
    let first = whole + if at > whole { 1.0 } else { 0.0 };
    let from = first.max(0.0) as u32;
    let to = (whole + f64::from(n)).clamp(0.0, f64::from(end)) as u32;
    from..to.max(from)
}

/// Where each tile lies in the mosaic.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The mosaic's width and height.
    pub size: (u32, u32),
    /// Each tile's top-left pixel, in the mosaic: none to the left of 0 or above it.
    pub places: Vec<PointPx>,
    /// A tile's width and height.
    pub tile: (u32, u32),
}

impl Layout {
    /// Tiles of `tile` pixels, their top-left pixels at `places`, as the solve found them:
    /// moved by whole pixels so that the mosaic starts at (0, 0), and as large as it must be
    /// to hold every pixel of every tile. Refused, as
    /// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), without tiles, if a
    /// tile is placed nowhere, or for a mosaic too large to be a picture.
    pub fn new(places: &[PointPx], tile: (u32, u32)) -> Result<Self> {
        if places.is_empty() || tile.0 == 0 || tile.1 == 0 {
            return Err(Error::invalid_argument(format!(
                "{} tiles of {} × {}: no mosaic",
                places.len(),
                tile.0,
                tile.1
            )));
        }
        if (places.iter()).any(|p| !(p.x.is_finite() && p.y.is_finite())) {
            return Err(Error::invalid_argument("a tile placed nowhere: no mosaic"));
        }
        let least = |pick: fn(&PointPx) -> f64| {
            (places.iter().map(pick))
                .fold(f64::INFINITY, f64::min)
                .floor()
        };
        let (lx, ly) = (least(|p| p.x), least(|p| p.y));
        let places: Vec<PointPx> = (places.iter())
            .map(|p| PointPx::new(p.x - lx, p.y - ly))
            .collect();
        // A tile's last pixel is `tile − 1` past its first whole one: from the place's floor,
        // as a place a hair under a whole pixel plus `tile − 1` may round up to the next.
        let side = |pick: fn(&PointPx) -> f64, n: u32| {
            let last = (places.iter())
                .map(|p| pick(p).floor() + f64::from(n - 1))
                .fold(0.0, f64::max);
            last + 1.0
        };
        let (w, h) = (side(|p| p.x, tile.0), side(|p| p.y, tile.1));
        let most = f64::from(u32::MAX);
        if !(w < most && h < most) {
            return Err(Error::invalid_argument(format!(
                "a mosaic of {w} × {h} pixels is too large to be a picture"
            )));
        }
        Ok(Self {
            size: (w as u32, h as u32),
            places,
            tile,
        })
    }

    /// The layout of `placed`'s places, of tiles of `tile` pixels.
    pub fn of(placed: &Placed, tile: (u32, u32)) -> Result<Self> {
        Self::new(&placed.places, tile)
    }

    /// The mosaic's rows tile `i` reaches: from the first its pixels cover whole to the last.
    pub fn rows(&self, i: usize) -> Range<u32> {
        reach(self.places[i].y, self.tile.1, self.size.1)
    }

    /// The tiles over `rows` of the mosaic: those that reach any of them, in order.
    pub fn over(&self, rows: &Range<u32>) -> Vec<usize> {
        (0..self.places.len())
            .filter(|&i| {
                let reaches = self.rows(i);
                reaches.start < rows.end && rows.start < reaches.end
            })
            .collect()
    }
}

/// How much a tile's pixel counts in a blend, at `u` across and `v` down in a tile of `size`:
/// its distance to the tile's nearest edge, from a half at an edge pixel to half the shorter
/// side in the middle.
pub fn weight(u: f64, v: f64, size: (u32, u32)) -> f32 {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    (u + 0.5)
        .min(w - 0.5 - u)
        .min(v + 0.5)
        .min(h - 0.5 - v)
        .max(0.0) as f32
}

/// A band of the mosaic, being blended: for each pixel, the weighted sums of its red, green
/// and blue, and of the weights.
#[derive(Debug, Clone)]
pub struct Band {
    rows: Range<u32>,
    width: u32,
    sums: Vec<[f32; 4]>,
}

impl Band {
    /// Rows `rows` of a mosaic `width` wide, nothing added.
    pub fn new(rows: Range<u32>, width: u32) -> Self {
        let pixels = rows.len() * width as usize;
        Self {
            rows,
            width,
            sums: vec![[0.0; 4]; pixels],
        }
    }

    /// Its rows.
    pub fn rows(&self) -> Range<u32> {
        self.rows.clone()
    }

    /// Adds `tile`, RGB, its top-left pixel at `at`: each of the band's pixels it reaches gets
    /// the tile's colour there, between its four nearest pixels, weighted by [`weight`].
    /// Refused, as [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), for a
    /// tile not of RGB.
    pub fn add(&mut self, tile: ImageRef<'_, u8>, at: PointPx) -> Result<()> {
        if tile.channels() != 3 {
            return Err(Error::invalid_argument(format!(
                "a tile of {} channels to blend, not RGB",
                tile.channels()
            )));
        }
        let (w, h) = (tile.width(), tile.height());
        // Mosaic pixel x is the tile's x − at: between its pixels x − ix − 1 and x − ix.
        let (ix, iy) = (at.x.floor(), at.y.floor());
        let (fx, fy) = ((at.x - ix) as f32, (at.y - iy) as f32);
        let columns = reach(at.x, w, self.width);
        let rows = reach(at.y, h, u32::MAX);
        let top = self.rows.start;
        let width = self.width as usize;
        let sample = |x: usize, y: usize, c: usize| f32::from(tile.row(y as u32)[x * 3 + c]);
        self.sums
            .par_chunks_mut(width)
            .enumerate()
            .for_each(|(r, sums)| {
                let y = top + r as u32;
                if !rows.contains(&y) {
                    return;
                }
                // The two rows around it, and how much each counts.
                let below = (f64::from(y) - iy) as usize;
                let ((y0, a0), (y1, a1)) = if fy > 0.0 {
                    ((below - 1, fy), (below, 1.0 - fy))
                } else {
                    ((below, 1.0), (below, 0.0))
                };
                let v = f64::from(y) - at.y;
                for x in columns.clone() {
                    let right = (f64::from(x) - ix) as usize;
                    let ((x0, b0), (x1, b1)) = if fx > 0.0 {
                        ((right - 1, fx), (right, 1.0 - fx))
                    } else {
                        ((right, 1.0), (right, 0.0))
                    };
                    let weight = weight(f64::from(x) - at.x, v, (w, h));
                    let sum = &mut sums[x as usize];
                    for (c, s) in sum.iter_mut().take(3).enumerate() {
                        let top = sample(x0, y0, c) * b0 + sample(x1, y0, c) * b1;
                        let bottom = sample(x0, y1, c) * b0 + sample(x1, y1, c) * b1;
                        *s += weight * (top * a0 + bottom * a1);
                    }
                    sum[3] += weight;
                }
            });
        Ok(())
    }

    /// Its pixels, 8-bit red, green and blue, row by row, from column `columns.start` to the
    /// last before `columns.end`: each the weighted mean of the tiles over it, rounded;
    /// `background` where there are none.
    pub fn pixels(&self, columns: Range<u32>, background: [u8; 3]) -> Vec<u8> {
        let width = self.width as usize;
        let (from, to) = (columns.start as usize, (columns.end as usize).min(width));
        (self.sums.chunks_exact(width))
            .flat_map(|row| &row[from.min(to)..to])
            .flat_map(|&[r, g, b, w]| {
                if w > 0.0 {
                    [r, g, b].map(|c| (c / w).round().clamp(0.0, 255.0) as u8)
                } else {
                    background
                }
            })
            .collect()
    }
}

/// The mosaic, as a picture: its size, and any band of its rows drawn on request, from its
/// tiles, each asked of `tile`, developed, as a band first needs it.
pub struct Mosaic<F: FnMut(usize) -> Result<Image<u8>>> {
    layout: Layout,
    tile: F,
    held: BTreeMap<usize, Image<u8>>,
    background: [u8; 3],
    asked: usize,
}

impl<F: FnMut(usize) -> Result<Image<u8>>> Mosaic<F> {
    /// The mosaic of `layout`'s tiles, each asked of `tile`, developed, as a band needs it,
    /// white where no tile is ([`BACKGROUND`]).
    pub fn new(layout: Layout, tile: F) -> Self {
        Self {
            layout,
            tile,
            held: BTreeMap::new(),
            background: BACKGROUND,
            asked: 0,
        }
    }

    /// It with `background` where no tile is.
    pub fn with_background(mut self, background: [u8; 3]) -> Self {
        self.background = background;
        self
    }

    /// Its width and height, pixels.
    pub fn size(&self) -> (u32, u32) {
        self.layout.size
    }

    /// Where its tiles lie.
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// How many times it has asked for a tile.
    pub fn asked(&self) -> usize {
        self.asked
    }

    /// How many tiles it holds now.
    pub fn held(&self) -> usize {
        self.held.len()
    }

    /// Its rows `rows`, blended, as 8-bit red, green and blue, row by row, the whole width:
    /// `rows` within the mosaic, refused otherwise, as
    /// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind). A tile it holds that
    /// no band below `rows.start` reaches is dropped first; one the band needs and it holds not
    /// is asked for. Cancelled between tiles, by `cancel`.
    pub fn band(&mut self, rows: Range<u32>, cancel: &Cancel) -> Result<Vec<u8>> {
        let (width, height) = self.layout.size;
        if rows.start >= rows.end || rows.end > height {
            return Err(Error::invalid_argument(format!(
                "rows {} to {} of a mosaic {height} high",
                rows.start, rows.end
            )));
        }
        let layout = &self.layout;
        self.held.retain(|&t, _| layout.rows(t).end > rows.start);
        let mut band = Band::new(rows.clone(), width);
        for t in self.layout.over(&rows) {
            if cancel.is_cancelled() {
                return Err(Error::cancelled("the mosaic was cancelled"));
            }
            if !self.held.contains_key(&t) {
                self.asked += 1;
                let image = crate::placement::developed(&mut self.tile, t, self.layout.tile)?;
                self.held.insert(t, image);
            }
            band.add(self.held[&t].view(), self.layout.places[t])?;
        }
        Ok(band.pixels(0..width, self.background))
    }
}

#[cfg(test)]
mod tests {
    //! Tetera's tests of its mosaic (P3.02e, P3.09b′).
    use super::*;

    /// An RGB tile of `w × h`, its pixel (x, y) of `colour(x, y)`.
    fn tile(w: u32, h: u32, colour: impl Fn(u32, u32) -> [u8; 3]) -> Image<u8> {
        Image::from_fn(w, h, 3, |x, y, c| colour(x, y)[c as usize]).unwrap()
    }

    #[test]
    fn feathering_weighs_a_pixel_by_its_distance_to_its_tiles_edge() {
        let size = (10, 6);
        assert_eq!(weight(0.0, 2.0, size), 0.5);
        assert_eq!(weight(9.0, 2.0, size), 0.5);
        assert_eq!(weight(4.5, 2.5, size), 3.0);
        assert_eq!(weight(2.0, 0.0, size), 0.5);
        assert_eq!(weight(-1.0, 2.0, size), 0.0);
        assert_eq!(weight(4.0, 2.0, size), 2.5);
    }

    #[test]
    fn a_bands_tiles_are_those_over_its_rows() {
        let places = [
            PointPx::new(0.0, 0.0),
            PointPx::new(90.0, 0.5),
            PointPx::new(0.0, 72.0),
            PointPx::new(90.0, 72.25),
        ];
        let layout = Layout::new(&places, (100, 80)).unwrap();
        assert_eq!(layout.size, (190, 152));
        assert_eq!(layout.rows(0), 0..80);
        assert_eq!(layout.rows(1), 1..80);
        assert_eq!(layout.rows(3), 73..152);
        assert_eq!(layout.over(&(0..50)), [0, 1]);
        assert_eq!(layout.over(&(60..100)), [0, 1, 2, 3]);
        assert_eq!(layout.over(&(80..153)), [2, 3]);
        // Moved so that the least place lies at 0, by whole pixels.
        let moved = Layout::new(&[PointPx::new(-10.5, 3.25)], (10, 10)).unwrap();
        assert_eq!(moved.places, [PointPx::new(0.5, 0.25)]);
        assert_eq!(moved.size, (10, 10));
        assert!(Layout::new(&[], (10, 10)).is_err());
        assert!(Layout::new(&[PointPx::new(f64::NAN, 0.0)], (10, 10)).is_err());
    }

    #[test]
    fn a_tile_a_hair_under_a_whole_pixel_reaches_no_pixel_past_its_own() {
        let at = 5.0 - 1e-12;
        assert_eq!(reach(at, 10, 100), 5..14);
        assert_eq!(reach(5.0, 10, 100), 5..15);
        assert_eq!(reach(5.5, 10, 100), 6..15);
        // A band takes it without reaching past its last pixel.
        let mut band = Band::new(0..20, 20);
        band.add(tile(10, 10, |_, _| [100; 3]).view(), PointPx::new(at, at))
            .unwrap();
        let pixels = band.pixels(0..20, [0; 3]);
        assert_eq!(pixels[(14 * 20 + 14) * 3], 0);
        assert_eq!(pixels[(13 * 20 + 13) * 3], 100);
    }

    #[test]
    fn a_band_blends_its_tiles_feathered_between_their_pixels() {
        // A ramp: a tile whose red rises 10 a pixel across, placed half a pixel right, shows
        // the value between its two pixels.
        let ramp = tile(10, 4, |x, _| [10 * x as u8, 50, 200]);
        let mut band = Band::new(0..4, 12);
        band.add(ramp.view(), PointPx::new(0.5, 0.0)).unwrap();
        let pixels = band.pixels(0..12, BACKGROUND);
        for x in 1..10 {
            let red = pixels[(12 + x) * 3];
            assert_eq!(red, (10 * x - 5) as u8, "{x}");
        }
        // Left of it and past it, the background.
        assert_eq!(&pixels[..3], &BACKGROUND);
        assert_eq!(&pixels[11 * 3..12 * 3], &BACKGROUND);
        // Two flat tiles side by side overlapping: across the overlap the blend slopes from
        // one to the other, by each one's distance to its own edge.
        let mut band = Band::new(0..10, 30);
        band.add(tile(20, 10, |_, _| [0; 3]).view(), PointPx::new(0.0, 0.0))
            .unwrap();
        band.add(
            tile(20, 10, |_, _| [200; 3]).view(),
            PointPx::new(10.0, 0.0),
        )
        .unwrap();
        let pixels = band.pixels(0..30, BACKGROUND);
        let red = |x: usize| pixels[(5 * 30 + x) * 3];
        assert_eq!(red(5), 0);
        assert_eq!(red(25), 200);
        for x in 10..20 {
            let (a, b) = (
                weight(x as f64, 5.0, (20, 10)),
                weight(x as f64 - 10.0, 5.0, (20, 10)),
            );
            let blended = (200.0 * b / (a + b)).round() as u8;
            assert_eq!(red(x), blended, "{x}");
        }
        assert!(red(11) < red(14) && red(14) < red(18));
    }

    #[test]
    fn a_mosaic_drawn_in_bands_asks_for_each_tile_once_and_holds_a_row_of_them() {
        // Three rows of three tiles, 40 × 30, 36 and 27 apart.
        let places: Vec<PointPx> = (0..9)
            .map(|k| PointPx::new((k % 3) as f64 * 36.0, (k / 3) as f64 * 27.0))
            .collect();
        let layout = Layout::new(&places, (40, 30)).unwrap();
        let mut mosaic = Mosaic::new(layout, |k: usize| Ok(tile(40, 30, |_, _| [k as u8; 3])));
        assert_eq!(mosaic.size(), (112, 84));
        let mut most = 0;
        let cancel = Cancel::new();
        for top in (0..84).step_by(8) {
            let rows = top..(top + 8).min(84);
            let pixels = mosaic.band(rows.clone(), &cancel).unwrap();
            assert_eq!(pixels.len(), rows.len() * 112 * 3);
            most = most.max(mosaic.held());
        }
        assert_eq!(mosaic.asked(), 9);
        assert!(most <= 6, "{most} held at once");
        // A band out of order asks again; one outside the mosaic is refused.
        mosaic.band(0..8, &cancel).unwrap();
        assert_eq!(mosaic.asked(), 12);
        assert!(mosaic.band(80..90, &cancel).is_err());
        assert!(mosaic.band(8..8, &cancel).is_err());
        // A tile of the wrong size, or a failure, is the band's.
        let layout = Layout::new(&places, (40, 30)).unwrap();
        let mut wrong = Mosaic::new(layout, |_| Ok(tile(30, 30, |_, _| [0; 3])));
        assert!(wrong.band(0..8, &cancel).is_err());
        let layout = Layout::new(&places, (40, 30)).unwrap();
        let mut failing = Mosaic::new(layout, |_| Err(Error::internal("no tile")));
        assert!(failing.band(0..8, &cancel).is_err());
        cancel.cancel();
        let layout = Layout::new(&places, (40, 30)).unwrap();
        let mut cancelled = Mosaic::new(layout, |_| Ok(tile(40, 30, |_, _| [0; 3])));
        let said = cancelled.band(0..8, &cancel).unwrap_err();
        assert_eq!(said.kind(), tetera_ext_api::core::ErrorKind::Cancelled);
    }
}
