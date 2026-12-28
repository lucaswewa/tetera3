//! A radix-2 fast Fourier transform, for the squares of a power of two that registration
//! compares (ADR-0040), so that it needs no crate of its own for one.
//!
//! [`fft`] transforms a line in place: its values reordered by their bit-reversed indices,
//! then combined in pairs, in fours, and so on, each pair by a butterfly with its twiddle,
//! `e^(∓2πik/n)`. [`fft2`] transforms an `n × n` grid, each row and then each column, the rows
//! on the rayon pool it is called in. The inverse turns its twiddles the other way, and leaves
//! out the `1/n` scaling.
//!
//! Ported from microscope's `fft.rs` (`crates/microscope-core`, ADR-0023): the same algorithm,
//! with each transform's twiddles worked out once rather than at each step, its lengths
//! checked rather than asserted, and the grid's rows on rayon.

use rayon::prelude::*;
use std::f64::consts::PI;
use std::ops::{Add, Mul, Sub};
use tetera_core::{Error, Result};

/// A complex number.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Complex {
    /// The real part.
    pub re: f64,
    /// The imaginary part.
    pub im: f64,
}

impl Complex {
    /// `re + i·im`.
    pub const fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }

    /// The complex conjugate.
    pub fn conj(self) -> Self {
        Self::new(self.re, -self.im)
    }

    /// The magnitude.
    pub fn norm(self) -> f64 {
        self.re.hypot(self.im)
    }

    /// Multiplied by a real number.
    pub fn scale(self, factor: f64) -> Self {
        Self::new(self.re * factor, self.im * factor)
    }
}

impl Add for Complex {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self::new(self.re + other.re, self.im + other.im)
    }
}

impl Sub for Complex {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        Self::new(self.re - other.re, self.im - other.im)
    }
}

impl Mul for Complex {
    type Output = Self;
    fn mul(self, other: Self) -> Self {
        Self::new(
            self.re * other.re - self.im * other.im,
            self.re * other.im + self.im * other.re,
        )
    }
}

/// Transforms `data` in place: forward, or with `inverse`, backward without the `1/n`
/// scaling. Its length must be a power of two; an empty line is refused too.
pub fn fft(data: &mut [Complex], inverse: bool) -> Result<()> {
    let n = checked(data.len())?;
    transform(data, &twiddles(n, inverse));
    Ok(())
}

/// Transforms an `n × n` grid, stored by rows, in place: each row, then each column, forward
/// or with `inverse` backward, as [`fft`] does. `n` must be a power of two, and the grid hold
/// `n × n` values.
pub fn fft2(data: &mut [Complex], n: usize, inverse: bool) -> Result<()> {
    let n = checked(n)?;
    if data.len() != n * n {
        return Err(Error::invalid_argument(format!(
            "a {n} × {n} grid holds {} values, not {}",
            n * n,
            data.len()
        )));
    }
    let twiddles = twiddles(n, inverse);
    data.par_chunks_mut(n)
        .for_each(|row| transform(row, &twiddles));
    // The columns, as the rows of the grid turned over, and turned back.
    let mut turned = vec![Complex::default(); n * n];
    transpose(data, &mut turned, n);
    turned
        .par_chunks_mut(n)
        .for_each(|column| transform(column, &twiddles));
    transpose(&turned, data, n);
    Ok(())
}

/// `n`, if it is a length the transform takes: a power of two.
fn checked(n: usize) -> Result<usize> {
    if !n.is_power_of_two() {
        return Err(Error::invalid_argument(format!(
            "a Fourier transform of {n} values: a power of two"
        )));
    }
    Ok(n)
}

/// The twiddles of a transform of length `n`: `e^(−2πik/n)` for each `k` below `n/2`, or
/// their conjugates for the inverse.
fn twiddles(n: usize, inverse: bool) -> Vec<Complex> {
    let sign = if inverse { 1.0 } else { -1.0 };
    (0..n / 2)
        .map(|k| {
            let angle = sign * 2.0 * PI * k as f64 / n as f64;
            Complex::new(angle.cos(), angle.sin())
        })
        .collect()
}

/// Transforms `data`, a power of two long, with the twiddles of its length.
fn transform(data: &mut [Complex], twiddles: &[Complex]) {
    let n = data.len();
    // Reorder by bit-reversed index, then combine pairs, quads, and so on.
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            data.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let half = len / 2;
        // A combination of `len` takes every `n/len`th twiddle of the whole length's.
        let step = n / len;
        for start in (0..n).step_by(len) {
            for k in 0..half {
                let even = data[start + k];
                let odd = data[start + k + half] * twiddles[k * step];
                data[start + k] = even + odd;
                data[start + k + half] = even - odd;
            }
        }
        len *= 2;
    }
}

/// `to` set to `from` turned over its diagonal, both `n × n` by rows.
fn transpose(from: &[Complex], to: &mut [Complex], n: usize) {
    to.par_chunks_mut(n).enumerate().for_each(|(x, row)| {
        for (y, value) in row.iter_mut().enumerate() {
            *value = from[y * n + x];
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The transform by its definition, for comparison.
    fn dft(data: &[Complex]) -> Vec<Complex> {
        let n = data.len();
        (0..n)
            .map(|k| {
                data.iter()
                    .enumerate()
                    .fold(Complex::default(), |sum, (t, value)| {
                        let angle = -2.0 * PI * (k * t) as f64 / n as f64;
                        sum + *value * Complex::new(angle.cos(), angle.sin())
                    })
            })
            .collect()
    }

    #[test]
    fn matches_the_definition_and_inverts() {
        for n in [1, 2, 4, 16, 64] {
            let data: Vec<Complex> = (0..n)
                .map(|i| Complex::new((i * 7 % 5) as f64, (i % 3) as f64 - 1.0))
                .collect();
            let mut transformed = data.clone();
            fft(&mut transformed, false).unwrap();
            for (fast, slow) in transformed.iter().zip(dft(&data)) {
                assert!(
                    (*fast - slow).norm() < 1e-9,
                    "{n}: {fast:?} against {slow:?}"
                );
            }
            fft(&mut transformed, true).unwrap();
            for (back, original) in transformed.iter().zip(&data) {
                assert!((back.scale(1.0 / n as f64) - *original).norm() < 1e-9);
            }
        }
    }

    #[test]
    fn transforms_a_grid_by_rows_and_columns() {
        // A single point at (x, y) = (1, 2) has a transform of unit magnitude everywhere,
        // with the phase of that shift.
        let n = 8;
        let mut grid = vec![Complex::default(); n * n];
        grid[2 * n + 1] = Complex::new(1.0, 0.0);
        fft2(&mut grid, n, false).unwrap();
        let (kx, ky) = (3, 5);
        let (x, y) = (1, 2);
        let angle = -2.0 * PI * (kx * x + ky * y) as f64 / n as f64;
        let expected = Complex::new(angle.cos(), angle.sin());
        assert!((grid[ky * n + kx] - expected).norm() < 1e-12);
        assert!(grid.iter().all(|value| (value.norm() - 1.0).abs() < 1e-12));
    }

    #[test]
    fn a_grid_matches_the_definition_along_both_axes_and_inverts() {
        // Not symmetric, so that rows and columns can't be taken for each other.
        let n = 16;
        let data: Vec<Complex> = (0..n * n)
            .map(|i| Complex::new(((i * 13) % 7) as f64, ((i / n) * (i % n) % 5) as f64))
            .collect();
        let mut fast = data.clone();
        fft2(&mut fast, n, false).unwrap();
        // The definition: each row's, then each column's.
        let rows: Vec<Complex> = data.chunks(n).flat_map(dft).collect();
        for x in 0..n {
            let column: Vec<Complex> = (0..n).map(|y| rows[y * n + x]).collect();
            for (y, slow) in dft(&column).into_iter().enumerate() {
                let value = fast[y * n + x];
                assert!(
                    (value - slow).norm() < 1e-9,
                    "({x}, {y}): {value:?} {slow:?}"
                );
            }
        }
        fft2(&mut fast, n, true).unwrap();
        for (back, original) in fast.iter().zip(&data) {
            assert!((back.scale(1.0 / (n * n) as f64) - *original).norm() < 1e-9);
        }
    }

    #[test]
    fn lengths_that_arent_powers_of_two_are_refused() {
        for n in [0, 3, 6, 12, 100] {
            let mut line = vec![Complex::default(); n];
            assert!(fft(&mut line, false).is_err(), "{n}");
        }
        let mut grid = vec![Complex::default(); 36];
        assert!(fft2(&mut grid, 6, false).is_err(), "6 × 6");
        let mut short = vec![Complex::default(); 63];
        let refused = fft2(&mut short, 8, false).unwrap_err();
        assert!(refused.message().contains("holds 64"), "{refused}");
    }
}
