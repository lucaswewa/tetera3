//! The deep-zoom pyramid (P4.04, ADR-0052, docs/phases/m4.md): a mosaic written as DZI, its
//! descriptor the artifact `mosaic.dzi` and each tile a part of it,
//! `mosaic_files/<level>/<column>_<row>.jpeg` (P4.11), a band of tile rows at a time, so that
//! its memory is bounded by the mosaic's width. microscope's `dzi.rs` (its ADR-0030 and notes
//! P38 and P39), in parts.
//!
//! - **Its levels** run from 0, a single pixel, to the mosaic itself, each the one above it
//!   halved each way, rounding up ([`Geometry`]): Deep Zoom's own.
//! - **Its tiles** are [`TILE_SIZE`] pixels on a side, sharing [`OVERLAP`] with each neighbour,
//!   so that a viewer drawing them at a zoom between levels shows no seam; JPEG of [`QUALITY`],
//!   in 4:2:0, encoded by `tetera-jpeg`.
//! - **[`Writer`] takes the mosaic's rows as they are drawn,** top to bottom. Each level cuts a
//!   row of tiles once it holds all of its rows, halves its rows in pairs into the level below,
//!   and drops those it needs no more. So each level holds a row of tiles and the rows coming,
//!   never the level, and the pyramid's memory is bounded by the mosaic's width, not its area
//!   (plan R13). [`draw`] draws a [`Mosaic`] into it, a band at a time.
//! - **Its overview,** the largest level no side of which is over [`OVERVIEW_SIDE`] pixels, is
//!   kept whole, and the thumbnail is made from it ([`thumbnail`]).
//! - **The descriptor is written last,** when the writer finishes: a pyramid whose descriptor
//!   is there has all its tiles.

mod writer;

pub use writer::{Pyramid, Writer, draw, halve};

use crate::mosaic::Mosaic;
use std::ops::Range;
use tetera_ext_api::core::{Cancel, Error, Result};
use tetera_imaging::{Image, Resize, fit, resize};
use tetera_jpeg::{Options, Pixels, Subsampling};

/// A stitched image's pyramid: its artifact's name (m4.md).
pub const ARTIFACT: &str = "mosaic.dzi";

/// The media type its descriptor is served as: XML, as the data routes serve `dzi` (P4.11).
pub const MEDIA_TYPE: &str = "application/xml";

/// The tiles' format, as the descriptor names it and their names end.
pub const FORMAT: &str = "jpeg";

/// A tile's side without its overlap, pixels: Deep Zoom's own, so that a tile inside the
/// picture is 256 pixels with its overlap on each side (ADR-0052).
pub const TILE_SIZE: u32 = 254;

/// The pixels a tile shares with each neighbour, along each edge that has one: one, so that a
/// viewer drawing a level between its pixels blends across each tile's edge as within it, and
/// shows no seam (ADR-0052).
pub const OVERLAP: u32 = 1;

/// The tiles' and the overview's JPEG quality: microscope's for its pyramids (ADR-0052).
pub const QUALITY: u8 = 90;

/// The overview's longest side at most, pixels (m4.md).
pub const OVERVIEW_SIDE: u32 = 2048;

/// The thumbnail's longest side at most, pixels: a capture's (P1.24).
pub const THUMBNAIL_SIDE: u32 = 320;

/// The mosaic's rows drawn at once by [`draw`]: its blend holds 16 bytes a pixel of them
/// ([`Band`](crate::mosaic::Band)), so a band of 64 rows of a mosaic 20,000 pixels wide holds
/// 20 MB.
pub const BAND_ROWS: u32 = 64;

/// The folder its tiles are in, beside the descriptor `artifact`: its name without `.dzi`,
/// then `_files`, where a deep-zoom viewer looks for them. `mosaic.dzi`'s is `mosaic_files`.
pub fn folder(artifact: &str) -> String {
    let stem = artifact.strip_suffix(".dzi").unwrap_or(artifact);
    format!("{stem}_files")
}

/// The name of tile (`column`, `row`) of level `level`, as a part in `folder`:
/// `mosaic_files/12/3_4.jpeg`.
pub fn part(folder: &str, level: u32, column: u32, row: u32) -> String {
    format!("{folder}/{level}/{column}_{row}.{FORMAT}")
}

/// A pyramid's shape: its picture's size, and its tiles'.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    /// The picture's width and height at its most detailed level, pixels.
    pub size: (u32, u32),
    /// A tile's side without its overlap, pixels.
    pub tile: u32,
    /// The pixels a tile shares with each neighbour.
    pub overlap: u32,
}

impl Geometry {
    /// The pyramid of a picture of `size`, of tiles [`TILE_SIZE`] on a side sharing
    /// [`OVERLAP`]: refused as [`new`](Self::new) refuses one.
    pub fn of(size: (u32, u32)) -> Result<Self> {
        Self::new(size, TILE_SIZE, OVERLAP)
    }

    /// The pyramid of a picture of `size`, of tiles `tile` on a side sharing `overlap`.
    /// Refused, as [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), for a
    /// picture of no pixels, for tiles of none, and for an overlap of half a tile or more, or
    /// tiles a JPEG can't hold.
    pub fn new(size: (u32, u32), tile: u32, overlap: u32) -> Result<Self> {
        if size.0 == 0 || size.1 == 0 {
            return Err(Error::invalid_argument(format!(
                "a picture of {} × {} pixels has no pyramid",
                size.0, size.1
            )));
        }
        if tile == 0 || overlap.saturating_mul(2) >= tile {
            return Err(Error::invalid_argument(format!(
                "tiles of {tile} pixels sharing {overlap}: a tile is at least one pixel, and \
                 shares less than half of itself"
            )));
        }
        if u64::from(tile) + 2 * u64::from(overlap) > u64::from(tetera_jpeg::MOST_PIXELS) {
            return Err(Error::invalid_argument(format!(
                "tiles of {tile} pixels sharing {overlap} are more than a JPEG holds"
            )));
        }
        Ok(Self {
            size,
            tile,
            overlap,
        })
    }

    /// Its most detailed level: the times its longer side is halved, rounding up, to a pixel.
    pub fn top(&self) -> u32 {
        let longest = self.size.0.max(self.size.1);
        u32::BITS - (longest - 1).leading_zeros()
    }

    /// How many levels it has: from 0 to [`top`](Self::top).
    pub fn levels(&self) -> u32 {
        self.top() + 1
    }

    /// Level `level`'s width and height: the picture's, halved once for each level from the
    /// top, rounding up. Level 0 is a pixel.
    pub fn size_at(&self, level: u32) -> (u32, u32) {
        let halvings = self.top().saturating_sub(level);
        let halved = |n: u32| u64::from(n).div_ceil(1u64 << halvings) as u32;
        (halved(self.size.0), halved(self.size.1))
    }

    /// Level `level`'s tiles: how many columns, and how many rows.
    pub fn tiles_at(&self, level: u32) -> (u32, u32) {
        let (w, h) = self.size_at(level);
        (w.div_ceil(self.tile), h.div_ceil(self.tile))
    }

    /// Its tiles, of every level.
    pub fn count(&self) -> u64 {
        (0..self.levels())
            .map(|level| {
                let (columns, rows) = self.tiles_at(level);
                u64::from(columns) * u64::from(rows)
            })
            .sum()
    }

    /// The pixels of level `level` that tile (`column`, `row`) holds, across and down: its
    /// own, and [`overlap`](Self::overlap) more beyond each edge that has a neighbour, within
    /// the level. As a deep-zoom viewer reads them.
    pub fn bounds(&self, level: u32, column: u32, row: u32) -> (Range<u32>, Range<u32>) {
        let (w, h) = self.size_at(level);
        (self.span(column, w), self.span(row, h))
    }

    /// The pixels tile `index` of a line `length` long holds along it.
    fn span(&self, index: u32, length: u32) -> Range<u32> {
        let (tile, overlap) = (u64::from(self.tile), u64::from(self.overlap));
        let own = u64::from(index) * tile;
        let start = if index == 0 { 0 } else { own - overlap };
        let end = (own + tile + overlap).min(u64::from(length));
        start as u32..end as u32
    }

    /// The largest level no side of which is over `side` pixels: the overview's, for
    /// [`OVERVIEW_SIDE`]. The top, for a picture that small.
    pub fn fitting(&self, side: u32) -> u32 {
        (0..self.levels())
            .rev()
            .find(|&level| {
                let (w, h) = self.size_at(level);
                w <= side && h <= side
            })
            .unwrap_or(0)
    }

    /// Its descriptor, Deep Zoom's XML: its tiles' format, overlap and size, and the
    /// picture's size.
    pub fn descriptor(&self) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <Image xmlns=\"http://schemas.microsoft.com/deepzoom/2008\" Format=\"{FORMAT}\" \
             Overlap=\"{}\" TileSize=\"{}\">\n  <Size Width=\"{}\" Height=\"{}\"/>\n</Image>\n",
            self.overlap, self.tile, self.size.0, self.size.1
        )
    }
}

/// `image`, RGB, as a JPEG of `quality` in 4:2:0: as the tiles are encoded. Refused for an
/// image not of RGB.
pub fn jpeg(image: &Image<u8>, quality: u8) -> Result<Vec<u8>> {
    if image.channels() != 3 {
        return Err(Error::invalid_argument(format!(
            "a picture of {} channels to encode, not RGB",
            image.channels()
        )));
    }
    let pixels = Pixels::rgb(
        image.samples(),
        image.width(),
        image.height(),
        image.stride(),
    )?;
    tetera_jpeg::encode(pixels, Options::new(quality, Subsampling::S420)?)
}

/// `overview` shrunk to at most [`THUMBNAIL_SIDE`] pixels on its longer side, its shape kept:
/// as it is, if it is that small already.
pub fn thumbnail(overview: &Image<u8>) -> Result<Image<u8>> {
    let size = (overview.width(), overview.height());
    let to = fit(size, (THUMBNAIL_SIDE, THUMBNAIL_SIDE), 1.0);
    if to == size || to.0 > size.0 || to.1 > size.1 {
        return Ok(overview.clone());
    }
    resize(overview.view(), &Resize::new(size.0, size.1, to.0, to.1)?)
}

/// The pyramid of `mosaic`, drawn a band of [`BAND_ROWS`] at a time, its tiles each given to
/// `tile` by its part's name in [`folder`]`(`[`ARTIFACT`]`)` with its JPEG, as they are made:
/// what [`Writer::finish`] gives. Cancelled by `cancel`, and told to `told` as [`draw`] tells.
pub fn write<F, S>(
    mosaic: &mut Mosaic<F>,
    tile: S,
    cancel: &Cancel,
    told: impl FnMut(u32, u32),
) -> Result<Pyramid>
where
    F: FnMut(usize) -> Result<Image<u8>>,
    S: FnMut(&str, &[u8]) -> Result<()>,
{
    let geometry = Geometry::of(mosaic.size())?;
    let mut writer = Writer::new(geometry, &folder(ARTIFACT), QUALITY, tile)?;
    draw(mosaic, &mut writer, BAND_ROWS, cancel, told)?;
    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_halve_to_a_pixel_rounding_up() {
        let g = Geometry::of((1000, 600)).unwrap();
        assert_eq!(g.top(), 10);
        assert_eq!(g.levels(), 11);
        assert_eq!(g.size_at(10), (1000, 600));
        assert_eq!(g.size_at(9), (500, 300));
        assert_eq!(g.size_at(8), (250, 150));
        assert_eq!(g.size_at(7), (125, 75));
        assert_eq!(g.size_at(6), (63, 38));
        assert_eq!(g.size_at(1), (2, 2));
        assert_eq!(g.size_at(0), (1, 1));
        for (size, top) in [
            ((1, 1), 0),
            ((2, 1), 1),
            ((3, 3), 2),
            ((256, 9), 8),
            ((9, 257), 9),
        ] {
            assert_eq!(Geometry::of(size).unwrap().top(), top, "{size:?}");
        }
        let widest = Geometry::of((u32::MAX, 1)).unwrap();
        assert_eq!((widest.top(), widest.size_at(0)), (32, (1, 1)));
    }

    #[test]
    fn tiles_share_their_overlap_with_each_neighbour_alone() {
        let g = Geometry::of((600, 300)).unwrap();
        assert_eq!(g.tiles_at(g.top()), (3, 2));
        assert_eq!(g.bounds(g.top(), 0, 0), (0..255, 0..255));
        assert_eq!(g.bounds(g.top(), 1, 0), (253..509, 0..255));
        assert_eq!(g.bounds(g.top(), 2, 1), (507..600, 253..300));
        assert_eq!(g.tiles_at(0), (1, 1));
        assert_eq!(g.bounds(0, 0, 0), (0..1, 0..1));
        let none = Geometry::new((512, 512), 256, 0).unwrap();
        assert_eq!(none.bounds(9, 1, 1), (256..512, 256..512));
        assert_eq!(none.count(), 4 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1);
    }

    #[test]
    fn a_picture_of_no_pixels_or_tiles_that_cant_be_are_refused() {
        assert!(Geometry::of((0, 5)).is_err());
        assert!(Geometry::of((5, 0)).is_err());
        assert!(Geometry::new((5, 5), 0, 0).is_err());
        assert!(Geometry::new((5, 5), 4, 2).is_err());
        assert!(Geometry::new((5, 5), 65_500, 1).is_err());
        assert!(Geometry::new((5, 5), 5, 2).is_ok());
    }

    #[test]
    fn the_overview_is_the_largest_level_that_fits() {
        let g = Geometry::of((5000, 3000)).unwrap();
        assert_eq!(g.size_at(g.fitting(OVERVIEW_SIDE)), (1250, 750));
        let small = Geometry::of((300, 200)).unwrap();
        assert_eq!(small.fitting(OVERVIEW_SIDE), small.top());
        let exact = Geometry::of((2048, 10)).unwrap();
        assert_eq!(exact.size_at(exact.fitting(OVERVIEW_SIDE)), (2048, 10));
    }

    #[test]
    fn its_tiles_are_beside_the_descriptor_as_a_viewer_looks_for_them() {
        assert_eq!(folder(ARTIFACT), "mosaic_files");
        assert_eq!(
            part(&folder(ARTIFACT), 12, 3, 4),
            "mosaic_files/12/3_4.jpeg"
        );
        let descriptor = Geometry::of((1000, 600)).unwrap().descriptor();
        assert!(
            descriptor.contains("Format=\"jpeg\" Overlap=\"1\" TileSize=\"254\""),
            "{descriptor}"
        );
        assert!(descriptor.contains("<Size Width=\"1000\" Height=\"600\"/>"));
    }

    #[test]
    fn a_thumbnail_keeps_its_shape_and_a_small_picture_is_its_own() {
        let big = Image::filled(1000, 500, 3, 7u8).unwrap();
        let small = thumbnail(&big).unwrap();
        assert_eq!((small.width(), small.height()), (320, 160));
        let tiny = Image::filled(40, 30, 3, 7u8).unwrap();
        assert_eq!(thumbnail(&tiny).unwrap(), tiny);
        assert!(jpeg(&Image::filled(4, 4, 1, 0u8).unwrap(), QUALITY).is_err());
    }
}
