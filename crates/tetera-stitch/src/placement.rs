//! Where each tile is expected, which tiles are neighbours, and a scan's tiles placed (ADR-0049,
//! decisions 5 to 7 and 17).
//!
//! **Expected:** a tile whose stage stood at s lies at −M⁻¹ · s ([`expected`]), M the scan's
//! `camera_to_stage`, P3.02's matrix: the stage's move that moves the image's content by a
//! pixel (ADR-0041). A move v moves the content by M⁻¹ · v, so the frame moves over the slide
//! the other way. The mosaic lies along the camera's own axes: the camera's turn is taken out
//! of where the tiles go, and no tile is turned.
//!
//! **Neighbours** ([`pairs`]): tiles whose expected fields overlap, and along one axis by at
//! least half the smaller tile's side: side by side, or one above the other. Corner-only
//! neighbours aren't (Tetera's).
//!
//! **Placed** ([`place`]): each pair's shift measured ([`correlation::shift`]), each tile read
//! once, in the order of the pairs, and dropped after its last pair (microscope's
//! `place_with`); then the solve ([`solve::solve`]).

use crate::correlation::{self, Measured};
use crate::solve::{self, Placed};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use tetera_ext_api::core::geometry::{Micrometres, Pixels};
use tetera_ext_api::core::{Affine2, Cancel, Error, PointPx, PointUm, Result, VectorUm};
use tetera_imaging::Image;

/// Where the stage puts a tile, and its size, in the mosaic's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Frame {
    /// Where its top-left pixel's corner is expected.
    pub expected: PointPx,
    /// Its width and height, pixels.
    pub size: (u32, u32),
}

/// Two neighbouring tiles, by their numbers: `first` before `second`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct Pair {
    /// The first tile's number.
    pub first: usize,
    /// The second tile's number.
    pub second: usize,
}

/// Where a tile taken with the stage at `stage` is expected, its top-left pixel in the
/// mosaic's pixels: −M⁻¹ · `stage`, M the linear part of `camera_to_stage`, a scan's. Its
/// offset is not read: places are relative. Refused, as
/// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), for a matrix that can't be
/// inverted.
pub fn expected(camera_to_stage: &Affine2<Pixels, Micrometres>, stage: PointUm) -> Result<PointPx> {
    let m = camera_to_stage;
    let linear = Affine2::<Pixels, Micrometres>::new(m.xx, m.xy, 0.0, m.yx, m.yy, 0.0);
    let inverse = linear.inverse().ok_or_else(|| {
        Error::invalid_argument(format!(
            "a camera–stage mapping of [[{}, {}], [{}, {}]] µm a pixel can't be undone, so no \
             tile can be placed by it",
            m.xx, m.xy, m.yx, m.yy
        ))
    })?;
    let moved = inverse.apply_vector(VectorUm::new(stage.x, stage.y));
    Ok(PointPx::new(-moved.x, -moved.y))
}

/// The pairs of `frames` that are neighbours: their fields overlap, and along one axis by at
/// least half the smaller tile's side. Each pair once, `first` before `second`, in order.
pub fn pairs(frames: &[Frame]) -> Vec<Pair> {
    let mut pairs = Vec::new();
    for (first, a) in frames.iter().enumerate() {
        for (second, b) in frames.iter().enumerate().skip(first + 1) {
            let along = |from: f64, n: u32, bfrom: f64, bn: u32| {
                let overlap = (from + f64::from(n)).min(bfrom + f64::from(bn)) - from.max(bfrom);
                let side = f64::from(n.min(bn));
                (overlap > 0.0, overlap >= side / 2.0)
            };
            let (x, x_side) = along(a.expected.x, a.size.0, b.expected.x, b.size.0);
            let (y, y_side) = along(a.expected.y, a.size.1, b.expected.y, b.size.1);
            if x && y && (x_side || y_side) {
                pairs.push(Pair { first, second });
            }
        }
    }
    pairs
}

/// How a scan's tiles are placed: each pair's shift, then the solve.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Options {
    /// How each pair's shift is measured.
    pub correlation: correlation::Options,
    /// How the shifts are solved.
    pub solve: solve::Options,
}

/// Each pair of `frames`' neighbours, and its shift: none where none could be measured. Each
/// tile is asked of `tile`, developed, once, in the order of the pairs, and dropped after its
/// last pair; a tile with no pair is never asked for. Cancelled between pairs, by `cancel`.
pub fn shifts(
    frames: &[Frame],
    mut tile: impl FnMut(usize) -> Result<Image<u8>>,
    options: &correlation::Options,
    cancel: &Cancel,
) -> Result<Vec<(Pair, Option<Measured>)>> {
    let pairs = pairs(frames);
    let mut last = vec![None; frames.len()];
    for (k, pair) in pairs.iter().enumerate() {
        last[pair.first] = Some(k);
        last[pair.second] = Some(k);
    }
    let mut held: HashMap<usize, Image<u8>> = HashMap::new();
    let mut found = Vec::with_capacity(pairs.len());
    for (k, &pair) in pairs.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(Error::cancelled("the placement was cancelled"));
        }
        for t in [pair.first, pair.second] {
            if let Entry::Vacant(place) = held.entry(t) {
                place.insert(developed(&mut tile, t, frames[t].size)?);
            }
        }
        let (a, b) = (&frames[pair.first], &frames[pair.second]);
        let shift = correlation::shift(
            held[&pair.first].view(),
            held[&pair.second].view(),
            b.expected - a.expected,
            options,
        );
        found.push((pair, shift));
        for t in [pair.first, pair.second] {
            if last[t] == Some(k) {
                held.remove(&t);
            }
        }
    }
    Ok(found)
}

/// Tile `t`, asked of `tile`: refused if it isn't `size` pixels of RGB.
pub(crate) fn developed(
    tile: &mut impl FnMut(usize) -> Result<Image<u8>>,
    t: usize,
    size: (u32, u32),
) -> Result<Image<u8>> {
    let image = tile(t)?;
    let (w, h) = size;
    if (image.width(), image.height(), image.channels()) != (w, h, 3) {
        return Err(Error::internal(format!(
            "tile {t} was developed as {} × {} of {} channels, not {w} × {h} RGB",
            image.width(),
            image.height(),
            image.channels()
        )));
    }
    Ok(image)
}

/// Where each of `frames` lies: each pair's shift ([`shifts`], on the tiles `tile` gives),
/// then the solve. Cancelled between pairs, by `cancel`.
pub fn place(
    frames: &[Frame],
    tile: impl FnMut(usize) -> Result<Image<u8>>,
    options: &Options,
    cancel: &Cancel,
) -> Result<Placed> {
    let found = shifts(frames, tile, &options.correlation, cancel)?;
    let expected: Vec<PointPx> = frames.iter().map(|f| f.expected).collect();
    Ok(solve::solve(&expected, &found, &options.solve))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(x: f64, y: f64) -> Frame {
        Frame {
            expected: PointPx::new(x, y),
            size: (100, 80),
        }
    }

    #[test]
    fn the_pairs_are_neighbours_along_a_side() {
        // 3 × 3 tiles of 100 × 80, overlapping by 10 %, each a little off: Tetera's.
        let frames: Vec<Frame> = (0..9)
            .map(|k| {
                frame(
                    (k % 3) as f64 * 90.0 + (k % 2) as f64,
                    (k / 3) as f64 * 72.0 - (k % 4) as f64,
                )
            })
            .collect();
        let found: Vec<(usize, usize)> = pairs(&frames)
            .into_iter()
            .map(|p| (p.first, p.second))
            .collect();
        let across = [(0, 1), (1, 2), (3, 4), (4, 5), (6, 7), (7, 8)];
        let down = [(0, 3), (1, 4), (2, 5), (3, 6), (4, 7), (5, 8)];
        let mut expected: Vec<(usize, usize)> = across.into_iter().chain(down).collect();
        expected.sort();
        assert_eq!(found, expected);

        let is_pair = |a: Frame, b: Frame| !pairs(&[a, b]).is_empty();
        // Only at a corner.
        assert!(!is_pair(frame(0.0, 0.0), frame(90.0, 72.0)));
        // Along a side, by half the tile and by less.
        assert!(is_pair(frame(0.0, 0.0), frame(90.0, 40.0)));
        assert!(!is_pair(frame(0.0, 0.0), frame(90.0, 40.5)));
        assert!(is_pair(frame(0.0, 0.0), frame(50.0, 75.0)));
        assert!(!is_pair(frame(0.0, 0.0), frame(50.5, 75.0)));
        // Touching, without overlapping; and far apart.
        assert!(!is_pair(frame(0.0, 0.0), frame(100.0, 0.0)));
        assert!(!is_pair(frame(0.0, 0.0), frame(0.0, 80.0)));
        assert!(!is_pair(frame(0.0, 0.0), frame(500.0, 0.0)));
        // Tiles of two sizes: half of the smaller.
        let small = Frame {
            expected: PointPx::new(90.0, 20.0),
            size: (50, 40),
        };
        assert!(is_pair(frame(0.0, 0.0), small));
    }

    #[test]
    fn a_tile_is_expected_back_through_the_mapping_so_a_turned_camera_steps_along_its_own_axes() {
        // Upright, 0.25 µm a pixel: a move of the stage 25 µm right moves the content 100
        // pixels left, the matrix's sense (ADR-0041), so the tile lies 100 pixels right.
        let upright = Affine2::new(-0.25, 0.0, 0.0, 0.0, -0.25, 0.0);
        let at = expected(&upright, PointUm::new(25.0, -5.0)).unwrap();
        assert!(
            (at.x - 100.0).abs() < 1e-9 && (at.y + 20.0).abs() < 1e-9,
            "{at:?}"
        );
        // Turned a quarter on its mount: the stage's x runs down the image. A step the
        // mapping makes along the image's x, M · (−100, 0), lands 100 pixels right.
        let turned = Affine2::new(0.0, 0.25, 7.0, -0.25, 0.0, -3.0);
        let step = turned.apply_vector(tetera_ext_api::core::VectorPx::new(-100.0, 0.0));
        let at = expected(&turned, PointUm::new(step.x, step.y)).unwrap();
        assert!((at.x - 100.0).abs() < 1e-9 && at.y.abs() < 1e-9, "{at:?}");
        // A matrix that can't be undone places nothing.
        let flat = Affine2::new(0.25, 0.5, 0.0, 0.5, 1.0, 0.0);
        let refused = expected(&flat, PointUm::new(1.0, 1.0)).unwrap_err();
        assert!(refused.to_string().contains("can't be undone"), "{refused}");
    }
}
