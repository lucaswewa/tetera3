//! The corrections' tests, ported from Tetera's `correct.rs`; the images' and the bytes'
//! are new.

use super::*;
use crate::MosaicLayout;
use tetera_core::frame::BayerPattern;

fn layout(width: u32, height: u32) -> MosaicLayout {
    MosaicLayout {
        width,
        height,
        pattern: BayerPattern::Rggb,
        significant_bits: 12,
    }
}

/// A mosaic's sites, `width` across, as one channel.
fn sites(width: u32, values: Vec<u16>) -> Image<u16> {
    let height = values.len() as u32 / width;
    Image::new(width, height, 1, values).unwrap()
}

#[test]
fn dark_subtraction_clamps_at_zero() {
    let frame = sites(2, vec![100, 50, 0, 4_095]);
    let dark = sites(2, vec![40, 60, 0, 95]);
    let out = subtract(frame.view(), dark.view()).unwrap();
    assert_eq!(out.samples(), [60, 0, 0, 4_000]);
    let other = sites(4, vec![0; 4]);
    let err = subtract(frame.view(), other.view()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "the dark is 4 × 1 of 1 channel, but the frame is 2 × 2 of 1 channel"
    );
    let grey = Image::new(1, 1, 1, vec![9u8]).unwrap();
    let rgb = Image::new(1, 1, 3, vec![1u8, 2, 3]).unwrap();
    assert!(subtract(grey.view(), rgb.view()).is_err(), "by channels");
}

#[test]
fn dark_subtraction_reads_padded_rows_and_writes_into_them() {
    // Rows of 2 samples, 3 apart: the padding at the largest, so that reading it would show.
    let frame = ImageRef::new(2, 2, 1, 3, &[10u8, 20, 255, 30, 40]).unwrap();
    let dark = ImageRef::new(2, 2, 1, 3, &[1u8, 25, 255, 3, 4]).unwrap();
    let mut written = [7u8; 5];
    let out = ImageMut::new(2, 2, 1, 3, &mut written).unwrap();
    subtract_into(frame, dark, out).unwrap();
    assert_eq!(written, [9, 0, 7, 27, 36], "the padding left as it was");
}

#[test]
fn the_flat_fields_gains_even_out_each_channel() {
    // Red sites 1,000 and 500, the rest 2,000: red's mean is 750.
    let flat = sites(
        4,
        vec![1_000, 2_000, 500, 2_000, 2_000, 2_000, 2_000, 2_000],
    );
    let view = MosaicRef::new(layout(4, 2), 4, flat.samples()).unwrap();
    let gains = mosaic_gains(view).unwrap();
    // 750/1,000 = 0.75 and 750/500 = 1.5, in 1/4096ths; the greens and blue, 1.
    assert_eq!(
        gains.samples(),
        [3_072, 4_096, 6_144, 4_096, 4_096, 4_096, 4_096, 4_096]
    );
    let corrected = flatten(flat.view(), gains.view(), 4_095).unwrap();
    assert_eq!(
        corrected.samples(),
        [750, 2_000, 750, 2_000, 2_000, 2_000, 2_000, 2_000]
    );
}

#[test]
fn each_of_a_mosaics_four_sites_is_its_own_class_whatever_its_pattern() {
    // The two greens differ, as a sensor's do: each keeps its own mean.
    let flat = sites(2, vec![100, 200, 300, 400]);
    for pattern in [BayerPattern::Rggb, BayerPattern::Bggr, BayerPattern::Grbg] {
        let layout = MosaicLayout {
            pattern,
            ..layout(2, 2)
        };
        let gains = mosaic_gains(MosaicRef::new(layout, 2, flat.samples()).unwrap()).unwrap();
        assert_eq!(gains.samples(), [GAIN_ONE; 4], "{pattern:?}");
    }
}

#[test]
fn near_zero_flat_sites_keep_a_gain_of_one() {
    let gains_of = |values: Vec<u16>| {
        let flat = sites(8, values);
        let view = MosaicRef::new(layout(8, 8), 8, flat.samples()).unwrap();
        mosaic_gains(view)
    };
    // A dead red site, 0, and one at 4 % of the mean, among reds of 1,000.
    let mut values = vec![1_000u16; 8 * 8];
    values[0] = 0;
    values[2] = 40;
    let gains = gains_of(values).unwrap();
    assert_eq!(
        (gains.samples()[0], gains.samples()[2]),
        (GAIN_ONE, GAIN_ONE)
    );
    // At 6 % of the mean, a site is corrected: 941.25 / 60 = 15.6875, in 1/4096ths.
    let mut values = vec![1_000u16; 8 * 8];
    values[0] = 60;
    assert_eq!(gains_of(values).unwrap().samples()[0], 64_256);
    // At 5.3 %, its gain, 18.8, is past the largest a gain holds, just under 16.
    let mut values = vec![1_000u16; 8 * 8];
    values[0] = 50;
    assert_eq!(gains_of(values).unwrap().samples()[0], u16::MAX);
    let err = gains_of(vec![0; 64]).unwrap_err();
    assert_eq!(
        err.to_string(),
        "the flat's red samples are dark, a mean of 0.00: it can't even out a frame"
    );
}

#[test]
fn the_flat_field_rounds_halves_up_and_clamps_to_the_frames_full_scale() {
    let gains = sites(2, vec![6_144, 2_048, 8_192, 4_096]);
    let frame = sites(2, vec![1_000, 3, 4_000, 7]);
    let out = flatten(frame.view(), gains.view(), 4_095).unwrap();
    // 1.5 × 3 / 3 = 1.5 rounds up to 2; 8,000 is held at 4,095.
    assert_eq!(out.samples(), [1_500, 2, 4_095, 7]);
    // The largest product, 65,535 × 65,535, and its half, fit 32 bits.
    let most = sites(1, vec![u16::MAX]);
    let all = sites(1, vec![u16::MAX]);
    let out = flatten(most.view(), all.view(), u32::from(u16::MAX)).unwrap();
    assert_eq!(out.samples(), [u16::MAX]);
    let small = sites(2, vec![1; 8]);
    assert!(
        flatten(small.view(), gains.view(), 4_095).is_err(),
        "by size"
    );
}

#[test]
fn an_images_channels_are_each_its_own_class_in_bytes_and_in_words() {
    // Two RGB pixels: red 100 and 255, green 200 twice, blue 50 and 150.
    let flat = Image::new(2, 1, 3, vec![100u8, 200, 50, 255, 200, 150]).unwrap();
    let gains = image_gains(flat.view()).unwrap();
    // Red's mean 177.5, green's 200, blue's 100.
    let expect = |mean: f64, v: f64| (mean / v * 4_096.0).round() as u16;
    assert_eq!(
        gains.samples(),
        [
            expect(177.5, 100.0),
            GAIN_ONE,
            expect(100.0, 50.0),
            expect(177.5, 255.0),
            GAIN_ONE,
            expect(100.0, 150.0),
        ]
    );
    // Red's gains are rounded to 1/4096ths, so red comes to 177.99, which is 177.
    let even = flatten(flat.view(), gains.view(), 255).unwrap();
    assert_eq!(even.samples(), [177, 200, 100, 177, 200, 100]);
    let grey = Image::new(2, 1, 1, vec![1_000u16, 3_000]).unwrap();
    let gains = image_gains(grey.view()).unwrap();
    assert_eq!(gains.samples(), [8_192, 2_731]);
    let dark = Image::new(1, 1, 3, vec![0u16, 5, 5]).unwrap();
    let err = image_gains(dark.view()).unwrap_err();
    assert!(
        err.message().starts_with("the flat's red samples are dark"),
        "{err}"
    );
}

/// A frame of an even field of `level` electrons, through a sensor with an offset that
/// differs from site to site, vignetting and unequal colours, `width × height`, 12 bits.
fn exposed(width: u32, height: u32, level: f64, light: bool) -> Image<u16> {
    let response = [0.8, 1.0, 1.0, 0.6];
    let (cx, cy) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
    let samples = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let offset = 150.0 + f64::from((x * 7 + y * 13) % 23);
            let r2 = ((f64::from(x) - cx) / cx).powi(2) + ((f64::from(y) - cy) / cy).powi(2);
            let shade = 1.0 - 0.35 * r2 / 2.0;
            let class = ((y % 2) * 2 + x % 2) as usize;
            let signal = if light {
                level * shade * response[class]
            } else {
                0.0
            };
            (offset + signal).round().min(4_095.0) as u16
        })
        .collect();
    Image::new(width, height, 1, samples).unwrap()
}

#[test]
fn dark_and_flat_leave_an_even_field_flat_within_a_percent() {
    let (w, h) = (96, 64);
    let dark = exposed(w, h, 0.0, false);
    let raw = exposed(w, h, 3_000.0, true);
    let flat_raw = exposed(w, h, 3_400.0, true);
    let flat = subtract(flat_raw.view(), dark.view()).unwrap();
    let gains = mosaic_gains(MosaicRef::new(layout(w, h), w as usize, flat.samples()).unwrap());
    let gains = gains.unwrap();
    let before = subtract(raw.view(), dark.view()).unwrap();
    let corrected = flatten(before.view(), gains.view(), 4_095).unwrap();
    for class in 0..4u32 {
        let values = |image: &Image<u16>| -> Vec<f64> {
            (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .filter(|(x, y)| (y % 2) * 2 + x % 2 == class)
                .map(|(x, y)| f64::from(image.row(y)[x as usize]))
                .collect()
        };
        let spread = |v: &[f64]| {
            let mean = v.iter().sum::<f64>() / v.len() as f64;
            v.iter()
                .map(|x| (x - mean).abs() / mean)
                .fold(0.0, f64::max)
        };
        assert!(
            spread(&values(&before)) > 0.1,
            "class {class}: vignetted first"
        );
        let after = spread(&values(&corrected));
        assert!(after < 0.01, "class {class}: {after:.4}");
    }
}
