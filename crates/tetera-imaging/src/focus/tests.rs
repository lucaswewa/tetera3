//! The sharpness measures' own tests: their values on images whose answers are known, the
//! green of each Bayer pattern and of each format, binning, and each measure's peak through a
//! synthetic stack.
//!
//! Ported from Tetera's `focus/tests.rs`.

use super::*;
use crate::mosaic::{Mosaic, MosaicLayout};
use crate::register::testing::frame;
use tetera_core::ErrorKind;
use tetera_core::frame::{BayerPattern, Channel, PixelFormat};

const PATTERNS: [BayerPattern; 4] = [
    BayerPattern::Rggb,
    BayerPattern::Grbg,
    BayerPattern::Gbrg,
    BayerPattern::Bggr,
];

fn image(width: u32, height: u32, f: impl Fn(u32, u32) -> f64) -> Image<f32> {
    Image::from_fn(width, height, 1, |x, y, _| f(x, y) as f32).unwrap()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

#[test]
fn each_measure_gives_the_known_value_of_a_simple_image() {
    // A ramp across: every difference two apart is 2a.
    let ramp = image(6, 4, |x, _| 3.0 * f64::from(x) + 7.0);
    assert!(near(brenner(ramp.view()), 36.0), "{}", brenner(ramp.view()));
    // A plane: Sobel's gradients are 8a and 8b everywhere. Its size makes no two counts of
    // the interior alike.
    let plane = image(5, 6, |x, y| 2.0 * f64::from(x) + 3.0 * f64::from(y) + 1.0);
    let t = tenengrad(plane.view());
    assert!(near(t, 64.0 * 13.0), "{t}");
    // A checkerboard about 10: the Laplacian is ±8 in equal numbers; the variance is 1.
    let checker = image(4, 4, |x, y| {
        10.0 + if (x + y) % 2 == 0 { 1.0 } else { -1.0 }
    });
    assert!(near(laplacian_variance(checker.view()), 64.0));
    assert!(near(normalised_variance(checker.view()), 0.1));
    // A parabola's Laplacian is constant: no variance. Across, and down, where the
    // neighbours above and below count, its mean 6, the interior 3 × 4.
    let bowl = image(5, 5, |x, _| f64::from(x * x));
    assert!(near(laplacian_variance(bowl.view()), 0.0));
    let trough = image(5, 6, |_, y| 3.0 * f64::from(y * y));
    assert_eq!(laplacian_variance(trough.view()), 0.0);
    // The checkerboard on 5 × 6: its 12 interior values, ±8, counted as 12.
    let wide = image(5, 6, |x, y| {
        10.0 + if (x + y) % 2 == 0 { 1.0 } else { -1.0 }
    });
    let l = laplacian_variance(wide.view());
    assert!(near(l, 64.0), "{l}");
    // A flat image is no sharper than any.
    let flat = image(5, 5, |_, _| 100.0);
    for m in Measure::ALL {
        assert_eq!(m.of(flat.view()).unwrap(), 0.0, "{m:?}");
    }
    // Normalised variance of an image whose mean is 0 or less is 0.
    let about_none = image(4, 4, |x, _| f64::from(x) - 1.5);
    assert_eq!(normalised_variance(about_none.view()), 0.0);
    let below = image(4, 4, |x, _| f64::from(x) - 9.0);
    assert_eq!(normalised_variance(below.view()), 0.0);
    // Each by its name.
    assert_eq!(Measure::default(), Measure::NormalisedVariance);
    assert_eq!(
        Measure::ALL.map(Measure::name),
        [
            "brenner",
            "laplacian_variance",
            "normalised_variance",
            "tenengrad"
        ]
    );
    for m in Measure::ALL {
        assert_eq!(serde_json::to_value(m).unwrap(), m.name());
        let back: Measure = serde_json::from_value(serde_json::json!(m.name())).unwrap();
        assert_eq!(back, m);
        assert_eq!(m.of(checker.view()).unwrap(), {
            match m {
                Measure::Brenner => brenner(checker.view()),
                Measure::LaplacianVariance => laplacian_variance(checker.view()),
                Measure::NormalisedVariance => normalised_variance(checker.view()),
                Measure::Tenengrad => tenengrad(checker.view()),
            }
        });
    }
}

#[test]
fn an_image_too_small_or_not_grey_is_refused() {
    for (w, h) in [(2, 3), (3, 2), (1, 1)] {
        let small = Image::filled(w, h, 1, 1.0f32).unwrap();
        for m in Measure::ALL {
            let refused = m.of(small.view()).unwrap_err();
            assert_eq!(
                refused.kind(),
                ErrorKind::InvalidArgument,
                "{m:?}, {w} × {h}"
            );
        }
    }
    let least = Image::filled(3, 3, 1, 1.0f32).unwrap();
    for m in Measure::ALL {
        assert_eq!(m.of(least.view()).unwrap(), 0.0, "{m:?}");
    }
    let rgb = Image::filled(8, 8, 3, 1.0f32).unwrap();
    assert!(Measure::Brenner.of(rgb.view()).is_err(), "three channels");
    // Two channels are neither grey nor colour, to take a green of.
    let two = Image::filled(8, 8, 2, 1.0f32).unwrap();
    assert!(sharpness_of_image(two.view(), Measure::Brenner).is_err());
}

/// A mosaic of `width × height` sites: the greens `g(tile x, tile y, which)`, red 60,000 and
/// blue 7.
fn mosaic(
    pattern: BayerPattern,
    width: u32,
    height: u32,
    g: impl Fn(u32, u32, u32) -> u16,
) -> Mosaic<u16> {
    let mut sites = Vec::new();
    for y in 0..height {
        for x in 0..width {
            sites.push(match pattern.channel_at(x, y) {
                Channel::Red => 60_000,
                Channel::Blue => 7,
                Channel::GreenOnRed => g(x / 2, y / 2, 0),
                Channel::GreenOnBlue => g(x / 2, y / 2, 1),
            });
        }
    }
    let layout = MosaicLayout {
        width,
        height,
        pattern,
        significant_bits: 16,
    };
    Mosaic::new(layout, sites).unwrap()
}

#[test]
fn the_green_is_each_tiles_two_greens_averaged_for_every_pattern() {
    for pattern in PATTERNS {
        let m = mosaic(pattern, 10, 8, |x, y, which| {
            (100 * x + 10 * y + 4 * which) as u16
        });
        let g = green_of_mosaic(m.view(), 512).unwrap();
        assert_eq!((g.width(), g.height()), (5, 4), "{pattern:?}");
        for y in 0..4 {
            for x in 0..5 {
                let expected = (100 * x + 10 * y) as f32 + 2.0;
                assert_eq!(
                    g.pixel(x, y).unwrap()[0],
                    expected,
                    "{pattern:?} at {x}, {y}"
                );
            }
        }
    }
}

#[test]
fn the_green_is_binned_to_fit_and_a_part_block_left_out() {
    // 23 × 9 sites: 11 × 4 whole tiles, the odd column and row left out.
    let m = mosaic(BayerPattern::Rggb, 23, 9, |x, y, _| (x + 11 * y) as u16);
    let whole = green_of_mosaic(m.view(), 11).unwrap();
    assert_eq!((whole.width(), whole.height()), (11, 4));
    // At most 5 across: binned 3 × 3, 3 × 1 blocks, the tiles beyond left out.
    let binned = green_of_mosaic(m.view(), 5).unwrap_err();
    assert_eq!(binned.kind(), ErrorKind::InvalidArgument, "1 row");
    let m = mosaic(BayerPattern::Grbg, 24, 20, |x, y, _| (x + 12 * y) as u16);
    let binned = green_of_mosaic(m.view(), 5).unwrap();
    assert_eq!(
        (binned.width(), binned.height()),
        (4, 3),
        "12 × 10 tiles by 3"
    );
    // The first block: tiles 0 to 2 across and down; their mean.
    let first: f64 = (0..3)
        .flat_map(|y| (0..3).map(move |x| f64::from(x + 12 * y)))
        .sum::<f64>()
        / 9.0;
    assert!(near(f64::from(binned.samples()[0]), first));
    let last: f64 = (6..9)
        .flat_map(|y| (9..12).map(move |x| f64::from(x + 12 * y)))
        .sum::<f64>()
        / 9.0;
    assert!(near(f64::from(binned.samples()[11]), last));
    // Exactly the width allowed isn't binned.
    assert_eq!(green_of_mosaic(m.view(), 12).unwrap().width(), 12);
    assert_eq!(green_of_mosaic(m.view(), 11).unwrap().width(), 6);
    assert!(green_of_mosaic(m.view(), 2).is_err());
    assert!(
        green_of_mosaic(m.view(), 0).is_err(),
        "refused, not divided by"
    );
    let square = mosaic(BayerPattern::Rggb, 24, 24, |x, y, _| (x + y) as u16);
    let three = green_of_mosaic(square.view(), 3).unwrap();
    assert_eq!((three.width(), three.height()), (3, 3), "binned 4 × 4");
    let tiny = mosaic(BayerPattern::Rggb, 4, 4, |_, _, _| 1);
    assert!(green_of_mosaic(tiny.view(), 512).is_err(), "2 × 2 tiles");
    // The cameras' frames: a mosaic of 1600 sites across, 800 tiles, binned by 2 to 400; and
    // grey frames of 1920 and 512 pixels across, by 4 to 480 and not at all.
    let sizes = [
        (
            PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap(),
            1_600,
            1_200,
            (400, 300),
        ),
        (PixelFormat::Mono8, 1_920, 1_080, (480, 270)),
        (PixelFormat::Mono8, 512, 384, (512, 384)),
    ];
    for (format, w, h, size) in sizes {
        let g = green(&frame(format, w, h, |_, _, _| 9.0), GREEN_WIDTH).unwrap();
        assert_eq!((g.width(), g.height()), size, "{format:?}, {w} × {h}");
    }
}

#[test]
fn every_format_gives_its_green() {
    // Each sample its pixel's place and channel, within a byte's range.
    let value = |x: u32, y: u32, c: usize| f64::from((x * 7 + y * 13 + c as u32 * 31) % 251);
    let (w, h) = (40, 30);
    for format in [
        PixelFormat::Mono8,
        PixelFormat::mono16(12).unwrap(),
        PixelFormat::Rgb8,
        PixelFormat::Rgb16,
        PixelFormat::Rgba8,
        PixelFormat::PlanarF32 { planes: 1 },
        PixelFormat::PlanarF32 { planes: 3 },
        PixelFormat::PlanarF32 { planes: 4 },
    ] {
        let raw = frame(format, w, h, value);
        // Grey's only channel, or colour's second.
        let channel = usize::from(format.samples_per_pixel() * format.planes() > 1);
        let want = image(w, h, |x, y| value(x, y, channel));
        assert_eq!(green(&raw, GREEN_WIDTH).unwrap(), want, "{format:?}");
        for m in Measure::ALL {
            let of_frame = sharpness(&raw, m).unwrap();
            assert_eq!(of_frame, m.of(want.view()).unwrap(), "{format:?}, {m:?}");
        }
        // Binned by 2: 20 × 15.
        let binned = green(&raw, 20).unwrap();
        assert_eq!((binned.width(), binned.height()), (20, 15), "{format:?}");
    }
    for pattern in PATTERNS {
        // Red 200, blue 7, and the greens their place.
        let site = |x: u32, y: u32| match pattern.channel_at(x, y) {
            Channel::Red => 200,
            Channel::Blue => 7,
            _ => (x * 7 + y * 13) % 251,
        };
        let layout = MosaicLayout {
            width: w,
            height: h,
            pattern,
            significant_bits: 12,
        };
        let sites = (0..w * h).map(|k| site(k % w, k / w) as u16).collect();
        let m = Mosaic::new(layout, sites).unwrap();
        let want = green_of_mosaic(m.view(), GREEN_WIDTH).unwrap();
        for format in [
            PixelFormat::Bayer8 { pattern },
            PixelFormat::bayer16(pattern, 12).unwrap(),
        ] {
            let raw = frame(format, w, h, |x, y, _| f64::from(site(x, y)));
            assert_eq!(green(&raw, GREEN_WIDTH).unwrap(), want, "{format:?}");
            for m in Measure::ALL {
                let of_frame = sharpness(&raw, m).unwrap();
                assert_eq!(of_frame, m.of(want.view()).unwrap(), "{format:?}, {m:?}");
            }
        }
    }
    // Two planes of floats are neither grey nor colour.
    let two = frame(PixelFormat::PlanarF32 { planes: 2 }, w, h, value);
    assert!(sharpness(&two, Measure::default()).is_err());
}

#[test]
fn a_measure_is_the_same_on_every_run() {
    // Its rows summed on the pool in order: the same bits, however the work was shared.
    let g = texture(600, 450);
    let g = image(600, 450, |x, y| g[(y * 600 + x) as usize]);
    for m in Measure::ALL {
        let first = m.of(g.view()).unwrap();
        for _ in 0..8 {
            assert_eq!(m.of(g.view()).unwrap().to_bits(), first.to_bits(), "{m:?}");
        }
    }
}

/// A texture with edges and detail at several scales, from a fixed seed.
fn texture(width: u32, height: u32) -> Vec<f64> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) as f64 / u64::MAX as f64
    };
    let (wf, hf) = (f64::from(width), f64::from(height));
    let blobs: Vec<(f64, f64, f64, f64)> = (0..40)
        .map(|_| (next() * wf, next() * hf, 2.0 + 10.0 * next(), next() - 0.5))
        .collect();
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (f64::from(x), f64::from(y))))
        .map(|(x, y)| {
            let mut v = 1_000.0
                + if (x / 16.0).floor() as i64 % 2 == 0 {
                    150.0
                } else {
                    0.0
                };
            for &(bx, by, r, a) in &blobs {
                if (x - bx).hypot(y - by) < r {
                    v += 400.0 * a;
                }
            }
            v
        })
        .collect()
}

/// `values` blurred by a Gaussian of `sigma` values, each way, its edges mirrored.
fn blurred(values: &[f64], width: usize, height: usize, sigma: f64) -> Vec<f64> {
    if sigma < 1e-6 {
        return values.to_vec();
    }
    let reach = (3.0 * sigma).ceil() as i64;
    let weights: Vec<f64> = (-reach..=reach)
        .map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f64 = weights.iter().sum();
    let pass = |src: &[f64], across: bool| -> Vec<f64> {
        let mut out = vec![0.0; src.len()];
        for y in 0..height as i64 {
            for x in 0..width as i64 {
                let mut s = 0.0;
                for (k, w) in weights.iter().enumerate() {
                    let o = k as i64 - reach;
                    let (sx, sy) = if across { (x + o, y) } else { (x, y + o) };
                    let m = |i: i64, n: i64| {
                        let i = i.abs();
                        if i >= n { 2 * (n - 1) - i } else { i }
                    };
                    let (sx, sy) = (m(sx, width as i64), m(sy, height as i64));
                    s += w * src[(sy * width as i64 + sx) as usize];
                }
                out[(y * width as i64 + x) as usize] = s / total;
            }
        }
        out
    };
    pass(&pass(values, true), false)
}

#[test]
fn each_measure_peaks_at_a_synthetic_stacks_focus_and_falls_away_on_both_sides() {
    let (w, h) = (96, 72);
    let sharp = texture(w, h);
    let focus = 3i32;
    let mut noise = 0x1234_5678u64;
    let stack: Vec<Image<f32>> = (-6..=10)
        .map(|z: i32| {
            let sigma = 0.7 * f64::from((z - focus).abs());
            let mut v = blurred(&sharp, w as usize, h as usize, sigma);
            // The sensor's noise, about 0.2 % of the signal.
            for s in &mut v {
                noise ^= noise << 13;
                noise ^= noise >> 7;
                noise ^= noise << 17;
                *s += 2.0 * ((noise % 1_000) as f64 / 1_000.0 - 0.5);
            }
            Image::new(w, h, 1, v.into_iter().map(|x| x as f32).collect()).unwrap()
        })
        .collect();
    for m in Measure::ALL {
        let values: Vec<f64> = stack.iter().map(|g| m.of(g.view()).unwrap()).collect();
        let best = values
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i as i32 - 6)
            .unwrap();
        assert_eq!(best, focus, "{m:?}: {values:?}");
        let at = |z: i32| values[(z + 6) as usize];
        for d in 1..=4 {
            assert!(
                at(focus + d) < at(focus + d - 1),
                "{m:?} above, {d}: {values:?}"
            );
            assert!(
                at(focus - d) < at(focus - d + 1),
                "{m:?} below, {d}: {values:?}"
            );
        }
    }
}

#[test]
fn a_mosaics_focus_is_its_greens() {
    // The greens a sharp checkerboard, red and blue flat: sharp. The greens flat: none.
    let sharp = mosaic(BayerPattern::Rggb, 64, 64, |x, y, _| {
        if (x / 2 + y / 2) % 2 == 0 {
            3_000
        } else {
            1_000
        }
    });
    let flat = mosaic(BayerPattern::Rggb, 64, 64, |_, _, _| 2_000);
    for m in Measure::ALL {
        assert!(sharpness_of_mosaic(sharp.view(), m).unwrap() > 0.0, "{m:?}");
        assert_eq!(
            sharpness_of_mosaic(flat.view(), m).unwrap(),
            0.0,
            "{m:?}: red and blue don't count"
        );
    }
    let tiny = mosaic(BayerPattern::Rggb, 4, 4, |_, _, _| 1);
    assert!(sharpness_of_mosaic(tiny.view(), Measure::Brenner).is_err());
}
