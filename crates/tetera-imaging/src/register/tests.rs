//! Registration's own tests: known shifts on synthetic images, whole and fractional, either
//! way, with noise, through an uneven light, cut and binned; a clear peak for the same scene,
//! and none for another, for a pattern that repeats, or for nothing; the plane of each kind of
//! image and of each format; and the pieces: the window, the spectrum's weight, the peak's
//! reach and the second pass's overlap.
//!
//! Ported from Tetera's `register/tests.rs` and microscope's `tests/registration.rs`.

use super::testing::frame;
use super::*;
use crate::image::Image;
use crate::mosaic::{Mosaic, MosaicLayout};
use tetera_core::frame::{BayerPattern, PixelFormat};

/// A uniform draw in [0, 1) from `state`, a 64-bit LCG's.
fn next(state: &mut u64) -> f64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 11) as f64 / (1u64 << 53) as f64
}

/// Tetera's texture of blobs, as cells are, `w × h`, its content moved by `shift` pixels, with
/// noise of σ `noise` of its background, from `seed`; the blobs reach 100 pixels beyond it.
fn blobs(w: u32, h: u32, shift: [f64; 2], seed: u64, noise: f64) -> Image<f32> {
    let (wf, hf) = (f64::from(w), f64::from(h));
    let mut state = seed;
    let mut values = vec![100.0f64; (w * h) as usize];
    // As many to the area as Tetera's 400 over 128 × 128 and the 100 beyond.
    let count = ((wf + 200.0) * (hf + 200.0) / 269.0) as usize;
    for _ in 0..count {
        let bx = next(&mut state) * (wf + 200.0) - 100.0 + shift[0];
        let by = next(&mut state) * (hf + 200.0) - 100.0 + shift[1];
        let r = 1.5 + 4.0 * next(&mut state);
        let a = 25.0 + 50.0 * next(&mut state);
        // Out to 5σ, beyond which a blob adds less than a thousandth of a count.
        let reach = 5.0 * r;
        let xs = ((bx - reach).max(0.0) as u32)..((bx + reach).clamp(0.0, wf) as u32);
        let ys = ((by - reach).max(0.0) as u32)..((by + reach).clamp(0.0, hf) as u32);
        for y in ys {
            for x in xs.clone() {
                let (dx, dy) = (f64::from(x) + 0.5 - bx, f64::from(y) + 0.5 - by);
                values[(y * w + x) as usize] += a * (-(dx * dx + dy * dy) / (2.0 * r * r)).exp();
            }
        }
    }
    // Each frame's noise its own, as a camera's is.
    let mut grain = seed ^ 0x5eed ^ shift[0].to_bits() ^ shift[1].to_bits().rotate_left(17);
    let values = values
        .into_iter()
        .map(|v| {
            // Two uniform draws' sum, near enough a Gaussian of σ √(1/6).
            let n = (next(&mut grain) + next(&mut grain) - 1.0) * 6f64.sqrt();
            (v + 100.0 * noise * n) as f32
        })
        .collect();
    Image::new(w, h, 1, values).unwrap()
}

/// A number in [0, 1) for a grid point, from a fixed sequence.
fn hash(x: i64, y: i64, seed: u64) -> f64 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ seed.wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 32;
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// microscope's smooth noise: random values on a grid of `cell`-pixel squares, blended
/// smoothly between them, so it can be drawn at any fraction of a pixel.
fn noise(x: f64, y: f64, cell: f64, seed: u64) -> f64 {
    let (fx, fy) = (x / cell, y / cell);
    let (ix, iy) = (fx.floor() as i64, fy.floor() as i64);
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (smooth(fx - fx.floor()), smooth(fy - fy.floor()));
    let row = |y: i64| hash(ix, y, seed) * (1.0 - tx) + hash(ix + 1, y, seed) * tx;
    row(iy) * (1.0 - ty) + row(iy + 1) * ty
}

/// microscope's textured image, `w × h`, its content moved by (`dx`, `dy`) pixels.
fn texture(w: u32, h: u32, seed: u64, dx: f64, dy: f64) -> Image<f32> {
    Image::from_fn(w, h, 1, |x, y, _| {
        let (x, y) = (f64::from(x) - dx, f64::from(y) - dy);
        (100.0 * noise(x, y, 9.0, seed) + 50.0 * noise(x, y, 4.0, seed + 1)) as f32
    })
    .unwrap()
}

/// `image` with uniform noise of ±`amount` added, from `seed`.
fn noisy(image: Image<f32>, amount: f64, seed: u64) -> Image<f32> {
    let mut k = 0;
    image.map(|v| {
        k += 1;
        (f64::from(v) + 2.0 * amount * (hash(k, 0, seed) - 0.5)) as f32
    })
}

/// The squares cut from the planes' middle, at their own pixels, 256 across.
const CUT: Options = Options {
    size: 256,
    fit: Fit::Cut,
};

fn assert_near(shift: Shift, x: f64, y: f64, within: f64) {
    let error = (shift.x - x).hypot(shift.y - y);
    assert!(error <= within, "{shift:?}: {error:.3} px from ({x}, {y})");
}

// Known shifts.

#[test]
fn a_known_shift_is_found_to_a_twentieth_of_a_pixel_either_way() {
    let (w, h) = (512, 384);
    let first = blobs(w, h, [0.0, 0.0], 3, 0.01);
    for shift in [
        [0.0, 0.0],
        [12.3, -7.6],
        [-40.25, 31.5],
        [100.0, 0.4],
        [-3.75, -60.1],
        [0.5, 0.5],
    ] {
        let second = blobs(w, h, shift, 3, 0.01);
        let s = register_images(first.view(), second.view(), &CUT).unwrap();
        let error = [s.x - shift[0], s.y - shift[1]];
        assert!(
            error[0].abs() < 0.05 && error[1].abs() < 0.05,
            "{shift:?}: found {s:?}"
        );
        // One pass alone, over the middle: to a fraction, pulled by what only one shows.
        let middle = Rect::new(128, 64, 256, 256);
        let once = phase_correlate(
            first.view().crop(middle).unwrap(),
            second.view().crop(middle).unwrap(),
        )
        .unwrap();
        assert!(
            (once.x - shift[0]).abs() < 0.3 && (once.y - shift[1]).abs() < 0.3,
            "{shift:?}: one pass {once:?}"
        );
        // Clear even with two fifths of each square the other's not.
        assert!(s.is_sure(), "{shift:?}: {s:?}");
    }
}

#[test]
fn whole_pixels_are_found_with_confidence() {
    let original = texture(256, 256, 1, 0.0, 0.0);
    for (dx, dy) in [(0.0, 0.0), (10.0, -7.0), (-25.0, 31.0), (60.0, 45.0)] {
        let moved = texture(256, 256, 1, dx, dy);
        let shift = register_images(original.view(), moved.view(), &CUT).unwrap();
        assert_near(shift, dx, dy, 0.05);
        assert!(shift.is_sure() && shift.peak > 0.3, "{shift:?}");
    }
}

#[test]
fn fractions_of_a_pixel_are_found() {
    let original = texture(256, 256, 2, 0.0, 0.0);
    for (dx, dy) in [
        (3.3, -1.75),
        (-0.5, 0.25),
        (12.8, 7.6),
        (0.25, 0.75),
        (-31.5, -0.5),
    ] {
        let moved = texture(256, 256, 2, dx, dy);
        let shift = register_images(original.view(), moved.view(), &CUT).unwrap();
        assert_near(shift, dx, dy, 0.05);
    }
}

#[test]
fn noise_pulls_the_fraction_little() {
    // Noise of ±10 in each image, its own, on a texture of 150's range: over a dozen shifts,
    // a fiftieth of a pixel's error, rms. Without the spectrum's weight, a tenth.
    let mut squares = 0.0;
    for k in 0u32..12 {
        let (dx, dy) = (-30.0 + 5.37 * f64::from(k), 20.0 - 3.71 * f64::from(k));
        let seed = 10 + 2 * u64::from(k);
        let a = noisy(texture(256, 256, 3, 0.0, 0.0), 10.0, seed);
        let b = noisy(texture(256, 256, 3, dx, dy), 10.0, seed + 1);
        let shift = register_images(a.view(), b.view(), &CUT).unwrap();
        assert_near(shift, dx, dy, 0.1);
        assert!(shift.is_sure(), "{shift:?}");
        squares += (shift.x - dx).powi(2) + (shift.y - dy).powi(2);
    }
    let rms = (squares / 12.0).sqrt();
    assert!(rms < 0.05, "{rms:.3} px rms");
    // microscope's: ±30, a fifth of the texture's range, within 0.3.
    let a = noisy(texture(256, 256, 3, 0.0, 0.0), 30.0, 10);
    let b = noisy(texture(256, 256, 3, -14.2, 9.4), 30.0, 11);
    let shift = register_images(a.view(), b.view(), &CUT).unwrap();
    assert_near(shift, -14.2, 9.4, 0.3);
    assert!(shift.is_sure(), "{shift:?}");
}

#[test]
fn an_uneven_light_fixed_in_the_image_doesnt_pull_the_shift() {
    // The light falls from 1.6 to 0.4 across the field and down it, and stays as the content
    // moves under it, as a microscope's does: a field whose edges never meet.
    let lit = |dx: f64, dy: f64, seed: u64| {
        let content = noisy(texture(256, 256, 4, dx, dy), 3.0, seed);
        Image::from_fn(256, 256, 1, |x, y, _| {
            let light = 1.6 - 1.2 * (f64::from(x) + f64::from(y)) / 510.0;
            (light * f64::from(content.pixel(x, y).unwrap()[0])) as f32
        })
        .unwrap()
    };
    for (dx, dy) in [(13.4, -9.7), (-2.5, 30.25), (0.75, 0.0)] {
        let shift = register_images(lit(0.0, 0.0, 1).view(), lit(dx, dy, 2).view(), &CUT).unwrap();
        assert_near(shift, dx, dy, 0.05);
        assert!(shift.is_sure(), "{shift:?}");
    }
}

#[test]
fn binning_trades_precision_for_range() {
    // 512 across binned by 4 to a square of 128: a shift beyond a quarter of a square cut
    // from the middle at the planes' own pixels, found to a tenth of a binned pixel.
    let binned = Options {
        size: 128,
        fit: Fit::Bin,
    };
    let original = texture(512, 512, 4, 0.0, 0.0);
    for (dx, dy) in [(37.0, -22.0), (-101.0, 66.5), (2.0, 1.0)] {
        let moved = texture(512, 512, 4, dx, dy);
        let shift = register_images(original.view(), moved.view(), &binned).unwrap();
        assert_near(shift, dx, dy, 0.4);
        assert!(shift.is_sure(), "{shift:?}");
    }
    // The default bins to 256: a 512 × 384 plane by 1, so at its own pixels.
    let original = blobs(512, 384, [0.0, 0.0], 8, 0.01);
    let moved = blobs(512, 384, [-61.3, 17.8], 8, 0.01);
    let shift = register_images(original.view(), moved.view(), &Options::default()).unwrap();
    assert_near(shift, -61.3, 17.8, 0.05);
}

// How sure.

#[test]
fn another_scene_has_no_clear_peak() {
    let (w, h) = (128, 128);
    let one = blobs(w, h, [0.0, 0.0], 5, 0.01);
    let same = blobs(w, h, [7.0, -3.0], 5, 0.01);
    let other = blobs(w, h, [0.0, 0.0], 6, 0.01);
    let clear = phase_correlate(one.view(), same.view()).unwrap();
    let none = phase_correlate(one.view(), other.view()).unwrap();
    assert!(clear.ratio > 10.0 && none.ratio < 1.5, "{clear:?} {none:?}");
    assert!(clear.peak > 3.0 * none.peak, "{clear:?} {none:?}");
    assert!(clear.is_sure() && !none.is_sure());
    let unrelated = register_images(
        texture(256, 256, 5, 0.0, 0.0).view(),
        texture(256, 256, 6, 0.0, 0.0).view(),
        &CUT,
    )
    .unwrap();
    assert!(!unrelated.is_sure(), "{unrelated:?}");
    // The same image, against itself: 1 at the peak, and nothing like it elsewhere.
    let itself = phase_correlate(one.view(), one.view()).unwrap();
    assert!((itself.peak - 1.0).abs() < 1e-9, "{itself:?}");
    assert!(itself.ratio > 20.0, "{itself:?}");
    assert!(itself.x.abs() < 1e-9 && itself.y.abs() < 1e-9, "{itself:?}");
}

#[test]
fn nothing_but_noise_is_unsure() {
    // Two frames of a flat field, each its own noise, and the same frame twice.
    let flat = |seed| noisy(Image::filled(256, 256, 1, 1_000.0f32).unwrap(), 30.0, seed);
    let (a, b) = (flat(1), flat(2));
    let shift = register_images(a.view(), b.view(), &Options::default()).unwrap();
    assert!(!shift.is_sure() && shift.peak < 0.2, "{shift:?}");
    let same = register_images(a.view(), a.view(), &Options::default()).unwrap();
    assert!(
        same.is_sure() && same.x.abs() < 1e-9 && same.y.abs() < 1e-9,
        "{same:?}"
    );
}

#[test]
fn a_pattern_that_repeats_is_ambiguous_and_says_so() {
    // Stripes 16 pixels apart: a shift of 20 looks the same as one of 4, or −12, so only the
    // shift modulo 16 can be known. And 8 or 32 apart.
    for period in [16.0, 8.0, 32.0] {
        let stripes = |dx: f64| {
            Image::from_fn(256, 256, 1, |x, _, _| {
                (100.0 * (std::f64::consts::TAU * (f64::from(x) - dx) / period).cos()) as f32
            })
            .unwrap()
        };
        let shift = register_images(stripes(0.0).view(), stripes(20.0).view(), &CUT).unwrap();
        let modulo = (shift.x - 20.0).rem_euclid(period);
        assert!(modulo.min(period - modulo) < 0.2, "{period}: {shift:?}");
        // None down: every frequency they have nothing at is only the transform's rounding,
        // which weighs nothing. Weighed, it found stripes 8 apart 15 pixels down.
        assert!(shift.y.abs() < 0.2, "{period}: {shift:?}");
        assert!(!shift.is_sure(), "{period}: {shift:?}");
    }
}

// What is read, and what refused.

#[test]
fn images_are_checked_and_registered_only_alike() {
    let a = Image::filled(16, 16, 1, 1.0f32).unwrap();
    let b = Image::filled(16, 8, 1, 1.0f32).unwrap();
    assert!(phase_correlate(a.view(), b.view()).is_err(), "two sizes");
    assert!(
        register_images(a.view(), b.view(), &CUT).is_err(),
        "two sizes"
    );
    let rgb = Image::filled(16, 16, 3, 1.0f32).unwrap();
    assert!(phase_correlate(rgb.view(), rgb.view()).is_err(), "not grey");
    let grey = Image::filled(16, 16, 1, 1.0f32).unwrap();
    assert!(
        register_images(rgb.view(), grey.view(), &CUT).is_err(),
        "two kinds"
    );
    let two = Image::filled(16, 16, 2, 1.0f32).unwrap();
    assert!(
        register_images(two.view(), two.view(), &CUT).is_err(),
        "two channels"
    );
    // Too narrow, or too short: 8 each way at the least.
    for (w, h) in [(7, 64), (64, 7), (4, 4)] {
        let p = Image::filled(w, h, 1, 1.0f32).unwrap();
        let refused = phase_correlate(p.view(), p.view()).unwrap_err();
        assert!(
            refused.message().contains("too small"),
            "{w} × {h}: {refused}"
        );
        let refused = register_images(p.view(), p.view(), &CUT).unwrap_err();
        assert!(
            refused.message().contains("too small"),
            "{w} × {h}: {refused}"
        );
    }
    let least = Image::filled(8, 8, 1, 1.0f32).unwrap();
    assert!(phase_correlate(least.view(), least.view()).is_ok());
    // A flat field has no phase to correlate: no shift, and no clear peak.
    let flat = register_images(a.view(), a.view(), &CUT).unwrap();
    assert_eq!((flat.x, flat.y, flat.peak), (0.0, 0.0, 0.0));
    assert!(!flat.is_sure());
    // Squares of a power of two from 8 to 1024.
    for size in [0, 4, 100, 2_048] {
        let options = Options {
            size,
            fit: Fit::Cut,
        };
        assert!(options.check().is_err(), "{size}");
        assert!(
            register_images(a.view(), a.view(), &options).is_err(),
            "{size}"
        );
    }
    for size in [8, 256, 1_024] {
        Options {
            size,
            fit: Fit::Bin,
        }
        .check()
        .unwrap();
    }
}

#[test]
fn a_mosaic_registers_by_its_green_in_its_sites() {
    // A texture sampled into an RGGB mosaic, green where the texture is and red and blue
    // flat: the green's tiles are two sites each way.
    let mosaic = |dx: f64, dy: f64| {
        let t = texture(512, 512, 7, dx, dy);
        let layout = MosaicLayout {
            width: 512,
            height: 512,
            pattern: BayerPattern::Rggb,
            significant_bits: 12,
        };
        let sites = (0..512 * 512)
            .map(|k| {
                let (x, y) = (k % 512, k / 512);
                match layout.channel_at(x, y) {
                    tetera_core::frame::Channel::Red | tetera_core::frame::Channel::Blue => 2_000,
                    _ => (10.0 * t.pixel(x, y).unwrap()[0]) as u16,
                }
            })
            .collect();
        Mosaic::new(layout, sites).unwrap()
    };
    let (a, b) = (mosaic(0.0, 0.0), mosaic(21.0, -13.0));
    let shift = register_mosaics(a.view(), b.view(), &CUT).unwrap();
    assert_near(shift, 21.0, -13.0, 0.2);
    // The same as frames, of 16-bit words and of bytes.
    let as_frame = |m: &Mosaic, format: PixelFormat| {
        frame(format, 512, 512, |x, y, _| {
            let v = f64::from(m.view().site(x, y).unwrap());
            if format.bytes_per_sample() == 1 {
                v / 16.0
            } else {
                v
            }
        })
    };
    let words = PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap();
    let from_frames = register(&as_frame(&a, words), &as_frame(&b, words), &CUT).unwrap();
    assert_eq!(from_frames, shift);
    let bytes = PixelFormat::Bayer8 {
        pattern: BayerPattern::Rggb,
    };
    let from_bytes = register(&as_frame(&a, bytes), &as_frame(&b, bytes), &CUT).unwrap();
    assert_near(from_bytes, 21.0, -13.0, 0.2);
    // A mosaic and a grey frame of its size aren't alike.
    let grey = frame(PixelFormat::Mono8, 512, 512, |_, _, _| 0.0);
    let refused = register(&as_frame(&a, bytes), &grey, &CUT).unwrap_err();
    assert!(refused.message().contains("alike"), "{refused}");
}

#[test]
fn the_green_is_each_tiles_two_greens_mean_and_rgb_its_luminance() {
    // A 6 × 4 RGGB mosaic: each site its column plus ten times its row.
    let layout = MosaicLayout {
        width: 6,
        height: 4,
        pattern: BayerPattern::Rggb,
        significant_bits: 12,
    };
    let sites: Vec<u16> = (0..24).map(|k| (k % 6 + 10 * (k / 6)) as u16).collect();
    let mosaic = Mosaic::new(layout, sites.clone()).unwrap();
    let source = Source::of_mosaic(mosaic.view());
    let green = source.plane(Colour::Luminance, 1).unwrap();
    assert_eq!((green.width(), green.height()), (3, 2));
    // Tile (0, 0)'s greens: (1, 0) and (0, 1), 1 and 10.
    assert_eq!(green.samples(), [5.5, 7.5, 9.5, 25.5, 27.5, 29.5]);
    assert_eq!(source.scale(), 2);
    // GRBG: its greens at (0, 0) and (1, 1), 0 and 11.
    let grbg = Mosaic::new(
        MosaicLayout {
            pattern: BayerPattern::Grbg,
            ..layout
        },
        sites,
    )
    .unwrap();
    let plane = Source::of_mosaic(grbg.view()).plane(Colour::Luminance, 1);
    assert_eq!(plane.unwrap().samples()[0], 5.5);
    // Binned by 2, a tile left over at the right: its 2 × 2 tiles' eight greens' mean.
    let binned = source.plane(Colour::Luminance, 2).unwrap();
    assert_eq!(binned.samples(), [(5.5 + 7.5 + 25.5 + 27.5) / 4.0]);
    assert!(
        source.plane(Colour::Luminance, 3).is_err(),
        "no whole block"
    );
    // RGB as luminance, Rec. 601's.
    let rgb = Image::new(2, 1, 3, vec![255u8, 0, 0, 0, 0, 255]).unwrap();
    let luminance = Source::of_image(rgb.view()).unwrap();
    let plane = luminance.plane(Colour::Luminance, 1).unwrap();
    for (got, want) in plane.samples().iter().zip([0.299 * 255.0, 0.114 * 255.0]) {
        assert!((f64::from(*got) - want).abs() < 1e-4, "{got} for {want}");
    }
    // And green, for sharpness.
    let plane = luminance.plane(Colour::Green, 1).unwrap();
    assert_eq!(plane.samples(), [0.0, 0.0]);
    // A grey image binned by blocks, the odd column and row left out.
    let blocks = Image::from_fn(5, 4, 1, |x, y, _| (x + 10 * y) as f32).unwrap();
    let binned = Source::of_image(blocks.view())
        .unwrap()
        .plane(Colour::Luminance, 2);
    assert_eq!(binned.unwrap().samples(), [5.5, 7.5, 25.5, 27.5]);
}

#[test]
fn every_format_reads_as_its_view_does() {
    // Each sample its pixel's place and channel, within a byte's range.
    let value = |x: u32, y: u32, c: usize| f64::from((x * 7 + y * 13 + c as u32 * 31) % 251);
    let (w, h) = (24, 18);
    for (format, channels) in [
        (PixelFormat::Mono8, 1),
        (PixelFormat::mono16(12).unwrap(), 1),
        (PixelFormat::Rgb8, 3),
        (PixelFormat::Rgb16, 3),
        (PixelFormat::Rgba8, 4),
        (PixelFormat::PlanarF32 { planes: 1 }, 1),
        (PixelFormat::PlanarF32 { planes: 3 }, 3),
        (PixelFormat::PlanarF32 { planes: 4 }, 4),
    ] {
        let raw = frame(format, w, h, value);
        let image =
            Image::from_fn(w, h, channels, |x, y, c| value(x, y, usize::from(c)) as f32).unwrap();
        for (colour, bin) in [
            (Colour::Luminance, 1),
            (Colour::Green, 1),
            (Colour::Luminance, 3),
        ] {
            let of_frame = Source::of_frame(&raw).unwrap().plane(colour, bin).unwrap();
            let of_view = Source::of_image(image.view())
                .unwrap()
                .plane(colour, bin)
                .unwrap();
            assert_eq!(of_frame, of_view, "{format:?}, {colour:?}, by {bin}");
        }
    }
    for pattern in [BayerPattern::Rggb, BayerPattern::Gbrg] {
        for format in [
            PixelFormat::Bayer8 { pattern },
            PixelFormat::bayer16(pattern, 16).unwrap(),
        ] {
            let raw = frame(format, w, h, value);
            let layout = MosaicLayout::of_frame(format, w, h).unwrap();
            let sites: Vec<u16> = (0..w * h).map(|k| value(k % w, k / w, 0) as u16).collect();
            let mosaic = Mosaic::new(layout, sites).unwrap();
            for bin in [1, 2] {
                let of_frame = Source::of_frame(&raw).unwrap().plane(Colour::Green, bin);
                let of_view = Source::of_mosaic(mosaic.view()).plane(Colour::Green, bin);
                assert_eq!(of_frame.unwrap(), of_view.unwrap(), "{format:?} by {bin}");
            }
        }
    }
    // Two planes of floats are neither grey nor colour.
    let two = frame(PixelFormat::PlanarF32 { planes: 2 }, w, h, value);
    assert!(Source::of_frame(&two).is_err());
}

// The pieces.

#[test]
fn the_next_highest_is_beyond_the_peaks_reach_either_way_round() {
    // A 16 × 16 surface of 1s, its peak 10 at (1, 1); 9 within its reach across the left
    // edge, at (14, 1), and 8 at (4, 4), within it both ways; 5 at (5, 1), beyond it along x.
    let n = 16;
    let mut surface = vec![1.0; n * n];
    surface[n + 1] = 10.0;
    surface[n + 14] = 9.0;
    surface[4 * n + 4] = 8.0;
    surface[n + 5] = 5.0;
    assert_eq!(next_highest(&surface, n, 1, 1), 5.0);
    // 6 beyond it along y, at (1, 5): the higher.
    surface[5 * n + 1] = 6.0;
    assert_eq!(next_highest(&surface, n, 1, 1), 6.0);
    // Within its reach up across the top edge, at (2, 14): not counted.
    surface[14 * n + 2] = 7.0;
    assert_eq!(next_highest(&surface, n, 1, 1), 6.0);
    let found = peak(&surface, n);
    assert_eq!((found.peak, found.ratio), (10.0, 10.0 / 6.0));
    // Past the middle, the other way.
    assert_eq!(
        (wrapped(3, 8), wrapped(4, 8), wrapped(5, 8)),
        (3.0, 4.0, -3.0)
    );
}

#[test]
fn the_peak_is_refined_by_a_parabola_through_its_neighbours() {
    // A parabola's top a quarter of a pixel to the right, and one with its top on a pixel.
    assert!((fraction(0.5, 1.0, 0.75) - 0.25 / 1.5).abs() < 1e-12);
    let p = |x: f64| 1.0 - (x - 0.3).powi(2);
    assert!((fraction(p(-1.0), p(0.0), p(1.0)) - 0.3).abs() < 1e-12);
    assert_eq!(fraction(0.5, 1.0, 0.5), 0.0);
    // A flat top has nowhere to go.
    assert_eq!(fraction(1.0, 1.0, 1.0), 0.0);
}

#[test]
fn the_window_falls_evenly_to_its_edges_and_the_spectrum_to_a_quarter_cycle() {
    let w = hann(4, 1);
    assert!(
        (w[0] - w[3]).abs() < 1e-15 && (w[1] - w[2]).abs() < 1e-15,
        "{w:?}"
    );
    assert!(
        (w[0] - 0.146_446_609).abs() < 1e-9 && (w[1] - 0.853_553_391).abs() < 1e-9,
        "{w:?}"
    );
    // Each pixel's weight its column's times its row's.
    let square = hann(4, 4);
    assert!((square[4 + 1] - w[1] * w[1]).abs() < 1e-15);
    let s = spectral(16);
    // Frequencies 0, 1/16, 2/16, 3/16, 4/16 and their negatives, in the transform's order.
    assert_eq!(s[0], 1.0);
    assert!((s[1] - s[15]).abs() < 1e-15 && (s[2] - s[14]).abs() < 1e-15);
    assert!((s[2] - 0.5).abs() < 1e-12, "{s:?}");
    assert_eq!((s[4], s[8], s[12]), (0.0, 0.0, 0.0));
}

#[test]
fn an_image_is_windowed_less_its_mean_in_the_corner_of_its_square() {
    let flat = Image::filled(4, 4, 1, 5.0f32).unwrap();
    assert!(
        windowed(flat.view(), &hann(4, 4), 8)
            .iter()
            .all(|c| c.norm() == 0.0)
    );
    let ramp = Image::new(4, 2, 1, vec![1.0f32, 2.0, 3.0, 4.0, 1.0, 2.0, 3.0, 4.0]).unwrap();
    let window = hann(4, 2);
    let square = windowed(ramp.view(), &window, 8);
    assert_eq!(square.len(), 64);
    for y in 0..8 {
        for x in 0..8 {
            let c = square[y * 8 + x];
            let want = if x < 4 && y < 2 {
                (x as f64 - 1.5) * window[y * 4 + x]
            } else {
                0.0
            };
            assert!(
                (c.re - want).abs() < 1e-12 && c.im == 0.0,
                "({x}, {y}): {c:?}"
            );
        }
    }
}

#[test]
fn the_second_pass_is_over_the_overlap_where_there_is_room_for_it() {
    // Room for the whole square, as near the middle as the shift allows.
    assert_eq!(
        aligned(64, 48, 32, [-5, 2]),
        Some([Rect::new(16, 8, 32, 32), Rect::new(11, 10, 32, 32)])
    );
    // No room beyond the square: the first's part the second shows too, and its own.
    assert_eq!(
        aligned(256, 256, 256, [-40, 30]),
        Some([Rect::new(40, 0, 216, 226), Rect::new(0, 30, 216, 226)])
    );
    // An overlap under 8 across, or down: no second pass.
    assert_eq!(aligned(12, 64, 16, [-5, 2]), None);
    assert_eq!(aligned(64, 12, 16, [2, -5]), None);
    assert_eq!(
        aligned(13, 64, 16, [-5, 0]),
        Some([Rect::new(5, 24, 8, 16), Rect::new(0, 24, 8, 16)])
    );
    assert_eq!((floor_power_of_two(0), floor_power_of_two(1)), (0, 1));
    assert_eq!(
        (floor_power_of_two(600), floor_power_of_two(1_024)),
        (512, 1_024)
    );
}
