//! The arithmetic of measuring (ADR-0041, 10 and 12): the matrix fitted to the moves kept,
//! by least squares, and what a run's leading moves say of the stage's play. Ported from
//! microscope's `microscope-core/src/mapping.rs`, with its tests.

/// A 2 × 2 matrix, by rows.
pub(crate) type Matrix2 = [[f64; 2]; 2];

/// `m` times `v`.
pub(crate) fn apply(m: &Matrix2, v: [f64; 2]) -> [f64; 2] {
    [
        m[0][0] * v[0] + m[0][1] * v[1],
        m[1][0] * v[0] + m[1][1] * v[1],
    ]
}

/// A matrix fitted to pairs, and how well.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fitted {
    /// The matrix.
    pub matrix: Matrix2,
    /// The root mean square of the residuals' lengths, as a share of the `to`s' mean length.
    pub residual: f64,
}

/// The matrix A with each pair's `to` ≈ A·`from`, by least squares, and how far the pairs
/// stray from it. None if there are no pairs, or if the `from`s don't span the plane: their
/// spread along their narrowest direction is under a millionth of it along their widest.
pub(crate) fn fit(pairs: &[([f64; 2], [f64; 2])]) -> Option<Fitted> {
    // A = (Σ to·fromᵀ)(Σ from·fromᵀ)⁻¹.
    let mut to_from = [[0.0; 2]; 2];
    let mut from_from = [[0.0; 2]; 2];
    for (from, to) in pairs {
        for i in 0..2 {
            for j in 0..2 {
                to_from[i][j] += to[i] * from[j];
                from_from[i][j] += from[i] * from[j];
            }
        }
    }
    let [[p, q], [r, s]] = from_from;
    let det = p * s - q * r;
    // The two eigenvalues' product over their sum's square: 1/4 for froms spread evenly,
    // nothing for froms along a line.
    if !(det.is_finite() && det > 1e-12 * (p + s).powi(2)) {
        return None;
    }
    let inverse = [[s / det, -q / det], [-r / det, p / det]];
    let matrix: Matrix2 = std::array::from_fn(|i| {
        std::array::from_fn(|j| to_from[i][0] * inverse[0][j] + to_from[i][1] * inverse[1][j])
    });
    let n = pairs.len() as f64;
    let squares: f64 = pairs
        .iter()
        .map(|(from, to)| {
            let fitted = apply(&matrix, *from);
            (fitted[0] - to[0]).powi(2) + (fitted[1] - to[1]).powi(2)
        })
        .sum();
    let mean = pairs.iter().map(|(_, to)| to[0].hypot(to[1])).sum::<f64>() / n;
    let residual = (squares / n).sqrt() / mean;
    residual.is_finite().then_some(Fitted { matrix, residual })
}

/// What a run of equal moves, starting with a reversal, says of the stage's play.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RunBacklash {
    /// How far the stage moved without the image following, in the step's units; none unless
    /// every move was followed.
    pub backlash: Option<f64>,
    /// Which moves fell short: the leading moves, up to the first followed one that went at
    /// least 90 % of the typical move.
    pub short: Vec<bool>,
}

/// The share of the typical move a run's leading move falls short of while it takes up
/// the play.
pub(crate) const TAKEN_UP: f64 = 0.9;

/// The play taken up by a run of moves of `step` each, from how far each moved the image
/// (`moves`, in pixels, none where registration wasn't sure): the run's first moves move it
/// less while the play is taken up. The typical move is the median of the followed moves'
/// lengths; each move is measured along the run's direction, their sum's. The leading moves'
/// shortfall from the typical one, in moves, times `step`, is the backlash; once a move goes
/// [`TAKEN_UP`] of the typical distance, the play is taken up, and later moves don't count.
pub(crate) fn run_backlash(moves: &[Option<[f64; 2]>], step: f64) -> RunBacklash {
    let tracked: Vec<[f64; 2]> = moves.iter().flatten().copied().collect();
    let direction = tracked
        .iter()
        .fold([0.0, 0.0], |sum, m| [sum[0] + m[0], sum[1] + m[1]]);
    let norm = direction[0].hypot(direction[1]).max(1e-12);
    let along = |m: &[f64; 2]| (m[0] * direction[0] + m[1] * direction[1]) / norm;
    let mut lengths: Vec<f64> = tracked.iter().map(|m| m[0].hypot(m[1])).collect();
    lengths.sort_by(f64::total_cmp);
    let typical = lengths.get(lengths.len() / 2).copied().unwrap_or(0.0);
    if typical <= 0.0 {
        return RunBacklash {
            backlash: None,
            short: vec![false; moves.len()],
        };
    }
    let leading = moves
        .iter()
        .take_while(|m| m.is_none_or(|m| along(&m) < TAKEN_UP * typical))
        .count();
    let shortfall: f64 = moves[..leading]
        .iter()
        .flatten()
        .map(|m| (typical - along(m)).max(0.0))
        .sum();
    RunBacklash {
        backlash: (tracked.len() == moves.len()).then(|| shortfall / typical * step.abs()),
        short: (0..moves.len()).map(|i| i < leading).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invert(m: &Matrix2) -> Matrix2 {
        let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        [
            [m[1][1] / det, -m[0][1] / det],
            [-m[1][0] / det, m[0][0] / det],
        ]
    }

    #[test]
    fn fits_a_turn_and_a_scale_exactly() {
        let truth: Matrix2 = [[1.2, -0.4], [0.3, 0.9]];
        let pairs: Vec<_> = [[10.0, 0.0], [0.0, 7.0], [-3.0, 5.0], [8.0, -2.0]]
            .into_iter()
            .map(|from| (from, apply(&truth, from)))
            .collect();
        let fitted = fit(&pairs).expect("spanned");
        for i in 0..2 {
            for j in 0..2 {
                assert!((fitted.matrix[i][j] - truth[i][j]).abs() < 1e-12);
            }
        }
        assert!(fitted.residual < 1e-12, "{fitted:?}");
        let back = apply(&invert(&truth), apply(&truth, [2.0, -5.0]));
        assert!((back[0] - 2.0).abs() < 1e-12 && (back[1] + 5.0).abs() < 1e-12);
    }

    #[test]
    fn a_pair_far_from_the_rest_is_a_residual_past_a_tenth() {
        let truth: Matrix2 = [[-0.24, 0.0], [0.0, -0.24]];
        let mut pairs: Vec<_> = [[120.0, 0.0], [-120.0, 0.5], [0.0, 120.0], [0.3, -120.0]]
            .into_iter()
            .map(|from| (from, apply(&truth, from)))
            .collect();
        assert!(fit(&pairs).unwrap().residual < 1e-12);
        pairs.push(([120.0, 0.0], [-10.0, 25.0]));
        let strayed = fit(&pairs).unwrap();
        assert!(strayed.residual > 0.1, "{strayed:?}");
    }

    #[test]
    fn froms_along_a_line_or_none_fit_nothing() {
        let unspanned = [([1.0, 0.0], [1.0, 1.0]), ([2.0, 0.0], [2.0, 2.0])];
        assert_eq!(fit(&unspanned), None);
        let nearly = [([100.0, 0.0], [1.0, 1.0]), ([-100.0, 1e-5], [2.0, 2.0])];
        assert_eq!(fit(&nearly), None);
        assert_eq!(fit(&[]), None);
    }

    #[test]
    fn backlash_is_the_shortfall_of_a_runs_first_moves() {
        // Moves of 100 µm that move the image 50 px, the first only 20 and the second 40:
        // 30 + 10 = 40 px short, or 80 µm.
        let moves = [
            Some([-20.0, 1.0]),
            Some([-40.0, 0.0]),
            Some([-50.0, 0.5]),
            Some([-50.0, -0.5]),
            Some([-50.0, 0.0]),
        ];
        let backlash = run_backlash(&moves, 100.0);
        assert!(
            (backlash.backlash.expect("followed") - 80.0).abs() < 0.5,
            "{backlash:?}"
        );
        assert_eq!(backlash.short, [true, true, false, false, false]);
        let even = run_backlash(&[Some([30.0, 0.0]); 4], -60.0);
        assert_eq!(even.backlash, Some(0.0));
        // A stray short move later in the run isn't backlash.
        let stray = [50.0, 50.0, 10.0, 50.0].map(|x| Some([x, 0.0]));
        let stray = run_backlash(&stray, 100.0);
        assert_eq!((stray.backlash, stray.short), (Some(0.0), vec![false; 4]));
        // A move not followed leaves the backlash unknown, and doesn't end the leading moves.
        let unfollowed = run_backlash(
            &[
                None,
                Some([40.0, 0.0]),
                Some([50.0, 0.0]),
                Some([50.0, 0.0]),
            ],
            100.0,
        );
        assert_eq!(
            (unfollowed.backlash, unfollowed.short),
            (None, vec![true, true, false, false])
        );
        // Nothing followed says nothing.
        let none = run_backlash(&[None, None], 100.0);
        assert_eq!((none.backlash, none.short), (None, vec![false, false]));
    }

    #[test]
    fn a_move_just_short_of_nine_tenths_is_taking_up_play() {
        let moves = [Some([0.0, 44.9]), Some([0.0, 50.0]), Some([0.0, 50.0])];
        assert_eq!(run_backlash(&moves, 10.0).short, [true, false, false]);
        let moves = [Some([0.0, 45.1]), Some([0.0, 50.0]), Some([0.0, 50.0])];
        assert_eq!(run_backlash(&moves, 10.0).short, [false, false, false]);
    }
}
