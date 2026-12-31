//! A pair's shift (ADR-0049, decisions 8 to 10): P3.01's registration on the overlap the stage
//! gives, then once more on the overlap that found (microscope's), and how sure that is.
//!
//! 1. **Where the stage puts them:** each tile cut to the part the other shows, at the whole
//!    pixels nearest the expected shift. P3.01's registration,
//!    [`register_images`](tetera_imaging::register::register_images), takes the middle
//!    square of what it is given, binned to its size at its defaults, a quarter of it its
//!    range: of a long strip, its middle alone. So the overlap is cut along its long side into
//!    **pieces as long as it is wide** ([`pieces`]), together covering it, and registered a
//!    piece at a time, the middle first and the others outward only while none is sure: the
//!    first that is sure gives the shift, or the surest, unsure, if none is. A strip with glass
//!    in its middle and tissue at an end is found by its end.
//! 2. **Where that found them:** each cut again at the whole pixels the first found, the same
//!    piece of the overlap there, and registered again, for what is left: the shift is the two
//!    together, and how sure it is, the second's
//!    [`Shift::ratio`](tetera_imaging::register::Shift::ratio). So the fraction is found on
//!    what the two tiles truly share.
//!
//! An overlap narrower than [`SMALLEST`] pixels, where the stage puts the pair or where the
//! first registration found it, gives no shift; nor does a registration that fails.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::core::{Rect, VectorPx};
use tetera_imaging::ImageRef;
use tetera_imaging::register::{self, Shift, register_images};

/// The narrowest overlap a shift is measured on, pixels, either way (microscope's).
pub const SMALLEST: u32 = 32;

/// How each pair's shift is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// How each registration is made: P3.01's defaults, a square of 256, binned to.
    pub registration: register::Options,
    /// The narrowest overlap a shift is measured on, pixels.
    pub smallest: u32,
}

impl Default for Options {
    /// P3.01's registration at its defaults, on overlaps of [`SMALLEST`] pixels or more.
    fn default() -> Self {
        Self {
            registration: register::Options::default(),
            smallest: SMALLEST,
        }
    }
}

/// A pair's shift, as measured.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Measured {
    /// Where the second tile's top-left pixel lies from the first's, pixels.
    pub shift: VectorPx,
    /// How sure it is: the second registration's ratio of its peak to the rest (P3.01's).
    pub ratio: f64,
    /// The second registration's peak, from 0 to 1.
    pub peak: f64,
}

impl Measured {
    /// Whether it is sure: its ratio at least P3.01's [`SURE`](register::SURE).
    pub fn is_sure(&self) -> bool {
        self.ratio >= register::SURE
    }

    /// How much the solve weighs it: 1 − 1 / its ratio, a half at P3.01's sure limit and
    /// nearer 1 the surer it is, as Tetera's confidence ran from 0 to 1. Bounded, so that no
    /// pair outweighs the rest of a tile's however sure it is: a wrong pair is outvoted by
    /// its tiles' others.
    pub fn weight(&self) -> f64 {
        if self.ratio > 1.0 {
            1.0 - 1.0 / self.ratio
        } else {
            0.0
        }
    }
}

/// The shift of `second` from `first`, two tiles developed alike, the second's top-left pixel
/// expected `expected` from the first's: none if their overlap is too narrow, there or where
/// the first registration found it, or no registration could be made.
pub fn shift(
    first: ImageRef<'_, u8>,
    second: ImageRef<'_, u8>,
    expected: VectorPx,
    options: &Options,
) -> Option<Measured> {
    let sizes = [first, second].map(|t| (t.width(), t.height()));
    // The first's part `a`, registered against the second's, `by` from it.
    let registered = |a: Rect, by: [i64; 2]| -> Option<Shift> {
        let b = moved(a, by)?;
        let (a, b) = (first.crop(a).ok()?, second.crop(b).ok()?);
        register_images(a, b, &options.registration).ok()
    };
    let stage = whole([expected.x, expected.y])?;
    let strip = overlap(sizes, stage, options.smallest)?;
    let mut found: Option<(Shift, Rect)> = None;
    for piece in pieces(strip) {
        let Some(shift) = registered(piece, stage) else {
            continue;
        };
        if found.is_none_or(|(best, _)| shift.ratio > best.ratio) {
            found = Some((shift, piece));
        }
        if shift.is_sure() {
            break;
        }
    }
    let (first_pass, piece) = found?;
    let by = whole([
        stage[0] as f64 - first_pass.x,
        stage[1] as f64 - first_pass.y,
    ])?;
    // The same piece of the overlap where the first found the pair.
    let there = within(
        piece,
        overlap(sizes, by, options.smallest)?,
        options.smallest,
    )?;
    let left = registered(there, by)?;
    Some(Measured {
        shift: VectorPx::new(by[0] as f64 - left.x, by[1] as f64 - left.y),
        ratio: left.ratio,
        peak: left.peak,
    })
}

/// `v`'s whole pixels, nearest: none if it isn't a number a tile could be at.
fn whole(v: [f64; 2]) -> Option<[i64; 2]> {
    let far = f64::from(u32::MAX);
    (v.iter().all(|c| c.is_finite() && c.abs() < far)).then(|| v.map(|c| c.round() as i64))
}

/// The part of the first of two tiles of `sizes` that the second shows too, the second's
/// top-left pixel `by` whole pixels from the first's: the first's pixel `p` is the second's
/// `p − by`. None if narrower than `smallest` either way.
fn overlap(sizes: [(u32, u32); 2], by: [i64; 2], smallest: u32) -> Option<Rect> {
    // Along an axis: where the first's part starts, and how long it is.
    let along = |a: u32, b: u32, by: i64| -> Option<(u32, u32)> {
        let from = by.max(0);
        let to = i64::from(a).min(by + i64::from(b));
        let n = to - from;
        (n >= i64::from(smallest.max(1))).then_some((from as u32, n as u32))
    };
    let [(aw, ah), (bw, bh)] = sizes;
    let (x, w) = along(aw, bw, by[0])?;
    let (y, h) = along(ah, bh, by[1])?;
    Some(Rect::new(x, y, w, h))
}

/// The second tile's part that shows the first's `a`, the second `by` from the first: none if
/// it would start before the second's first pixel.
fn moved(a: Rect, by: [i64; 2]) -> Option<Rect> {
    let x = u32::try_from(i64::from(a.x) - by[0]).ok()?;
    let y = u32::try_from(i64::from(a.y) - by[1]).ok()?;
    Some(Rect::new(x, y, a.width, a.height))
}

/// `piece`, a part of one overlap, as it lies within `overlap`, another: none if narrower than
/// `smallest` either way.
fn within(piece: Rect, overlap: Rect, smallest: u32) -> Option<Rect> {
    let x = piece.x.max(overlap.x);
    let y = piece.y.max(overlap.y);
    let right = (piece.x + piece.width).min(overlap.x + overlap.width);
    let bottom = (piece.y + piece.height).min(overlap.y + overlap.height);
    let least = smallest.max(1);
    (right >= x + least && bottom >= y + least).then(|| Rect::new(x, y, right - x, bottom - y))
}

/// `overlap` cut along its long side into pieces as long as its short side, as few as cover
/// it, evenly spread from one end to the other, overlapping where they must: the middle first,
/// then outward. A square overlap is its one piece.
pub fn pieces(overlap: Rect) -> Vec<Rect> {
    let across = overlap.width >= overlap.height;
    let (long, short) = if across {
        (overlap.width, overlap.height)
    } else {
        (overlap.height, overlap.width)
    };
    let n = long.div_ceil(short.max(1)).max(1);
    let start = |k: u32| {
        if n == 1 {
            0
        } else {
            (u64::from(long - short) * u64::from(k) / u64::from(n - 1)) as u32
        }
    };
    let middle = f64::from(n - 1) / 2.0;
    let mut order: Vec<u32> = (0..n).collect();
    order.sort_by(|&a, &b| {
        (f64::from(a) - middle)
            .abs()
            .total_cmp(&(f64::from(b) - middle).abs())
            .then(a.cmp(&b))
    });
    (order.into_iter())
        .map(|k| {
            if across {
                Rect::new(overlap.x + start(k), overlap.y, short, short)
            } else {
                Rect::new(overlap.x, overlap.y + start(k), short, short)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overlap_is_where_the_second_shows_the_first() {
        let sizes = [(100, 80), (100, 80)];
        // The second 60 right and 5 up: the first's right 40 columns, the second's left.
        let a = overlap(sizes, [60, -5], 32).unwrap();
        assert_eq!(a, Rect::new(60, 0, 40, 75));
        assert_eq!(moved(a, [60, -5]), Some(Rect::new(0, 5, 40, 75)));
        // Left of it and below.
        let a = overlap(sizes, [-50, 10], 32).unwrap();
        assert_eq!(a, Rect::new(0, 10, 50, 70));
        assert_eq!(moved(a, [-50, 10]), Some(Rect::new(50, 0, 50, 70)));
        // Narrower than the least, either way, or apart.
        assert!(overlap(sizes, [69, 0], 32).is_none());
        assert!(overlap(sizes, [68, 0], 32).is_some());
        assert!(overlap(sizes, [0, 49], 32).is_none());
        assert!(overlap(sizes, [200, 0], 32).is_none());
        // Tiles of two sizes.
        let a = overlap([(100, 80), (50, 40)], [70, 20], 8).unwrap();
        assert_eq!(a, Rect::new(70, 20, 30, 40));
        assert_eq!(moved(a, [70, 20]), Some(Rect::new(0, 0, 30, 40)));
        assert_eq!(moved(Rect::new(10, 10, 5, 5), [20, 0]), None);
        assert!(whole([f64::NAN, 0.0]).is_none() && whole([1e12, 0.0]).is_none());
        assert_eq!(whole([2.5, -2.5]), Some([3, -3]));
    }

    #[test]
    fn a_long_overlap_is_cut_into_square_pieces_the_middle_first() {
        // 560 across and 1,200 down, as the simulator's tiles overlap side by side: three
        // pieces of 560, 320 apart, the middle first.
        let strip = Rect::new(1_040, 0, 560, 1_200);
        assert_eq!(
            pieces(strip),
            [
                Rect::new(1_040, 320, 560, 560),
                Rect::new(1_040, 0, 560, 560),
                Rect::new(1_040, 640, 560, 560),
            ]
        );
        // One above the other: 1,600 across and 420 down, four of 420, the two middle first.
        let starts: Vec<u32> = pieces(Rect::new(0, 780, 1_600, 420))
            .iter()
            .map(|p| p.x)
            .collect();
        assert_eq!(starts, [393, 786, 0, 1_180]);
        // A square is its one piece; a little longer, two that overlap.
        let square = Rect::new(5, 5, 64, 64);
        assert_eq!(pieces(square), [square]);
        assert_eq!(
            pieces(Rect::new(0, 0, 80, 64)),
            [Rect::new(0, 0, 64, 64), Rect::new(16, 0, 64, 64)]
        );
        // Found again, a piece is cut to where the overlap now is.
        let piece = Rect::new(1_040, 640, 560, 560);
        let there = within(piece, Rect::new(1_043, 0, 557, 1_196), 32);
        assert_eq!(there, Some(Rect::new(1_043, 640, 557, 556)));
        assert_eq!(within(piece, Rect::new(0, 0, 1_000, 1_200), 32), None);
    }
}
