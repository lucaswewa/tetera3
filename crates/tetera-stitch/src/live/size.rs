//! The drawing's size (microscope's `Layout::preview`): the scale that puts a scan's extent
//! within [`LONGEST`] pixels on its longer side, and never enlarges it; how many times each
//! tile is halved to be kept for a drawing at that scale; and the size a tile is drawn at.
//!
//! **Kept halved, never smaller than drawn:** a tile kept for a drawing at scale s is halved k
//! times, k the most that leaves it no smaller than s × its frame, so that it is between once
//! and twice as large across as it is drawn. As a scan grows, s only shrinks, so a tile kept
//! is only ever halved again, never enlarged; and each has at most four times the pixels it is
//! drawn with, however many sites there are.

use super::LONGEST;
use tetera_ext_api::core::PointPx;

/// The most times a tile is halved: a frame's side is a `u32`.
const MOST_HALVINGS: u32 = 31;

/// Where a scan's tiles lie, together, in its frames' pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    /// The top-left corner of the rectangle that holds them all.
    pub least: PointPx,
    /// Its width and height.
    pub size: (f64, f64),
}

impl Extent {
    /// The extent of tiles of `tile` pixels whose top-left pixels lie at `places`: none if
    /// there are none.
    pub fn of(places: impl IntoIterator<Item = PointPx>, tile: (u32, u32)) -> Option<Self> {
        let mut places = places.into_iter();
        let first = places.next()?;
        let (mut least, mut most) = (first, first);
        for p in places {
            least = PointPx::new(least.x.min(p.x), least.y.min(p.y));
            most = PointPx::new(most.x.max(p.x), most.y.max(p.y));
        }
        let size = (
            most.x - least.x + f64::from(tile.0),
            most.y - least.y + f64::from(tile.1),
        );
        Some(Self { least, size })
    }

    /// The scale it is drawn at, a drawing's pixels to a frame's: 1 while its longer side is
    /// within [`LONGEST`] pixels, and less the larger it is, so that it is drawn within them.
    pub fn scale(&self) -> f64 {
        let longer = self.size.0.max(self.size.1);
        if longer <= f64::from(LONGEST) {
            1.0
        } else {
            f64::from(LONGEST) / longer
        }
    }
}

/// How many times a tile is halved to be kept for a drawing at `scale`: the most that leave
/// it no smaller than it is drawn.
pub fn halvings(scale: f64) -> u32 {
    if scale.is_nan() || scale >= 1.0 {
        return 0;
    }
    let halvings = (1.0 / scale).log2().floor();
    if halvings >= f64::from(MOST_HALVINGS) {
        MOST_HALVINGS
    } else {
        halvings as u32
    }
}

/// The size a frame of `size` pixels is kept at, halved `halvings` times: at least a pixel
/// each way.
pub fn kept(size: (u32, u32), halvings: u32) -> (u32, u32) {
    let halvings = halvings.min(MOST_HALVINGS);
    ((size.0 >> halvings).max(1), (size.1 >> halvings).max(1))
}

/// The size a frame of `size` pixels is drawn at, at `scale`: its pixels at that scale,
/// whole, at least one each way.
pub fn drawn(size: (u32, u32), scale: f64) -> (u32, u32) {
    let side = |n: u32| (f64::from(n) * scale).floor().max(1.0) as u32;
    (side(size.0), side(size.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mosaic::Layout;
    use proptest::prelude::*;

    #[test]
    fn a_small_extent_is_drawn_as_it_is_and_a_large_one_within_the_longest_side() {
        let one = Extent::of([PointPx::new(-40.0, 7.5)], (1_600, 1_200)).unwrap();
        assert_eq!(one.least, PointPx::new(-40.0, 7.5));
        assert_eq!(one.size, (1_600.0, 1_200.0));
        assert_eq!(one.scale(), 0.64);
        let small = Extent::of([PointPx::ORIGIN, PointPx::new(300.0, 0.0)], (640, 480)).unwrap();
        assert_eq!(small.size, (940.0, 480.0));
        assert_eq!(small.scale(), 1.0, "never enlarged");
        // The simulator's 3 × 2 on the defaults, 35 % apart.
        let places =
            (0..6).map(|k| PointPx::new(f64::from(k % 3) * 1_040.0, f64::from(k / 3) * 780.0));
        let grid = Extent::of(places, (1_600, 1_200)).unwrap();
        assert_eq!(grid.size, (3_680.0, 1_980.0));
        assert_eq!(grid.scale(), 1_024.0 / 3_680.0);
        assert!(Extent::of([], (1, 1)).is_none());
    }

    #[test]
    fn a_tile_is_kept_halved_no_smaller_than_it_is_drawn_and_at_most_twice_as_large() {
        assert_eq!(halvings(1.0), 0);
        assert_eq!(halvings(0.64), 0);
        assert_eq!(halvings(0.5), 1);
        assert_eq!(halvings(0.278), 1);
        assert_eq!(halvings(0.25), 2);
        assert_eq!(halvings(0.2499), 2);
        assert_eq!(halvings(1e-300), MOST_HALVINGS);
        assert_eq!(halvings(f64::NAN), 0);
        assert_eq!(kept((1_600, 1_200), 0), (1_600, 1_200));
        assert_eq!(kept((1_600, 1_200), 1), (800, 600));
        assert_eq!(kept((1_600, 1_200), 40), (1, 1));
        assert_eq!(drawn((1_600, 1_200), 0.64), (1_024, 768));
        assert_eq!(drawn((1_600, 1_200), 1e-9), (1, 1));
    }

    proptest! {
        /// However the tiles lie, the drawing's layout is within the longest side, each tile
        /// kept is no smaller than it is drawn and at most twice as large across, and the
        /// frames are never enlarged.
        #[test]
        fn every_drawing_is_within_the_longest_side(
            tile in (1u32..3_000, 1u32..3_000),
            places in prop::collection::vec((-1e6f64..1e6, -1e6f64..1e6), 1..40),
        ) {
            let places: Vec<PointPx> = places.into_iter().map(|(x, y)| PointPx::new(x, y)).collect();
            let extent = Extent::of(places.iter().copied(), tile).unwrap();
            let scale = extent.scale();
            prop_assert!(scale > 0.0 && scale <= 1.0);
            let drawn = drawn(tile, scale);
            let kept = kept(tile, halvings(scale));
            prop_assert!(kept.0 >= drawn.0 && kept.1 >= drawn.1, "{kept:?} {drawn:?}");
            // At most twice its frame's side at the scale: one pixel where that is less.
            let twice = |k: u32, n: u32| k == 1 || f64::from(k) < 2.0 * f64::from(n) * scale;
            prop_assert!(twice(kept.0, tile.0) && twice(kept.1, tile.1), "{kept:?} {drawn:?}");
            let scaled: Vec<PointPx> = places
                .iter()
                .map(|p| PointPx::new((p.x - extent.least.x) * scale, (p.y - extent.least.y) * scale))
                .collect();
            let layout = Layout::new(&scaled, drawn).unwrap();
            prop_assert!(layout.size.0.max(layout.size.1) <= LONGEST, "{:?}", layout.size);
            let within = |n: u32, side: f64| f64::from(n) <= (side * scale).ceil();
            prop_assert!(within(layout.size.0, extent.size.0) && within(layout.size.1, extent.size.1));
        }
    }
}
