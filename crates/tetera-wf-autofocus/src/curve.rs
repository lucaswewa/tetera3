//! Where a curve of sharpness against z peaks, two ways, each from `(z, sharpness)` samples:
//!
//! - **[`centroid`],** the samples above half the curve's height, each weighted by how far
//!   above: microscope's `focus::peak` (P54, ADR-0037). It finds a broad peak's middle from
//!   samples some way apart, whether or not one fell on the top. Autofocus takes its coarse
//!   pass's focus so.
//! - **[`vertex`],** a parabola fitted through the logarithm of the curve's top: Tetera's
//!   (P1.16a). A Gaussian's logarithm is a parabola, so it is exact on one, between samples.
//!   Autofocus takes its fine pass's focus so, and a smart stack the plane it keeps.
//!
//! A curve that hardly rises, by less than [`MIN_RISE`], shows nothing to focus on.

/// How much sharper than the least sharp sample the sharpest must be, as a share, for a curve
/// to show a focus; less is noise, as over a field with nothing in it. microscope's, from its
/// simulator: sweeps over empty fields rose by 2.9 % at most, and over anything else by 4.2 %
/// or more.
pub const MIN_RISE: f64 = 0.03;

/// How much sharper than the least sharp of `curve`'s samples the sharpest is, as a share: 0
/// for no samples, and infinite for a least of 0 or below with a sharpest above it.
pub fn rise(curve: &[(f64, f64)]) -> f64 {
    let Some((low, high)) = bounds(curve.iter().map(|&(_, s)| s)) else {
        return 0.0;
    };
    if low > 0.0 {
        high / low - 1.0
    } else if high > low {
        f64::INFINITY
    } else {
        0.0
    }
}

/// The z of `curve`'s focus: the centroid of its samples above half its height, each weighted
/// by how far above. None if it rises by less than [`MIN_RISE`], or has no samples. Its
/// samples may come in any order.
pub fn centroid(curve: &[(f64, f64)]) -> Option<f64> {
    if rise(curve) < MIN_RISE {
        return None;
    }
    let (low, high) = bounds(curve.iter().map(|&(_, s)| s))?;
    let cut = (low + high) / 2.0;
    let (moment, weight) = (curve.iter())
        .filter(|&&(_, s)| s > cut)
        .fold((0.0, 0.0), |(m, w), &(z, s)| {
            (m + z * (s - cut), w + (s - cut))
        });
    (weight > 0.0).then(|| moment / weight)
}

/// The peak of `points`, rising in z: the vertex of a parabola fitted by least squares through
/// the logarithm of their sharpness, if it opens downward and its vertex lies among the
/// points fitted; else the sharpest point's z. Fitted are the points around the sharpest in
/// the curve's top half, above the midpoint of its sharpest and least sharp, and at least
/// three: all of a broad peak's, so that its flat top has curvature enough to fit. The
/// sharpness itself is fitted where any of those is 0 or below. `points` must not be empty.
pub fn vertex(points: &[(f64, f64)]) -> f64 {
    let values: Vec<f64> = points.iter().map(|p| p.1).collect();
    let (peak, _) = highest_of(&values);
    let zp = points[peak].0;
    let (from, to) = window(&values);
    let fitted = &points[from..=to];
    if fitted.len() < 3 {
        return zp;
    }
    fit(fitted, zp).unwrap_or(zp)
}

/// The least and the most of `values`, if there are any.
fn bounds(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values.fold(None, |b, v| match b {
        None => Some((v, v)),
        Some((lo, hi)) => Some((lo.min(v), hi.max(v))),
    })
}

/// The points [`vertex`] fits, first and last: around the highest of `values`, those in its
/// top half, then the higher neighbour each time until there are three, where there are.
fn window(values: &[f64]) -> (usize, usize) {
    let (peak, best) = highest_of(values);
    let lowest = values.iter().copied().fold(f64::INFINITY, f64::min);
    let half = (best + lowest) / 2.0;
    let (mut from, mut to) = (peak, peak);
    while from > 0 && values[from - 1] >= half {
        from -= 1;
    }
    while to + 1 < values.len() && values[to + 1] >= half {
        to += 1;
    }
    // At least three, taking the higher neighbour first.
    while to - from < 2 && (from > 0 || to + 1 < values.len()) {
        let left = match from {
            0 => f64::NEG_INFINITY,
            _ => values[from - 1],
        };
        let right = values.get(to + 1).copied().unwrap_or(f64::NEG_INFINITY);
        if left >= right {
            from -= 1;
        } else {
            to += 1;
        }
    }
    (from, to)
}

/// The vertex of the parabola through `window`'s logarithms, or its values if any is 0 or
/// below, `zp` the highest point's z: if it opens downward and the vertex lies within the
/// window.
fn fit(window: &[(f64, f64)], zp: f64) -> Option<f64> {
    // The logarithm, where every value is above 0: a Gaussian's is a parabola.
    let logs = window.iter().all(|p| p.1 > 0.0);
    let y = |v: f64| if logs { v.ln() } else { v };
    let [_, b, c] = parabola(window.iter().map(|&(z, v)| (z - zp, y(v))))?;
    if c >= 0.0 {
        return None;
    }
    let z = zp - b / (2.0 * c);
    (z >= window[0].0 && z <= window[window.len() - 1].0).then_some(z)
}

/// The least-squares parabola through `points`, `[a, b, c]` of `y = a + b·x + c·x²`, by its
/// normal equations: None where they are singular, as for fewer than three distinct `x`.
pub(crate) fn parabola(points: impl Iterator<Item = (f64, f64)>) -> Option<[f64; 3]> {
    let (mut s, mut sx, mut sx2, mut sx3, mut sx4) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let (mut sy, mut sxy, mut sx2y) = (0.0, 0.0, 0.0);
    for (x, y) in points {
        let x2 = x * x;
        s += 1.0;
        sx += x;
        sx2 += x2;
        sx3 += x2 * x;
        sx4 += x2 * x2;
        sy += y;
        sxy += x * y;
        sx2y += x2 * y;
    }
    let m = [[s, sx, sx2], [sx, sx2, sx3], [sx2, sx3, sx4]];
    solve3(m, [sy, sxy, sx2y])
}

/// `m x = r` by Cramer's rule: None when `m` is singular.
fn solve3(m: [[f64; 3]; 3], r: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(&m);
    if d == 0.0 || !d.is_finite() {
        return None;
    }
    let mut x = [0.0; 3];
    for (col, out) in x.iter_mut().enumerate() {
        let mut mc = m;
        for (row, line) in mc.iter_mut().enumerate() {
            line[col] = r[row];
        }
        *out = det(&mc) / d;
    }
    Some(x)
}

/// The highest of `values` and where it is: the first, if several are. `values` must not be
/// empty.
pub(crate) fn highest_of(values: &[f64]) -> (usize, f64) {
    let mut best = (0, values[0]);
    for (i, &v) in values.iter().enumerate().skip(1) {
        if v > best.1 {
            best = (i, v);
        }
    }
    best
}

/// From `centre − reach` to `centre + reach` in `step`s, rising: an odd number of them,
/// `centre` in the middle.
pub(crate) fn positions(centre: f64, reach: f64, step: f64) -> Vec<f64> {
    let n = (reach / step).round() as i64;
    (-n..=n).map(|i| centre + i as f64 * step).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// microscope's simulator's preview about focus, as it measured it with the stage still
    /// (P54): a ring of sides 130 steps out and a narrow peak at `focus`, on a level, sampled
    /// every `step` from `first`.
    fn ringed(focus: f64, first: f64, step: f64) -> Vec<(f64, f64)> {
        (0..20)
            .map(|i| {
                let z = first + step * f64::from(i);
                let d = z - focus;
                let ring = 500.0 * (-((d.abs() - 130.0) / 80.0).powi(2)).exp();
                let spike = 700.0 * (-(d / 12.0).powi(2)).exp();
                (z, 4300.0 + ring + spike)
            })
            .collect()
    }

    #[test]
    fn the_centroid_finds_focus_between_samples() {
        let found = centroid(&ringed(37.0, -480.0, 50.0)).expect("a focus");
        assert!((found - 37.0).abs() < 5.0, "{found}");
    }

    #[test]
    fn the_centroid_finds_focus_where_the_samples_miss_the_peak() {
        // Samples 25 steps either side of focus, and every 50 beyond: the sharpest are the
        // ring's, about 125 steps away.
        let samples = ringed(25.0, -450.0, 50.0);
        let sharpest =
            (samples.iter().copied()).fold((0.0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
        assert!((sharpest.0 - 25.0_f64).abs() > 75.0, "{sharpest:?}");
        let found = centroid(&samples).expect("a focus");
        assert!((found - 25.0).abs() < 10.0, "{found}");
    }

    #[test]
    fn a_flat_curve_or_none_has_no_centroid() {
        let flat: Vec<(f64, f64)> = (0..20)
            .map(|i| (f64::from(i) * 50.0, 2760.0 + f64::from(i % 3)))
            .collect();
        assert!(rise(&flat) < MIN_RISE, "{}", rise(&flat));
        assert_eq!(centroid(&flat), None);
        assert_eq!(centroid(&[]), None);
        // Nothing but 0: no rise, and no centroid; a rise from 0, an infinite one.
        assert_eq!(rise(&[(0.0, 0.0), (1.0, 0.0)]), 0.0);
        assert_eq!(centroid(&[(0.0, 0.0), (1.0, 0.0)]), None);
        assert_eq!(rise(&[(0.0, 0.0), (1.0, 2.0)]), f64::INFINITY);
        assert_eq!(centroid(&[(0.0, 0.0), (1.0, 2.0), (2.0, 0.0)]), Some(1.0));
        // Just past the least rise, and just short of it.
        assert!(centroid(&[(0.0, 1.0), (1.0, 1.031), (2.0, 1.0)]).is_some());
        assert_eq!(centroid(&[(0.0, 1.0), (1.0, 1.029), (2.0, 1.0)]), None);
    }

    #[test]
    fn the_centroid_takes_samples_in_any_order() {
        let mut samples = ringed(-60.0, -500.0, 50.0);
        let in_order = centroid(&samples).expect("a focus");
        samples.reverse();
        let reversed = centroid(&samples).expect("a focus");
        assert!(
            (reversed - in_order).abs() < 1e-9,
            "{reversed} and {in_order}"
        );
    }

    #[test]
    fn the_vertex_is_the_parabolas_through_the_peaks_logarithm() {
        // A Gaussian's logarithm is a parabola: exact, wherever the peak lies between points.
        for peak in [0.0, 0.1, -0.37, 0.49] {
            let points: Vec<(f64, f64)> = (-4..=4)
                .map(|i| {
                    let z = f64::from(i) * 0.5;
                    (z, 5.0 * (-(z - peak).powi(2) / 2.0).exp())
                })
                .collect();
            let v = vertex(&points);
            assert!((v - peak).abs() < 1e-9, "{peak}: {v}");
        }
        // At the first point: three are fitted, the vertex among them.
        let gaussian = |at: f64| -> Vec<(f64, f64)> {
            (0..5)
                .map(|i| {
                    let z = f64::from(i);
                    (z, (-(z - at).powi(2)).exp())
                })
                .collect()
        };
        assert!((vertex(&gaussian(0.3)) - 0.3).abs() < 1e-9);
        // At the last.
        assert!((vertex(&gaussian(3.8)) - 3.8).abs() < 1e-9);
        // Opening upward, or flat: the highest point.
        let valley = [(0.0, 3.0), (1.0, 1.0), (2.0, 2.0), (3.0, 4.0), (4.0, 9.0)];
        assert_eq!(vertex(&valley), 4.0);
        let flat = [(0.0, 2.0), (1.0, 2.0), (2.0, 2.0)];
        assert_eq!(vertex(&flat), 0.0, "the first of equals");
        // Still rising at the last point: the vertex lies beyond, so the highest point.
        let rising = [(0.0, 1.0), (1.0, 1.1), (2.0, 1.2), (3.0, 1.3), (4.0, 1.4)];
        assert_eq!(vertex(&rising), 4.0);
        // Two points: the higher.
        assert_eq!(vertex(&[(0.0, 1.0), (1.0, 2.0)]), 1.0);
        // A value of 0 or below among those fitted: the sharpness itself, a parabola
        // peaking at 2.3.
        let raw: Vec<(f64, f64)> = (0..5)
            .map(|i| (f64::from(i), 0.1 - 0.1 * (f64::from(i) - 2.3).powi(2)))
            .collect();
        assert!(raw[1].1 < 0.0);
        assert!((vertex(&raw) - 2.3).abs() < 1e-9, "{}", vertex(&raw));
        // A value of exactly 0 among them: the sharpness itself, as ln 0 can't be fitted.
        // Through (1, 0), (2, 1), (3, 0.5): the vertex at 2 + 1/6.
        let zero = [(0.0, -1.0), (1.0, 0.0), (2.0, 1.0), (3.0, 0.5), (4.0, -1.0)];
        assert!((vertex(&zero) - (2.0 + 1.0 / 6.0)).abs() < 1e-12);
        // A singular system: every z the same.
        assert_eq!(vertex(&[(1.0, 1.0), (1.0, 3.0), (1.0, 2.0)]), 1.0);
        // The window: the top half around the peak, a lower point beyond it left out.
        let dip = [
            (0.0, 9.0),
            (1.0, 1.0),
            (2.0, 5.0),
            (3.0, 10.0),
            (4.0, 6.0),
            (5.0, 1.0),
        ];
        let fitted = vertex(&dip);
        assert!(fitted > 2.0 && fitted < 4.0, "{fitted}");
    }

    #[test]
    fn the_window_is_the_peaks_top_half_and_three_at_least() {
        // The top half, above (10 + 1) / 2: 6, 9, 10, 8; not the 5s beyond.
        assert_eq!(window(&[1.0, 5.0, 6.0, 9.0, 10.0, 8.0, 5.0, 1.0]), (2, 5));
        // At an end: the three nearest it.
        assert_eq!(window(&[10.0, 2.0, 1.0, 1.0]), (0, 2));
        assert_eq!(window(&[1.0, 1.0, 2.0, 10.0]), (1, 3));
        // The higher neighbour first, the left of equals.
        assert_eq!(window(&[1.0, 3.0, 10.0, 2.0, 1.0]), (1, 3));
        assert_eq!(window(&[3.0, 2.0, 10.0, 2.0, 9.0]), (0, 2));
        // Two: both. Above the midpoint of 9 and 10: all but the lowest.
        assert_eq!(window(&[1.0, 2.0]), (0, 1));
        assert_eq!(window(&[9.0, 10.0, 9.5, 9.8, 9.9]), (1, 4));
    }

    #[test]
    fn three_equations_are_solved_and_a_singular_set_isnt() {
        // 2x + y = 5, x + 3y + z = 10, y + 4z = 14: x = 29/18, y = 16/9, z = 55/18.
        let m = [[2.0, 1.0, 0.0], [1.0, 3.0, 1.0], [0.0, 1.0, 4.0]];
        let x = solve3(m, [5.0, 10.0, 14.0]).unwrap();
        for (got, want) in x.iter().zip([29.0 / 18.0, 16.0 / 9.0, 55.0 / 18.0]) {
            assert!((got - want).abs() < 1e-12, "{x:?}");
        }
        assert_eq!(solve3([[1.0; 3]; 3], [1.0, 2.0, 3.0]), None);
        assert_eq!(solve3([[f64::NAN; 3]; 3], [1.0, 2.0, 3.0]), None);
        let tiny = [[1e-90, 0.0, 0.0], [0.0, 1e-90, 0.0], [0.0, 0.0, 1e-90]];
        assert_eq!(
            solve3(tiny, [1e-90, 2e-90, 3e-90]).map(|x| x.map(f64::round)),
            Some([1.0, 2.0, 3.0]),
            "small, not singular"
        );
        // The parabola through five points of y = 1 + 2x − 3x², exactly.
        let points = (-2..=2).map(|i| {
            let x = f64::from(i);
            (x, 1.0 + 2.0 * x - 3.0 * x * x)
        });
        let [a, b, c] = parabola(points).unwrap();
        assert!((a - 1.0).abs() < 1e-12 && (b - 2.0).abs() < 1e-12 && (c + 3.0).abs() < 1e-12);
        assert_eq!(parabola([(1.0, 1.0), (2.0, 2.0)].into_iter()), None);
    }

    #[test]
    fn positions_and_the_highest_are_as_said() {
        assert_eq!(positions(10.0, 2.0, 1.0), [8.0, 9.0, 10.0, 11.0, 12.0]);
        assert_eq!(positions(0.0, 1.0, 0.25).len(), 9);
        assert_eq!(
            positions(5.0, 0.4, 1.0),
            [5.0],
            "a step beyond the reach: the centre"
        );
        assert_eq!(highest_of(&[1.0, 3.0, 2.0, 3.0]), (1, 3.0));
    }
}
