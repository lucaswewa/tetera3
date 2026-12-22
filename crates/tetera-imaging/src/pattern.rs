//! A test pattern with a known answer, and how close an image comes to it: the peak
//! signal-to-noise ratio. And Gaussian noise of a known deviation that repeats with its seed,
//! for tests of what follows.

use crate::image::{Image, ImageRef, Integer};
use rayon::prelude::*;
use std::f64::consts::{PI, TAU};
use tetera_core::{Error, Result};

/// `values` with Gaussian noise of standard deviation `sigma` added, rounded and clamped to
/// `0..=max`: the same `seed`, the same noise. A xorshift generator and the Box–Muller
/// transform, so tests need no dependency.
pub fn noisy(values: &[u16], sigma: f64, max: u16, seed: u64) -> Vec<u16> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        // 53 bits in (0, 1]: never 0, so the logarithm is defined.
        ((state >> 11) as f64 + 1.0) / (1u64 << 53) as f64
    };
    values
        .iter()
        .map(|&v| {
            let gauss = (-2.0 * uniform().ln()).sqrt() * (TAU * uniform()).cos();
            sigma
                .mul_add(gauss, f64::from(v))
                .round()
                .clamp(0.0, f64::from(max)) as u16
        })
        .collect()
}

/// The finest stripes of the zone plate, in cycles a pixel: half the Bayer mosaic's
/// Nyquist limit for red and blue, so that every method can follow them, some better.
const FINEST: f64 = 0.125;

/// Colour bars at 75 %: white, yellow, cyan, green, magenta, red, blue, black.
const BARS: [[f64; 3]; 8] = [
    [0.75, 0.75, 0.75],
    [0.75, 0.75, 0.0],
    [0.0, 0.75, 0.75],
    [0.0, 0.75, 0.0],
    [0.75, 0.0, 0.75],
    [0.75, 0.0, 0.0],
    [0.0, 0.0, 0.75],
    [0.0, 0.0, 0.0],
];

fn hsv(hue: f64, saturation: f64, value: f64) -> [f64; 3] {
    let h = hue.rem_euclid(1.0) * 6.0;
    let f = h - h.floor();
    let (p, q, t) = (
        value * (1.0 - saturation),
        value * (1.0 - saturation * f),
        value * (1.0 - saturation * (1.0 - f)),
    );
    match h as u32 {
        0 => [value, t, p],
        1 => [q, value, p],
        2 => [p, value, t],
        3 => [p, q, value],
        4 => [t, p, value],
        _ => [value, p, q],
    }
}

/// A `width × height` RGB test pattern in values of `significant_bits` bits:
///
/// - **the top third:** hues across, brightness down, all smooth;
/// - **the middle third:** a grey zone plate, whose rings grow finer outwards to an eighth of
///   a cycle a pixel: fine detail, where demosaicing errs most;
/// - **the bottom third:** eight colour bars with sharp edges, under fine diagonal ripples.
///
/// The same arguments always give the same pattern.
pub fn test_pattern(width: u32, height: u32, significant_bits: u8) -> Image<u16> {
    let max = f64::from(u16::MAX >> (16 - significant_bits.clamp(1, 16)));
    let (w, h) = (f64::from(width), f64::from(height));
    let (cx, cy) = (w / 2.0, h / 2.0);
    let radius = (w / 2.0).min(h / 6.0).max(1.0);
    let pixel = |x: u32, y: u32| {
        let (fx, fy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        let rgb = if fy < h / 3.0 {
            hsv(fx / w, 0.8, 0.25 + 0.75 * fy / (h / 3.0))
        } else if fy < 2.0 * h / 3.0 {
            let r = (fx - cx).hypot(fy - cy);
            let phase = if r <= radius {
                PI * FINEST * r * r / radius
            } else {
                PI * FINEST * radius + TAU * FINEST * (r - radius)
            };
            [0.5 + 0.4 * phase.cos(); 3]
        } else {
            let bar = BARS[((fx / w * 8.0) as usize).min(7)];
            let ripple = 0.8 + 0.2 * (TAU * (fx + fy) / 12.0).sin();
            bar.map(|c| c * ripple + 0.1)
        };
        rgb.map(|c| (c.clamp(0.0, 1.0) * max).round() as u16)
    };
    let mut image = Image::zeroed(width, height, 3).expect("a test pattern of a size to hold");
    image.view_mut().par_rows().for_each(|(y, row)| {
        for (x, out) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            *out = pixel(x as u32, y);
        }
    });
    image
}

/// The peak signal-to-noise ratio of `actual` against `expected`, in decibels, for values up
/// to `max`: `10 log10(max² / mean squared error)`, over every sample. Infinite when the two
/// are the same.
///
/// The squared errors are summed as integers, so the result doesn't depend on how the work
/// is split.
pub fn psnr<T: Integer>(
    expected: ImageRef<'_, T>,
    actual: ImageRef<'_, T>,
    max: u16,
) -> Result<f64> {
    let shape = |i: &ImageRef<'_, T>| (i.width(), i.height(), i.channels());
    let (e, a) = (shape(&expected), shape(&actual));
    if e != a || e.0 == 0 || e.1 == 0 {
        return Err(Error::invalid_argument(format!(
            "PSNR needs two images of one shape, not {} × {} × {} and {} × {} × {}",
            e.0, e.1, e.2, a.0, a.1, a.2
        )));
    }
    // At most 2^32 squares of under 2^32 each: no u64 overflows for any image of 2^32
    // samples or fewer.
    let squares: u64 = (0..e.1)
        .into_par_iter()
        .map(|y| {
            expected
                .row(y)
                .iter()
                .zip(actual.row(y))
                .map(|(&e, &a)| {
                    let (e, a): (u32, u32) = (e.into(), a.into());
                    let d = u64::from(e.abs_diff(a));
                    d * d
                })
                .sum::<u64>()
        })
        .sum();
    let samples = e.0 as f64 * e.1 as f64 * f64::from(e.2);
    let mse = squares as f64 / samples;
    Ok(10.0 * (f64::from(max).powi(2) / mse).log10())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn at(image: &Image<u16>, x: u32, y: u32) -> [u16; 3] {
        image.pixel(x, y).unwrap().try_into().unwrap()
    }

    #[test]
    fn the_pattern_has_its_three_bands_in_range() {
        let image = test_pattern(96, 60, 12);
        assert_eq!(
            (image.width(), image.height(), image.channels()),
            (96, 60, 3)
        );
        assert!(image.samples().iter().all(|&v| v <= 4_095));
        assert_eq!(image, test_pattern(96, 60, 12), "the same every time");
        // The top band is saturated colour: its channels differ.
        let [r, g, b] = at(&image, 10, 15);
        assert!(r != g || g != b, "{r} {g} {b}");
        // The middle band is grey.
        let [r, g, b] = at(&image, 70, 30);
        assert!(r == g && g == b, "{r} {g} {b}");
        // The bottom band's first bar is grey too, and its sixth red.
        let [r, g, b] = at(&image, 2, 50);
        assert!(r == g && g == b && r > 1_000, "{r} {g} {b}");
        let [r, g, b] = at(&image, 66, 50);
        assert!(r > g && g == b, "{r} {g} {b}");
        let sixteen = test_pattern(8, 6, 16);
        assert!(
            sixteen.samples().iter().any(|&v| v > 4_095),
            "16 bits use their range"
        );
        let one = test_pattern(8, 6, 1);
        assert!(one.samples().iter().all(|&v| v <= 1));
        let none = test_pattern(0, 5, 12);
        assert_eq!(
            (none.width(), none.height(), none.samples().len()),
            (0, 5, 0)
        );
    }

    #[test]
    fn the_zone_plate_is_finer_outwards() {
        // Along the middle row from the centre, count the crossings of mid-grey in two
        // stretches of equal length: the outer one has more.
        let image = test_pattern(600, 600, 12);
        let row: Vec<f64> = (0..600)
            .map(|x| f64::from(at(&image, x, 299)[1]) - 2_048.0)
            .collect();
        let crossings = |range: std::ops::Range<usize>| {
            row[range]
                .windows(2)
                .filter(|w| w[0].signum() != w[1].signum())
                .count()
        };
        let (inner, outer) = (crossings(300..350), crossings(350..400));
        assert!(outer > inner, "{inner} inner, {outer} outer");
    }

    #[test]
    fn hues_turn_through_the_colours() {
        // Hues that are exact in binary, one in each sixth of the turn but two.
        assert_eq!(hsv(0.0, 1.0, 1.0), [1.0, 0.0, 0.0]);
        assert_eq!(hsv(0.125, 1.0, 1.0), [1.0, 0.75, 0.0]);
        assert_eq!(hsv(0.25, 1.0, 1.0), [0.5, 1.0, 0.0]);
        assert_eq!(hsv(0.5, 1.0, 1.0), [0.0, 1.0, 1.0]);
        assert_eq!(hsv(0.75, 1.0, 1.0), [0.5, 0.0, 1.0]);
        assert_eq!(hsv(0.875, 1.0, 1.0), [1.0, 0.0, 0.75]);
        assert_eq!(hsv(1.0, 1.0, 1.0), hsv(0.0, 1.0, 1.0), "a full turn");
        assert_eq!(hsv(0.3, 0.0, 0.5), [0.5, 0.5, 0.5], "no saturation is grey");
    }

    #[test]
    fn the_pattern_is_pinned() {
        // Its sum, and a sum weighted by position, recorded in Tetera when it was made: the
        // PSNRs in the notes are against this pattern. `sin`, `cos` and `hypot` are within
        // an ulp on any platform, and a value rounds differently only at an exact half.
        let image = test_pattern(97, 61, 12);
        let sum: u64 = image.samples().iter().map(|&v| u64::from(v)).sum();
        let weighted: u64 = image
            .samples()
            .iter()
            .enumerate()
            .map(|(i, &v)| (i as u64 + 1) * u64::from(v))
            .sum();
        assert_eq!((sum, weighted), (30_884_548, 283_145_247_989));
        assert_eq!(at(&image, 48, 30), [3_686, 3_686, 3_686]);
        assert_eq!(at(&image, 5, 5), [1_854, 876, 371]);
        assert_eq!(at(&image, 90, 55), [410, 410, 410]);
        // Tall and narrow, the zone plate's radius is half the width, not a sixth of the
        // height.
        let tall = test_pattern(12, 120, 12);
        let sum: u64 = tall.samples().iter().map(|&v| u64::from(v)).sum();
        assert_eq!(sum, 7_476_267);
    }

    #[test]
    fn noise_has_its_standard_deviation_and_repeats_with_its_seed() {
        let clean = vec![2_000u16; 20_000];
        let a = noisy(&clean, 50.0, 4_095, 1);
        assert_eq!(a, noisy(&clean, 50.0, 4_095, 1), "the same seed");
        assert_ne!(a, noisy(&clean, 50.0, 4_095, 2), "another seed");
        let mean = a.iter().map(|&v| f64::from(v)).sum::<f64>() / a.len() as f64;
        let sd = (a
            .iter()
            .map(|&v| (f64::from(v) - mean).powi(2))
            .sum::<f64>()
            / a.len() as f64)
            .sqrt();
        assert!(
            (mean - 2_000.0).abs() < 1.5 && (sd - 50.0).abs() < 1.5,
            "mean {mean:.2}, σ {sd:.2}"
        );
        let clamped = noisy(&[0, 4_095], 1_000.0, 4_095, 3);
        assert!(clamped.iter().all(|&v| v <= 4_095));
        assert_eq!(noisy(&[7, 8], 0.0, 4_095, 4), [7, 8], "no noise");
        // Pinned: tests and examples quote PSNRs of this noise.
        assert_eq!(
            noisy(&[2_000; 6], 50.0, 4_095, 1),
            [1978, 2023, 1921, 2030, 1975, 2053]
        );
    }

    #[test]
    fn psnr_follows_the_mean_squared_error() {
        let a = Image::new(2, 1, 1, vec![100u16, 200]).unwrap();
        assert_eq!(psnr(a.view(), a.view(), 255).unwrap(), f64::INFINITY);
        let b = Image::new(2, 1, 1, vec![110u16, 200]).unwrap();
        // MSE = 10² / 2 = 50; 10 log10(255² / 50) ≈ 31.14 dB.
        let db = psnr(a.view(), b.view(), 255).unwrap();
        assert!(
            (db - 10.0 * (255.0f64 * 255.0 / 50.0).log10()).abs() < 1e-12,
            "{db}"
        );
        assert!((db - 31.1411).abs() < 1e-3, "{db}");
        assert_eq!(psnr(b.view(), a.view(), 255).unwrap(), db, "symmetric");
        let c = Image::new(1, 2, 1, vec![100u16, 200]).unwrap();
        let err = psnr(a.view(), c.view(), 255).unwrap_err();
        assert_eq!(
            err.to_string(),
            "PSNR needs two images of one shape, not 2 × 1 × 1 and 1 × 2 × 1"
        );
        let empty = Image::new(0, 0, 3, Vec::<u16>::new()).unwrap();
        assert!(psnr(empty.view(), empty.view(), 255).is_err());
        // The padding isn't compared, and bytes work as words do.
        let padded = Image::with_stride(2, 1, 1, 5, vec![110u16, 200, 9, 9, 9]).unwrap();
        assert_eq!(psnr(a.view(), padded.view(), 255).unwrap(), db);
        let bytes = (a.map(|v| v as u8), b.map(|v| v as u8));
        assert_eq!(psnr(bytes.0.view(), bytes.1.view(), 255).unwrap(), db);
        let worst = Image::new(2, 1, 1, vec![u16::MAX, 0]).unwrap();
        let none = Image::new(2, 1, 1, vec![0u16, u16::MAX]).unwrap();
        assert_eq!(
            psnr(worst.view(), none.view(), u16::MAX).unwrap(),
            0.0,
            "all wrong"
        );
    }

    proptest! {
        #[test]
        fn psnr_is_symmetric_and_the_mean_squared_error_in_decibels(
            pairs in proptest::collection::vec((0u16..4_096, 0u16..4_096), 1..200),
        ) {
            let (a, b): (Vec<u16>, Vec<u16>) = pairs.iter().copied().unzip();
            let n = pairs.len() as u32;
            let (a, b) = (Image::new(n, 1, 1, a).unwrap(), Image::new(n, 1, 1, b).unwrap());
            let db = psnr(a.view(), b.view(), 4_095).unwrap();
            prop_assert_eq!(db, psnr(b.view(), a.view(), 4_095).unwrap());
            let mse = pairs
                .iter()
                .map(|&(x, y)| (f64::from(x) - f64::from(y)).powi(2))
                .sum::<f64>()
                / f64::from(n);
            let expected = 10.0 * (4_095.0f64.powi(2) / mse).log10();
            prop_assert!(db == expected || (db - expected).abs() < 1e-9, "{} for {}", db, expected);
        }

        #[test]
        fn the_pattern_holds_its_bits_at_any_size_and_repeats(
            width in 1u32..80, height in 1u32..60, bits in 1u8..=16,
        ) {
            let image = test_pattern(width, height, bits);
            prop_assert_eq!((image.width(), image.height(), image.channels()), (width, height, 3));
            let max = u16::MAX >> (16 - bits);
            prop_assert!(image.samples().iter().all(|&v| v <= max), "within {} bits", bits);
            prop_assert_eq!(&image, &test_pattern(width, height, bits));
        }
    }
}
