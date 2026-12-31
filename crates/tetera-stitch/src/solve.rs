//! The solve (ADR-0049, decisions 11 to 14): where each tile lies, from every pair's shift.
//! Tetera's (its P3.02c′), on P3.01's measure of how sure a shift is.
//!
//! - **Each used pair** asks that the second tile's place, less the first's, be its shift,
//!   weighted by how sure it is ([`Measured::weight`]: 1 − 1 / its ratio, a half at the sure
//!   limit, toward 1). The places that miss least, squared and weighted, are found by
//!   conjugate gradients (Hestenes and Stiefel, 1952), across and down apart. A pair is used
//!   if it is sure; it is unsure otherwise, or with no shift.
//! - **Tiles tied together by used pairs form a group.** The shifts can't say where a whole
//!   group lies, so each lies where the stage puts its tiles, on average. A tile with no used
//!   pair stays where the stage put it.
//! - **A pair that misses by more than [`Options::huber`]** has its weight cut, for a few
//!   rounds (Huber, 1964; Holland and Welsch, 1977). Then, while a used pair misses by more
//!   than [`Options::drop_over`], the one that misses most is **missed,** and the solve runs
//!   again (Preibisch, Saalfeld and Tomancak, 2009).

use crate::correlation::Measured;
use crate::placement::Pair;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::core::PointPx;

/// How the shifts are solved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// A pair that misses by more than this, pixels, has its weight cut by this over its
    /// miss (Huber, 1964).
    pub huber: f64,
    /// How many times the weights are cut and the places found again.
    pub huber_rounds: usize,
    /// While a used pair misses by more than this, pixels, the one that misses most is
    /// dropped, and the solve runs again.
    pub drop_over: f64,
}

impl Default for Options {
    /// Tetera's: Huber's weights past half a pixel, five rounds, and a pair dropped past a
    /// pixel and a half.
    fn default() -> Self {
        Self {
            huber: 0.5,
            huber_rounds: 5,
            drop_over: 1.5,
        }
    }
}

/// What became of a pair.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Fate {
    /// Used: the places found miss its shift by `miss` pixels.
    Used {
        /// How far its shift is from the difference of the two places, pixels.
        miss: f64,
    },
    /// Left out before the solve: it has no shift, or one not sure.
    Unsure,
    /// Dropped, as the places missed its shift by `miss` pixels, more than
    /// [`Options::drop_over`], and by most.
    Missed {
        /// How far its shift was from the difference of the two places, pixels.
        miss: f64,
    },
}

/// A pair, its shift, and what the solve made of it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Tie {
    /// The two tiles.
    pub pair: Pair,
    /// Its shift, if one was measured.
    pub shift: Option<Measured>,
    /// What became of it.
    pub fate: Fate,
}

/// Where each tile lies, and what became of each pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Placed {
    /// Each tile's place: where its top-left pixel lies, in the mosaic's pixels, in the
    /// tiles' order.
    pub places: Vec<PointPx>,
    /// Each pair, in the order given.
    pub ties: Vec<Tie>,
}

/// Where each tile lies, each expected at `expected`, from `shifts`, each pair's shift as
/// [`placement::shifts`](crate::placement::shifts) gives them. The pairs are of the tiles.
pub fn solve(
    expected: &[PointPx],
    shifts: &[(Pair, Option<Measured>)],
    options: &Options,
) -> Placed {
    let expected: Vec<[f64; 2]> = expected.iter().map(|p| [p.x, p.y]).collect();
    let mut ties: Vec<Tie> = (shifts.iter())
        .map(|&(pair, shift)| Tie {
            pair,
            shift,
            fate: match shift {
                Some(s) if s.is_sure() => Fate::Used { miss: 0.0 },
                _ => Fate::Unsure,
            },
        })
        .collect();
    loop {
        let used: Vec<Used> = (ties.iter())
            .filter(|t| matches!(t.fate, Fate::Used { .. }))
            .filter_map(|t| {
                t.shift
                    .map(|s| (t.pair, [s.shift.x, s.shift.y], s.weight()))
            })
            .collect();
        let mut weights: Vec<f64> = used.iter().map(|&(_, _, sure)| sure).collect();
        let mut places = fit(&expected, &used, &weights);
        for _ in 0..options.huber_rounds {
            for (w, &(pair, shift, sure)) in weights.iter_mut().zip(&used) {
                let miss = miss(&places, pair, shift);
                *w = sure
                    * if miss > options.huber {
                        options.huber / miss
                    } else {
                        1.0
                    };
            }
            places = fit(&expected, &used, &weights);
        }
        // The pair that misses most, if by too much, is dropped; then all again.
        let mut worst: Option<(usize, f64)> = None;
        for (k, tie) in ties.iter_mut().enumerate() {
            if let (Fate::Used { .. }, Some(shift)) = (tie.fate, tie.shift) {
                let miss = miss(&places, tie.pair, [shift.shift.x, shift.shift.y]);
                tie.fate = Fate::Used { miss };
                if worst.is_none_or(|(_, most)| miss > most) {
                    worst = Some((k, miss));
                }
            }
        }
        match worst {
            Some((k, miss)) if miss > options.drop_over => ties[k].fate = Fate::Missed { miss },
            _ => {
                let places = places.iter().map(|p| PointPx::new(p[0], p[1])).collect();
                return Placed { places, ties };
            }
        }
    }
}

/// How far `shift` is from the difference between `pair`'s two `places`, pixels.
fn miss(places: &[[f64; 2]], pair: Pair, shift: [f64; 2]) -> f64 {
    let (a, b) = (places[pair.first], places[pair.second]);
    (b[0] - a[0] - shift[0]).hypot(b[1] - a[1] - shift[1])
}

/// A used pair: its tiles, its shift, and how sure it is.
type Used = (Pair, [f64; 2], f64);

/// The places that best fit `used`, each pair weighted by `weights`, with each group of tiles
/// tied together placed where the stage puts it on average.
fn fit(expected: &[[f64; 2]], used: &[Used], weights: &[f64]) -> Vec<[f64; 2]> {
    let n = expected.len();
    let kept: Vec<(Pair, [f64; 2], f64)> = (used.iter().zip(weights.iter().copied()))
        .filter(|&(_, w)| w > 0.0)
        .map(|(&(pair, shift, _), w)| (pair, shift, w))
        .collect();
    let ties: Vec<(usize, usize, f64)> = (kept.iter())
        .map(|&(pair, _, w)| (pair.first, pair.second, w))
        .collect();
    let groups = groups(n, &ties);
    let along = |axis: usize| -> Vec<f64> {
        // Each pair adds its weighted shift to its second tile, and takes it from its first.
        let mut wanted = vec![0.0; n];
        for &(pair, shift, w) in &kept {
            wanted[pair.second] += w * shift[axis];
            wanted[pair.first] -= w * shift[axis];
        }
        let found = conjugate_gradients(&ties, &wanted);
        // Each group, moved so that on average it lies where the stage says.
        let mut sums = vec![(0.0, 0.0, 0usize); n];
        for ((&g, stage), here) in groups.iter().zip(expected).zip(&found) {
            sums[g].0 += stage[axis];
            sums[g].1 += here;
            sums[g].2 += 1;
        }
        (found.iter().zip(&groups))
            .map(|(here, &g)| {
                let (stage, all, count) = sums[g];
                here + (stage - all) / count as f64
            })
            .collect()
    };
    (along(0).into_iter().zip(along(1)))
        .map(|(x, y)| [x, y])
        .collect()
}

/// Each of `n` tiles' group: the lowest tile tied to it through `ties`, directly or not.
fn groups(n: usize, ties: &[(usize, usize, f64)]) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut [usize], mut k: usize) -> usize {
        while parent[k] != k {
            parent[k] = parent[parent[k]];
            k = parent[k];
        }
        k
    }
    for &(a, b, _) in ties {
        let (a, b) = (root(&mut parent, a), root(&mut parent, b));
        parent[a.max(b)] = a.min(b);
    }
    (0..n).map(|k| root(&mut parent, k)).collect()
}

/// The `x` for which each tile's weighted pull from its ties, `Σ w (x_tile − x_other)`, is
/// `wanted`: by conjugate gradients. `wanted` sums to 0 over each group, so there is an
/// answer; it is found up to a constant in each group. It stops when what is left is under
/// 10⁻¹⁰ of `wanted`.
fn conjugate_gradients(ties: &[(usize, usize, f64)], wanted: &[f64]) -> Vec<f64> {
    let n = wanted.len();
    let pull = |x: &[f64]| {
        let mut out = vec![0.0; n];
        for &(a, b, w) in ties {
            out[a] += w * (x[a] - x[b]);
            out[b] += w * (x[b] - x[a]);
        }
        out
    };
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let mut x = vec![0.0; n];
    let mut left = wanted.to_vec();
    let mut direction = left.clone();
    let mut size = dot(&left, &left);
    let enough = 1e-20 * size;
    for _ in 0..10 * n.max(10) {
        if size <= enough {
            break;
        }
        let pulled = pull(&direction);
        let curve = dot(&direction, &pulled);
        if curve <= 0.0 {
            break;
        }
        let step = size / curve;
        for k in 0..n {
            x[k] += step * direction[k];
            left[k] -= step * pulled[k];
        }
        let next = dot(&left, &left);
        let keep = next / size;
        size = next;
        for k in 0..n {
            direction[k] = left[k] + keep * direction[k];
        }
    }
    x
}

#[cfg(test)]
mod tests {
    //! Tetera's tests of its solve (P3.02c′), on ratios for its confidences.
    use super::*;
    use crate::placement::{Frame, pairs};
    use tetera_ext_api::core::VectorPx;

    /// A 3 × 3 grid of 100 × 80 tiles, 90 and 72 apart, each a little off; and where each
    /// truly lies.
    fn grid() -> (Vec<Frame>, Vec<[f64; 2]>) {
        let frames: Vec<Frame> = (0..9)
            .map(|k| Frame {
                expected: PointPx::new((k % 3) as f64 * 90.0, (k / 3) as f64 * 72.0),
                size: (100, 80),
            })
            .collect();
        let truth = (frames.iter().enumerate())
            .map(|(k, f)| {
                let k = k as f64;
                [
                    f.expected.x + (k * 1.7).sin() * 6.0,
                    f.expected.y + (k * 2.3).cos() * 5.0,
                ]
            })
            .collect();
        (frames, truth)
    }

    fn expected(frames: &[Frame]) -> Vec<PointPx> {
        frames.iter().map(|f| f.expected).collect()
    }

    /// A shift of `shift`, `ratio` sure.
    fn measured(shift: [f64; 2], ratio: f64) -> Measured {
        Measured {
            shift: VectorPx::new(shift[0], shift[1]),
            ratio,
            peak: 0.5,
        }
    }

    /// Each pair of `frames`, its shift exactly the truth's, `ratio` sure.
    fn exact(frames: &[Frame], truth: &[[f64; 2]], ratio: f64) -> Vec<(Pair, Option<Measured>)> {
        (pairs(frames).into_iter())
            .map(|pair| {
                let (a, b) = (truth[pair.first], truth[pair.second]);
                (pair, Some(measured([b[0] - a[0], b[1] - a[1]], ratio)))
            })
            .collect()
    }

    /// The stage's average error over `tiles`.
    fn common(frames: &[Frame], truth: &[[f64; 2]], tiles: &[usize]) -> [f64; 2] {
        let at = |t: usize| [frames[t].expected.x, frames[t].expected.y];
        [0, 1].map(|k| {
            tiles.iter().map(|&t| at(t)[k] - truth[t][k]).sum::<f64>() / tiles.len() as f64
        })
    }

    /// How far each of `tiles` is from its truth, moved by `by`, at the worst.
    fn worst(places: &[PointPx], truth: &[[f64; 2]], by: [f64; 2], tiles: &[usize]) -> f64 {
        (tiles.iter())
            .map(|&t| (places[t].x - truth[t][0] - by[0]).hypot(places[t].y - truth[t][1] - by[1]))
            .fold(0.0, f64::max)
    }

    #[test]
    fn shifts_that_agree_are_fitted_exactly_where_the_stage_puts_them_on_average() {
        let (frames, truth) = grid();
        let shifts = exact(&frames, &truth, 6.0);
        let placed = solve(&expected(&frames), &shifts, &Options::default());
        let all: Vec<usize> = (0..9).collect();
        let by = common(&frames, &truth, &all);
        assert!(worst(&placed.places, &truth, by, &all) < 1e-6, "{placed:?}");
        assert_eq!(placed.ties.len(), 12);
        assert!((placed.ties.iter()).all(|t| matches!(t.fate, Fate::Used { miss } if miss < 1e-6)));
    }

    #[test]
    fn a_wrong_shift_is_dropped() {
        let (frames, truth) = grid();
        for wrong in [3.0, 20.0] {
            let mut shifts = exact(&frames, &truth, 6.0);
            // The middle tile's pair with the one to its right, wrong across.
            let k = (shifts.iter())
                .position(|(p, _)| (p.first, p.second) == (4, 5))
                .expect("a pair");
            shifts[k].1.as_mut().expect("a shift").shift.x += wrong;
            let placed = solve(&expected(&frames), &shifts, &Options::default());
            assert!(
                matches!(placed.ties[k].fate, Fate::Missed { miss } if miss > 1.5 && miss <= wrong),
                "{:?}",
                placed.ties[k]
            );
            let all: Vec<usize> = (0..9).collect();
            let by = common(&frames, &truth, &all);
            assert!(
                worst(&placed.places, &truth, by, &all) < 1e-6,
                "{wrong}: {placed:?}"
            );
        }
    }

    #[test]
    fn a_wrong_pair_however_sure_is_outvoted_by_its_tiles_others() {
        // The middle tile's pair with the one to its right, wrong by 12 pixels and twenty
        // times as sure as the rest, outvoted by the others of its two tiles: dropped still.
        let (frames, truth) = grid();
        let mut shifts = exact(&frames, &truth, 3.0);
        let k = (shifts.iter())
            .position(|(p, _)| (p.first, p.second) == (4, 5))
            .expect("a pair");
        let wrong = shifts[k].1.as_mut().expect("a shift");
        wrong.shift.y += 12.0;
        wrong.ratio = 60.0;
        let placed = solve(&expected(&frames), &shifts, &Options::default());
        assert!(
            matches!(placed.ties[k].fate, Fate::Missed { .. }),
            "{placed:?}"
        );
        let all: Vec<usize> = (0..9).collect();
        let by = common(&frames, &truth, &all);
        assert!(worst(&placed.places, &truth, by, &all) < 1e-6, "{placed:?}");
    }

    #[test]
    fn without_hubers_weights_a_wrong_shift_spreads_and_stays() {
        // 3 pixels wrong: plain least squares spreads it round the loops, so no pair misses
        // by more than 1.5 pixels, and none is dropped.
        let (frames, truth) = grid();
        let mut shifts = exact(&frames, &truth, 6.0);
        let k = (shifts.iter())
            .position(|(p, _)| (p.first, p.second) == (4, 5))
            .expect("a pair");
        shifts[k].1.as_mut().expect("a shift").shift.x += 3.0;
        let plain = Options {
            huber_rounds: 0,
            ..Options::default()
        };
        let placed = solve(&expected(&frames), &shifts, &plain);
        assert!(
            (placed.ties.iter()).all(|t| matches!(t.fate, Fate::Used { miss } if miss < 1.5)),
            "{placed:?}"
        );
    }

    #[test]
    fn a_tile_with_no_sure_pair_stays_where_the_stage_put_it() {
        let (frames, truth) = grid();
        let mut shifts = exact(&frames, &truth, 6.0);
        // Tile 8, the bottom right: its pairs unsure, one not sure and one with no shift.
        for (pair, shift) in shifts.iter_mut() {
            if pair.second == 8 {
                if pair.first == 7 {
                    *shift = None;
                } else if let Some(s) = shift {
                    s.ratio = 1.9;
                    s.shift.x += 30.0;
                }
            }
        }
        let placed = solve(&expected(&frames), &shifts, &Options::default());
        assert_eq!(placed.places[8], frames[8].expected);
        let unsure = (placed.ties.iter())
            .filter(|t| t.fate == Fate::Unsure)
            .count();
        assert_eq!(unsure, 2);
        let rest: Vec<usize> = (0..8).collect();
        let by = common(&frames, &truth, &rest);
        assert!(
            worst(&placed.places, &truth, by, &rest) < 1e-6,
            "{placed:?}"
        );
        // With no shift at all, every tile stays.
        let none: Vec<(Pair, Option<Measured>)> = shifts.iter().map(|(p, _)| (*p, None)).collect();
        let placed = solve(&expected(&frames), &none, &Options::default());
        assert!((placed.places.iter().zip(&frames)).all(|(p, f)| *p == f.expected));
    }

    #[test]
    fn two_groups_each_lie_where_the_stage_puts_them_on_average() {
        // A row of four; the middle pair with no shift.
        let frames: Vec<Frame> = (0..4)
            .map(|k| Frame {
                expected: PointPx::new(k as f64 * 90.0, 0.0),
                size: (100, 80),
            })
            .collect();
        let truth = [[0.0, 0.0], [93.0, 2.0], [181.0, -1.0], [268.0, 3.0]];
        let mut shifts = exact(&frames, &truth, 6.0);
        shifts[1].1 = None;
        let placed = solve(&expected(&frames), &shifts, &Options::default());
        for group in [[0, 1], [2, 3]] {
            let by = common(&frames, &truth, &group);
            assert!(
                worst(&placed.places, &truth, by, &group) < 1e-9,
                "{placed:?}"
            );
        }
        assert!((placed.places[0].x + placed.places[1].x - 90.0).abs() < 1e-9);
    }

    #[test]
    fn a_surer_pair_misses_less() {
        // Three tiles in a loop, whose shifts don't add up by 0.9 pixel: the misses share it
        // in inverse proportion to how sure each is, weights of 0.6, 0.8 and 0.8.
        let frames: Vec<Frame> = [[0.0, 0.0], [90.0, 0.0], [45.0, 60.0]]
            .map(|[x, y]| Frame {
                expected: PointPx::new(x, y),
                size: (100, 80),
            })
            .to_vec();
        let tie =
            |first, second, shift, ratio| (Pair { first, second }, Some(measured(shift, ratio)));
        let shifts = [
            tie(0, 1, [90.9, 0.0], 2.5),
            tie(1, 2, [-45.0, 60.0], 5.0),
            tie(0, 2, [45.0, 60.0], 5.0),
        ];
        let placed = solve(&expected(&frames), &shifts, &Options::default());
        let misses: Vec<f64> = (placed.ties.iter())
            .map(|t| match t.fate {
                Fate::Used { miss } => miss,
                other => panic!("{other:?}"),
            })
            .collect();
        for (miss, expected) in misses.iter().zip([0.36, 0.27, 0.27]) {
            assert!((miss - expected).abs() < 1e-9, "{misses:?}");
        }
    }

    #[test]
    fn conjugate_gradients_solve_a_chain() {
        // Three tiles in a chain, tied with weights 1 and 2.
        let ties = [(0, 1, 1.0), (1, 2, 2.0)];
        let x = conjugate_gradients(&ties, &[-3.0, 1.0, 2.0]);
        // x₁ − x₀ = 3, and 2 (x₂ − x₁) = 2.
        assert!(
            (x[1] - x[0] - 3.0).abs() < 1e-9 && (x[2] - x[1] - 1.0).abs() < 1e-9,
            "{x:?}"
        );
        assert_eq!(groups(5, &[(3, 1, 1.0), (1, 4, 1.0)]), [0, 1, 2, 1, 1]);
    }
}
