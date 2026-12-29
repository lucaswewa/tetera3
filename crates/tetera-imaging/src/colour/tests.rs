//! The white balance and the colour matrix: each sample's colour by the pattern or the
//! channel, the arithmetic by its definition on padded rows, the clamps and the refusals.

use super::*;
use tetera_core::frame::BayerPattern;

const PATTERNS: [BayerPattern; 4] = [
    BayerPattern::Rggb,
    BayerPattern::Grbg,
    BayerPattern::Gbrg,
    BayerPattern::Bggr,
];

#[test]
fn a_mosaics_colours_follow_its_pattern_and_an_images_its_channels() {
    for pattern in PATTERNS {
        let colours = Colours::Mosaic(pattern);
        for y in 0..4 {
            for x in 0..4 {
                let want = match pattern.channel_at(x, y) {
                    Channel::Red => 0,
                    Channel::Blue => 2,
                    _ => 1,
                };
                assert_eq!(colours.at(x, y), want, "{pattern:?} at ({x}, {y})");
            }
        }
    }
    assert_eq!(Colours::Mosaic(BayerPattern::Gbrg).red_site(), Some((0, 1)));
    assert_eq!(Colours::Rgb.red_site(), None);
    let rgb: Vec<usize> = (0..6).map(|s| Colours::Rgb.at(s, 5)).collect();
    assert_eq!(rgb, [0, 1, 2, 0, 1, 2]);
}

#[test]
fn a_white_balance_is_each_samples_gain_rounded_halves_up_and_clamped_on_padded_rows() {
    let (w, h, stride) = (5u32, 3u32, 7usize);
    let mut sites = vec![u16::MAX; stride * (h as usize - 1) + w as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            sites[y * stride + x] = (300 * y + 97 * x + 1) as u16;
        }
    }
    let frame = ImageRef::new(w, h, 1, stride, &sites).unwrap();
    let gains = [6_144, 4_096, 10_241];
    let colours = Colours::Mosaic(BayerPattern::Grbg);
    let out = balance(frame, colours, gains, 1_000).unwrap();
    for y in 0..h {
        for x in 0..w {
            let v = u32::from(frame.row(y)[x as usize]);
            let g = u32::from(gains[colours.at(x, y)]);
            let want = ((v * g + 2_048) >> 12).min(1_000);
            assert_eq!(u32::from(out.row(y)[x as usize]), want, "({x}, {y})");
        }
    }
    // A half rounds up: 1 × 6,144 / 4,096 is 1.5.
    let one = Image::new(1, 1, 3, vec![1u8, 1, 1]).unwrap();
    let up = balance(one.view(), Colours::Rgb, [6_144, 4_096, 2_048], 255).unwrap();
    assert_eq!(up.samples(), [2, 1, 1]);
    // Bytes clamp at their full scale whatever `max` says.
    let bright = Image::new(1, 1, 3, vec![200u8, 200, 200]).unwrap();
    let held = balance(bright.view(), Colours::Rgb, [8_192; 3], 1 << 20).unwrap();
    assert_eq!(held.samples(), [255, 255, 255]);
    let grey = Image::new(2, 1, 1, vec![5u8, 5]).unwrap();
    let e = balance(grey.view(), Colours::Rgb, gains, 255).unwrap_err();
    assert!(
        e.message()
            .contains("of RGB takes 3 channels, not 1 channel"),
        "{e}"
    );
    let e = balance(one.view(), colours, gains, 255).unwrap_err();
    assert!(
        e.message().contains("of a mosaic takes 1 channel, not 3"),
        "{e}"
    );
}

#[test]
fn gains_are_fixed_point_above_none_and_below_sixteen() {
    assert_eq!(
        fixed_gains([1.0, 1.5, 2.0 / 4_096.0]).unwrap(),
        [4_096, 6_144, 2]
    );
    assert_eq!(fixed_gains([MOST_GAIN, 1.0, 1.0]).unwrap()[0], u16::MAX);
    for refused in [0.0, 16.0, f64::NAN, -1.0, 0.0001] {
        let e = fixed_gains([1.0, refused, 1.0]).unwrap_err();
        assert!(e.message().contains("for green"), "{refused}: {e}");
    }
}

#[test]
fn a_colour_matrix_is_each_pixels_sum_rounded_halves_up_and_clamped_both_ways() {
    let m = [[1.2, -0.3, 0.1], [-0.05, 1.1, -0.05], [0.2, -0.7, 1.5]];
    let fixed = fixed_matrix(&m).unwrap();
    assert_eq!(fixed[0], 19_661, "1.2 in 1/16384ths, rounded");
    let (w, h, stride) = (4u32, 3u32, 15usize);
    let mut samples = vec![u16::MAX; stride * (h as usize - 1) + 3 * w as usize];
    for y in 0..h as usize {
        for s in 0..3 * w as usize {
            samples[y * stride + s] = ((y * 977 + s * 401) % 4_096) as u16;
        }
    }
    let frame = ImageRef::new(w, h, 3, stride, &samples).unwrap();
    let out = colour_matrix(frame, &fixed, 4_095).unwrap();
    for y in 0..h {
        for x in 0..w as usize {
            let p = &frame.row(y)[3 * x..3 * x + 3];
            for c in 0..3 {
                let sum: i64 = (0..3)
                    .map(|k| i64::from(fixed[3 * c + k]) * i64::from(p[k]))
                    .sum();
                let want = ((sum + 8_192) >> 14).clamp(0, 4_095);
                assert_eq!(i64::from(out.row(y)[3 * x + c]), want, "({x}, {y}) {c}");
            }
        }
    }
    // Below zero clamps to 0; past full scale, to `max`; a half rounds up, toward +∞.
    let pixel = Image::new(1, 1, 3, vec![0u16, 4_000, 4_000]).unwrap();
    let clamped = colour_matrix(pixel.view(), &fixed, 4_095).unwrap();
    assert_eq!(clamped.samples()[0], 0, "red: −1,200 + 400, below 0");
    let half = [8_192, 0, 0, 0, 0, 0, 0, 0, 0];
    let one = Image::new(1, 1, 3, vec![1u8, 0, 0]).unwrap();
    assert_eq!(
        colour_matrix(one.view(), &half, 255).unwrap().samples()[0],
        1
    );
    let three = Image::new(1, 1, 3, vec![3u8, 0, 0]).unwrap();
    let less_half = [-8_192, 0, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        colour_matrix(three.view(), &less_half, 255)
            .unwrap()
            .samples()[0],
        0,
        "−1.5 rounds to −1, then clamps"
    );
    let grey = Image::new(1, 1, 1, vec![9u8]).unwrap();
    let e = colour_matrix(grey.view(), &fixed, 255).unwrap_err();
    assert!(e.message().contains("takes RGB, not 1 channel"), "{e}");
}

#[test]
fn a_colour_matrixs_entries_are_finite_and_within_its_limit() {
    let mut m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    assert_eq!(
        fixed_matrix(&m).unwrap(),
        [16_384, 0, 0, 0, 16_384, 0, 0, 0, 16_384]
    );
    m[2][1] = -MATRIX_LIMIT;
    assert_eq!(fixed_matrix(&m).unwrap()[7], -(1 << 20));
    m[2][1] = -64.5;
    let e = fixed_matrix(&m).unwrap_err();
    assert!(e.message().contains("not -64.5 (blue's of green)"), "{e}");
    m[2][1] = f64::NAN;
    assert!(fixed_matrix(&m).is_err());
}
