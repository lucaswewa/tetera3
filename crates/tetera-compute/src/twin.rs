//! The twin harness (ADR-0017): every CUDA kernel has a CPU twin, and the two, run on the
//! same input, must agree bit for bit or within a stated bound. [`compare`] measures how far
//! apart two results are and where; [`Comparison::check`] turns a disagreement into an error
//! that says so. `cuda_or_skip!()` gives a test the GPU, or skips it when `TETERA_CUDA=1`
//! isn't set (CLAUDE.md, "Tests").
//!
//! A kernel and its twin, compared:
//!
//! ```
//! use tetera_compute::twin::{Tolerance, compare};
//!
//! let cpu = [1.0f32, 2.0, 3.0];
//! let gpu = [1.0f32, 2.0, 3.5];
//! let exact = compare(&cpu, &gpu, Tolerance::EXACT)?;
//! assert_eq!((exact.beyond, exact.worst.unwrap().index), (1, 2));
//! assert!(exact.check().is_err());
//! assert!(compare(&cpu, &gpu, Tolerance::absolute(0.5))?.check().is_ok());
//! # Ok::<(), tetera_core::Error>(())
//! ```

use std::fmt;
use tetera_core::{Error, Result};

mod sealed {
    pub trait Sealed {}
    impl Sealed for u8 {}
    impl Sealed for u16 {}
    impl Sealed for u32 {}
    impl Sealed for i8 {}
    impl Sealed for i16 {}
    impl Sealed for i32 {}
    impl Sealed for f32 {}
    impl Sealed for f64 {}
}

/// A value a kernel and its twin give: an integer of up to 32 bits, or a float.
pub trait Twin: sealed::Sealed + Copy {
    /// It, as a number.
    fn value(self) -> f64;
    /// Its bits.
    fn bits(self) -> u64;
}

macro_rules! integer_twin {
    ($($t:ty),*) => {$(
        impl Twin for $t {
            fn value(self) -> f64 {
                f64::from(self)
            }
            fn bits(self) -> u64 {
                // An integer's bits are its value: two's complement, sign-extended.
                i64::from(self) as u64
            }
        }
    )*};
}

integer_twin!(u8, u16, u32, i8, i16, i32);

impl Twin for f32 {
    fn value(self) -> f64 {
        f64::from(self)
    }
    fn bits(self) -> u64 {
        u64::from(self.to_bits())
    }
}

impl Twin for f64 {
    fn value(self) -> f64 {
        self
    }
    fn bits(self) -> u64 {
        self.to_bits()
    }
}

/// How far a CUDA result may be from its CPU twin: `|actual − expected|` at most
/// `absolute + relative × |expected|`. With both 0, [`Tolerance::EXACT`], the two must be
/// the same bits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tolerance {
    /// The difference allowed whatever the value.
    pub absolute: f64,
    /// The difference allowed as a fraction of the expected value.
    pub relative: f64,
}

impl Tolerance {
    /// No difference at all: bit for bit, so `-0.0` isn't `0.0`. A NaN matches any NaN,
    /// whatever its payload: the CPU and the GPU make NaNs of different bits.
    pub const EXACT: Self = Self {
        absolute: 0.0,
        relative: 0.0,
    };

    /// A difference of at most `absolute`.
    pub const fn absolute(absolute: f64) -> Self {
        Self {
            absolute,
            relative: 0.0,
        }
    }

    /// A difference of at most `relative` × the expected value.
    pub const fn relative(relative: f64) -> Self {
        Self {
            absolute: 0.0,
            relative,
        }
    }

    /// Whether it asks for the same bits.
    pub fn is_exact(&self) -> bool {
        self.absolute == 0.0 && self.relative == 0.0
    }

    /// Whether `actual` is close enough to `expected`. NaN matches only NaN; an infinity
    /// matches only the same infinity, whatever the tolerance.
    pub fn allows<T: Twin>(&self, expected: T, actual: T) -> bool {
        let (e, a) = (expected.value(), actual.value());
        if e.is_nan() || a.is_nan() {
            return e.is_nan() && a.is_nan();
        }
        if self.is_exact() {
            return expected.bits() == actual.bits();
        }
        if e == a {
            return true;
        }
        // Otherwise an infinity is never close: a relative tolerance of an infinity would be
        // infinite, and allow anything.
        if !(e.is_finite() && a.is_finite()) {
            return false;
        }
        (a - e).abs() <= self.absolute + self.relative * e.abs()
    }
}

impl fmt::Display for Tolerance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.absolute, self.relative) {
            (0.0, 0.0) => f.write_str("bit for bit"),
            (a, 0.0) => write!(f, "within {a:e}"),
            (0.0, r) => write!(f, "within {r:e} of the value"),
            (a, r) => write!(f, "within {a:e} and {r:e} of the value"),
        }
    }
}

/// The value where two results are furthest apart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Worst {
    /// Its index.
    pub index: usize,
    /// The CPU's value.
    pub expected: f64,
    /// The GPU's value.
    pub actual: f64,
}

/// How two results compare.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// How many values were compared.
    pub len: usize,
    /// How many are beyond the tolerance.
    pub beyond: usize,
    /// The tolerance they were held to.
    pub tolerance: Tolerance,
    /// Where they are furthest apart, if they differ anywhere.
    pub worst: Option<Worst>,
    /// The first value beyond the tolerance, if any is.
    pub first: Option<Worst>,
}

impl Comparison {
    /// Whether every value is within the tolerance.
    pub fn passes(&self) -> bool {
        self.beyond == 0
    }

    /// It, if every value is within the tolerance; otherwise an error that describes it.
    pub fn check(self) -> Result<Self> {
        if self.passes() {
            Ok(self)
        } else {
            Err(Error::internal(format!(
                "a kernel and its twin disagree: {self}"
            )))
        }
    }
}

impl fmt::Display for Comparison {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} values, {} beyond the tolerance ({})",
            self.len, self.beyond, self.tolerance
        )?;
        if let Some(w) = self.first.filter(|first| Some(*first) != self.worst) {
            write!(
                f,
                "; the first is at {} ({} on the CPU, {} on CUDA)",
                w.index, w.expected, w.actual
            )?;
        }
        match self.worst {
            None => write!(f, "; identical"),
            Some(w) => write!(
                f,
                "; the largest difference is {:e} at {} ({} on the CPU, {} on CUDA)",
                difference(w.expected, w.actual),
                w.index,
                w.expected,
                w.actual
            ),
        }
    }
}

/// How far apart two values are: infinite where only one is NaN, 0 where both are.
fn difference(e: f64, a: f64) -> f64 {
    match (e.is_nan(), a.is_nan()) {
        (true, true) => 0.0,
        (true, false) | (false, true) => f64::INFINITY,
        (false, false) if e == a => 0.0,
        (false, false) => (a - e).abs(),
    }
}

/// How far `actual` (CUDA's) is from `expected` (the CPU twin's), value by value.
pub fn compare<T: Twin>(expected: &[T], actual: &[T], tolerance: Tolerance) -> Result<Comparison> {
    if expected.len() != actual.len() {
        return Err(Error::invalid_argument(format!(
            "twins of different lengths: {} on the CPU, {} on CUDA",
            expected.len(),
            actual.len()
        )));
    }
    let mut comparison = Comparison {
        len: expected.len(),
        beyond: 0,
        tolerance,
        worst: None,
        first: None,
    };
    let mut largest = 0.0f64;
    for (index, (&e, &a)) in expected.iter().zip(actual).enumerate() {
        let here = Worst {
            index,
            expected: e.value(),
            actual: a.value(),
        };
        if !tolerance.allows(e, a) {
            comparison.beyond += 1;
            comparison.first.get_or_insert(here);
        }
        let same = (here.expected.is_nan() && here.actual.is_nan()) || e.bits() == a.bits();
        if !same {
            // Bits apart but equal, as 0.0 and -0.0 are, still count, as the least.
            let d = difference(here.expected, here.actual);
            if comparison.worst.is_none() || d > largest {
                largest = d;
                comparison.worst = Some(here);
            }
        }
    }
    Ok(comparison)
}

/// The GPU for a test, or `None` when `TETERA_CUDA=1` isn't set. With it set, a device that
/// won't start fails the test: the switch promises one. Its kernels are cached in the
/// temporary folder's `tetera-compute-tests`, which every test process shares.
pub fn gpu_for_tests() -> Option<crate::CudaBackend> {
    if !crate::select::cuda_tests_enabled() {
        return None;
    }
    let cache = std::env::temp_dir()
        .join("tetera-compute-tests")
        .join("kernels");
    let gpu = crate::CudaBackend::new(0, &cache);
    Some(gpu.unwrap_or_else(|e| panic!("TETERA_CUDA=1 promises a working CUDA device 0: {e}")))
}

/// The GPU for a test, or a note and a return when `TETERA_CUDA=1` isn't set.
#[macro_export]
macro_rules! cuda_or_skip {
    () => {
        match $crate::twin::gpu_for_tests() {
            Some(gpu) => gpu,
            None => {
                eprintln!("skipped: set TETERA_CUDA=1 to run CUDA tests");
                return;
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_results_pass_exactly() {
        let c = compare(
            &[1.0f32, 2.0, f32::NAN],
            &[1.0, 2.0, f32::NAN],
            Tolerance::EXACT,
        )
        .unwrap();
        assert!(c.passes());
        assert_eq!((c.len, c.beyond, c.worst, c.first), (3, 0, None, None));
        assert_eq!(
            c.clone().check().unwrap(),
            c,
            "a comparison that passes is given back"
        );
        assert_eq!(
            c.to_string(),
            "3 values, 0 beyond the tolerance (bit for bit); identical"
        );
    }

    #[test]
    fn a_difference_beyond_the_tolerance_fails_and_is_located() {
        let c = compare(
            &[0u16, 10, 20, 30],
            &[0, 11, 20, 27],
            Tolerance::absolute(1.0),
        )
        .unwrap();
        assert!(!c.passes());
        assert_eq!(c.beyond, 1, "11 for 10 is within 1; 27 for 30 isn't");
        let worst = Worst {
            index: 3,
            expected: 30.0,
            actual: 27.0,
        };
        assert_eq!((c.worst, c.first), (Some(worst), Some(worst)));
        assert_eq!(
            c.to_string(),
            "4 values, 1 beyond the tolerance (within 1e0); the largest difference is 3e0 at 3 \
             (30 on the CPU, 27 on CUDA)"
        );
        let err = c.check().unwrap_err();
        assert_eq!(err.kind(), tetera_core::ErrorKind::Internal);
        assert!(
            err.to_string()
                .starts_with("a kernel and its twin disagree: 4 values, 1 beyond"),
            "{err}"
        );
    }

    #[test]
    fn the_first_beyond_is_told_when_it_isnt_the_worst() {
        let c = compare(&[0i32, 0, 0], &[2, 0, -9], Tolerance::absolute(1.0)).unwrap();
        assert_eq!((c.first.unwrap().index, c.worst.unwrap().index), (0, 2));
        assert!(
            c.to_string()
                .contains("; the first is at 0 (0 on the CPU, 2 on CUDA); the largest"),
            "{c}"
        );
    }

    /// The harness's own off by one: a twin, on the CPU, whose loop stops a value short, and
    /// another that reads its neighbour. The harness must catch each and say where.
    #[test]
    fn a_twin_off_by_one_is_caught() {
        let input: Vec<u16> = (0..1_000).map(|i| (i * 7 % 4_096) as u16).collect();
        let right: Vec<f32> = input.iter().map(|&s| f32::from(s) * 0.5).collect();
        let mut short = vec![0.0f32; input.len()];
        for i in 0..input.len() - 1 {
            short[i] = f32::from(input[i]) * 0.5;
        }
        let c = compare(&right, &short, Tolerance::EXACT).unwrap();
        assert_eq!((c.beyond, c.first.unwrap().index), (1, 999), "{c}");
        let shifted: Vec<f32> = (0..input.len())
            .map(|i| f32::from(input[(i + 1) % input.len()]) * 0.5)
            .collect();
        let c = compare(&right, &shifted, Tolerance::absolute(1.0)).unwrap();
        assert!(c.beyond > 900 && c.first.unwrap().index == 0, "{c}");
    }

    #[test]
    fn exact_means_the_same_bits() {
        let c = compare(&[0.0f32, 1.0], &[-0.0, 1.0], Tolerance::EXACT).unwrap();
        assert_eq!(c.beyond, 1, "-0 isn't 0, bit for bit");
        assert_eq!(
            c.worst.unwrap().index,
            0,
            "a sign apart is still a difference"
        );
        assert!(
            compare(&[0.0f32], &[-0.0], Tolerance::absolute(1e-9))
                .unwrap()
                .passes(),
            "but within any bound"
        );
        let quiet = f32::NAN;
        let other = f32::from_bits(0x7fff_ffff);
        assert_ne!(quiet.to_bits(), other.to_bits());
        assert!(
            compare(&[quiet], &[other], Tolerance::EXACT)
                .unwrap()
                .passes(),
            "a NaN matches any NaN"
        );
        assert!(
            compare(&[-1i8, 127], &[-1, 127], Tolerance::EXACT)
                .unwrap()
                .passes()
        );
        assert!(!Tolerance::EXACT.allows(1.0, 1.0 + f64::EPSILON));
        assert!(Tolerance::EXACT.is_exact() && !Tolerance::absolute(1e-30).is_exact());
    }

    #[test]
    fn the_worst_is_the_largest_difference_even_within_the_tolerance() {
        let c = compare(&[1.0f64, 2.0], &[1.5, 2.25], Tolerance::absolute(1.0)).unwrap();
        assert!(c.passes());
        assert_eq!(c.worst.unwrap().index, 0);
        let first_of_equals =
            compare(&[1.0f64, 2.0], &[1.5, 2.5], Tolerance::absolute(1.0)).unwrap();
        assert_eq!(first_of_equals.worst.unwrap().index, 0);
    }

    #[test]
    fn tolerances_add_their_absolute_and_relative_parts() {
        let t = Tolerance {
            absolute: 0.5,
            relative: 0.01,
        };
        assert!(t.allows(100.0, 101.5), "0.5 + 1% of 100");
        assert!(!t.allows(100.0, 101.6));
        assert!(
            t.allows(-100.0, -101.5),
            "the relative part uses the magnitude"
        );
        assert!(Tolerance::relative(0.1).allows(10.0, 11.0));
        assert!(!Tolerance::relative(0.1).allows(10.0, 11.01));
        assert!(Tolerance::absolute(0.0).allows(3.0, 3.0));
        assert_eq!(t.to_string(), "within 5e-1 and 1e-2 of the value");
        assert_eq!(
            Tolerance::relative(0.1).to_string(),
            "within 1e-1 of the value"
        );
    }

    #[test]
    fn nan_and_infinity_match_only_themselves() {
        let wide = Tolerance::absolute(1e300);
        assert!(wide.allows(f64::NAN, f64::NAN));
        assert!(!wide.allows(f64::NAN, 0.0) && !wide.allows(0.0, f64::NAN));
        assert!(wide.allows(f64::INFINITY, f64::INFINITY));
        assert!(!wide.allows(f64::INFINITY, f64::NEG_INFINITY));
        assert!(!wide.allows(f64::INFINITY, 1e300));
        let relative = Tolerance::relative(0.5);
        assert!(relative.allows(f64::INFINITY, f64::INFINITY));
        assert!(
            !relative.allows(f64::INFINITY, 1e300),
            "half of infinity is no limit"
        );
        assert!(!relative.allows(f64::INFINITY, f64::NEG_INFINITY));
        assert!(!relative.allows(f64::NAN, 1.0) && !relative.allows(1.0, f64::NAN));
        assert!(Tolerance::EXACT.allows(f64::INFINITY, f64::INFINITY));
        let c = compare(
            &[1.0f32, f32::NAN],
            &[f32::NAN, f32::NAN],
            Tolerance::absolute(10.0),
        )
        .unwrap();
        assert_eq!(c.beyond, 1);
        let worst = c.worst.unwrap();
        assert_eq!(worst.index, 0);
        assert!(worst.actual.is_nan());
    }

    #[test]
    fn a_nan_against_a_number_is_the_worst_difference() {
        let c = compare(&[1.0f64, 2.0], &[1.5, f64::NAN], Tolerance::absolute(1.0)).unwrap();
        assert_eq!(c.beyond, 1);
        assert_eq!(c.worst.unwrap().index, 1, "after a finite difference too");
    }

    #[test]
    fn the_switch_decides_whether_cuda_tests_get_a_gpu() {
        let gpu = gpu_for_tests();
        assert_eq!(gpu.is_some(), crate::select::cuda_tests_enabled());
    }

    #[test]
    fn results_of_different_lengths_cant_be_compared() {
        let err = compare(&[1u16, 2], &[1], Tolerance::EXACT).unwrap_err();
        assert_eq!(
            err.to_string(),
            "twins of different lengths: 2 on the CPU, 1 on CUDA"
        );
    }
}
