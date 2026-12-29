//! Least squares, for the colour matrix: a small solver, a linear fit, and the CCM, a 3 × 3
//! matrix from a chart's patches to their references. Ported from Tetera's `fit.rs` (its
//! P1.18b), its similarity and its root-polynomial fit left out: the similarity is the
//! camera-to-stage mapping's, and the ISP's matrix is 3 × 3 (ADR-0046).

use tetera_core::{Error, Result};

/// Solves `a · x = b`, `a` n × n row by row, by Gaussian elimination with partial pivoting.
/// Refused when `a` is singular, or as good as.
pub fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Result<Vec<f64>> {
    let n = b.len();
    if a.len() != n || a.iter().any(|row| row.len() != n) {
        return Err(Error::invalid_argument(format!(
            "a system of {n} unknowns needs a square matrix of {n} rows"
        )));
    }
    let scale = a.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
    for k in 0..n {
        let pivot = (k..n)
            .max_by(|&i, &j| a[i][k].abs().total_cmp(&a[j][k].abs()))
            .unwrap_or(k);
        let largest = a[pivot][k].abs();
        if largest.is_nan() || largest <= scale * 1e-12 {
            return Err(Error::invalid_argument(
                "the equations don't fix every unknown: more measurements, or different ones, are needed",
            ));
        }
        a.swap(k, pivot);
        b.swap(k, pivot);
        let (done, rest) = a.split_at_mut(k + 1);
        let pivot_row = &done[k];
        for (i, row) in rest.iter_mut().enumerate() {
            let f = row[k] / pivot_row[k];
            for (v, p) in row[k..].iter_mut().zip(&pivot_row[k..]) {
                *v -= f * p;
            }
            b[k + 1 + i] -= f * b[k];
        }
    }
    // Back, each unknown in its right-hand side's place.
    for k in (0..n).rev() {
        let known: f64 = (k + 1..n).map(|j| a[k][j] * b[j]).sum();
        b[k] = (b[k] - known) / a[k][k];
    }
    Ok(b)
}

/// The least-squares fit of a linear map, `y ≈ M · x`, over pairs of `x` and `y`: each row of
/// `M`, one an output, from its normal equations.
pub fn linear_fit(xs: &[Vec<f64>], ys: &[Vec<f64>]) -> Result<Vec<Vec<f64>>> {
    let (Some(x0), Some(y0)) = (xs.first(), ys.first()) else {
        return Err(Error::invalid_argument("a fit needs measurements"));
    };
    let (n, m) = (x0.len(), y0.len());
    if xs.len() != ys.len() || xs.iter().any(|x| x.len() != n) || ys.iter().any(|y| y.len() != m) {
        return Err(Error::invalid_argument(
            "a fit's measurements pair inputs and outputs, each of one size",
        ));
    }
    let normal: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            (0..n)
                .map(|j| xs.iter().map(|x| x[i] * x[j]).sum())
                .collect()
        })
        .collect();
    (0..m)
        .map(|r| {
            let rhs = (0..n)
                .map(|i| xs.iter().zip(ys).map(|(x, y)| x[i] * y[r]).sum())
                .collect();
            solve(normal.clone(), rhs)
        })
        .collect()
}

/// The CCM: the 3 × 3 matrix `M` minimising `Σ |M · n − t|²` over the patches' colours `n`
/// and their references `t`.
pub fn ccm(colours: &[[f64; 3]], references: &[[f64; 3]]) -> Result<[[f64; 3]; 3]> {
    let xs: Vec<Vec<f64>> = colours.iter().map(|c| c.to_vec()).collect();
    let ys: Vec<Vec<f64>> = references.iter().map(|t| t.to_vec()).collect();
    let m = linear_fit(&xs, &ys)?;
    Ok([0, 1, 2].map(|r| [m[r][0], m[r][1], m[r][2]]))
}

/// A colour through a 3 × 3 matrix.
pub fn apply(m: &[[f64; 3]; 3], c: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * c[0] + row[1] * c[1] + row[2] * c[2])
}

#[cfg(test)]
mod tests;
