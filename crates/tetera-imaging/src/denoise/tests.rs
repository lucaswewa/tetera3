//! Denoising: the window's exact mean, and what starts it again; the bilateral filter's
//! tables, its definition at every pixel, what it keeps and what it takes out. Ported from
//! Tetera's `denoise.rs`'s tests, on images of bytes and words.

use super::*;
use crate::pattern::{noisy, psnr, test_pattern};

fn grey(values: &[u16]) -> Image<u16> {
    Image::new(values.len() as u32, 1, 1, values.to_vec()).unwrap()
}

fn push(t: &mut TemporalMean<u16>, values: &[u16]) -> Vec<u16> {
    t.push(grey(values).view()).unwrap().samples().to_vec()
}

#[test]
fn the_window_is_the_exact_mean_of_its_last_frames() {
    let mut t = TemporalMean::new(3).unwrap();
    assert!(t.is_empty());
    assert_eq!(push(&mut t, &[10, 100]), [10, 100]);
    assert_eq!(push(&mut t, &[20, 101]), [15, 101], "100.5 rounds up");
    assert_eq!(push(&mut t, &[30, 102]), [20, 101]);
    assert_eq!(
        push(&mut t, &[40, 103]),
        [30, 102],
        "10 has left the window"
    );
    assert_eq!(push(&mut t, &[50, 0]), [40, 68]);
    assert_eq!((t.len(), t.is_empty()), (3, false));
    // Bytes, RGB, on padded rows: each sample's own mean.
    let mut bytes = TemporalMean::<u8>::new(2).unwrap();
    let first = [1u8, 2, 3, 99, 250, 251, 252, 99];
    let second = [2u8, 2, 4, 99, 255, 255, 255, 99];
    bytes
        .push(ImageRef::new(1, 2, 3, 4, &first).unwrap())
        .unwrap();
    let mean = bytes
        .push(ImageRef::new(1, 2, 3, 4, &second).unwrap())
        .unwrap();
    assert_eq!(
        mean.samples(),
        [2, 2, 4, 253, 253, 254],
        "the padding left out"
    );
}

#[test]
fn a_frame_of_another_shape_or_a_reset_starts_the_window_again() {
    let mut t = TemporalMean::new(4).unwrap();
    push(&mut t, &[100, 100]);
    push(&mut t, &[200, 200]);
    t.reset();
    assert_eq!(push(&mut t, &[7, 9]), [7, 9], "the new view alone");
    assert_eq!(t.len(), 1);
    assert_eq!(push(&mut t, &[1, 2, 3]), [1, 2, 3]);
    assert_eq!(t.len(), 1, "wider: started again");
    let rgb = Image::new(1, 1, 3, vec![5u16, 6, 7]).unwrap();
    assert_eq!(t.push(rgb.view()).unwrap().samples(), [5, 6, 7]);
    assert_eq!(t.len(), 1, "RGB: started again");
    for refused in [0, MAX_WINDOW + 1] {
        let e = TemporalMean::<u16>::new(refused).unwrap_err();
        assert!(e.message().contains("holds 1 to 64 frames"), "{e}");
    }
    assert!(TemporalMean::<u8>::new(MAX_WINDOW).is_ok());
}

#[test]
fn averaging_lowers_the_noise_as_the_square_root_of_the_frames() {
    let clean = vec![2_000u16; 64 * 64];
    let mut t = TemporalMean::new(16).unwrap();
    let mut last = Vec::new();
    for seed in 0..16 {
        let frame = Image::new(64, 64, 1, noisy(&clean, 40.0, 4_095, seed)).unwrap();
        last = t.push(frame.view()).unwrap().samples().to_vec();
    }
    let sd = |v: &[u16]| {
        let sum: f64 = v.iter().map(|&x| (f64::from(x) - 2_000.0).powi(2)).sum();
        (sum / v.len() as f64).sqrt()
    };
    let (one, sixteen) = (sd(&noisy(&clean, 40.0, 4_095, 0)), sd(&last));
    assert!(
        (one / sixteen - 4.0).abs() < 0.6,
        "σ {one:.1} to {sixteen:.1}: about 4 times less"
    );
}

#[test]
fn the_tables_fall_away_from_the_centre_and_with_the_difference() {
    let f = Bilateral::new(1.5, 100.0).unwrap();
    assert_eq!((f.radius(), f.sigmas()), (3, (1.5, 100.0)));
    let side = 7;
    assert_eq!(f.spatial().len(), side * side);
    assert_eq!(
        f.spatial()[side * side / 2],
        BILATERAL_ONE,
        "the centre weighs 1"
    );
    for dy in 0..side {
        for dx in 0..side {
            assert_eq!(
                f.spatial()[dy * side + dx],
                f.spatial()[(side - 1 - dy) * side + (side - 1 - dx)],
                "symmetric"
            );
        }
    }
    assert!(f.spatial()[0] < f.spatial()[1] && f.spatial()[1] < f.spatial()[side * side / 2]);
    assert_eq!(f.range()[0], BILATERAL_ONE);
    assert!(f.range().windows(2).all(|w| w[0] >= w[1]), "never rises");
    // exp(−½) of 32,768 at one σ.
    assert_eq!(f.range()[100], (32_768.0 * (-0.5f64).exp()).round() as u16);
    assert_eq!(f.range()[RANGE_ENTRIES - 1], 0);
    assert_eq!(Bilateral::new(0.4, 1.0).unwrap().radius(), 1);
    assert_eq!(Bilateral::new(3.5, 1.0).unwrap().radius(), MAX_RADIUS);
    for (s, r) in [
        (0.0, 10.0),
        (3.6, 10.0),
        (1.0, 0.0),
        (1.0, f64::NAN),
        (f64::NAN, 1.0),
        (1.0, f64::INFINITY),
    ] {
        assert!(Bilateral::new(s, r).is_err(), "{s}, {r}");
    }
}

/// The filter at one pixel, written out plainly from its definition and the tables.
fn by_hand<T: Integer>(image: &Image<T>, f: &Bilateral, x: i32, y: i32) -> Vec<u32> {
    let (w, h) = (image.width() as i32, image.height() as i32);
    let c = usize::from(image.channels());
    let r = f.radius() as i32;
    let pixel = |px: i32, py: i32| -> Vec<u32> {
        let p = image.pixel(mirror(px, w) as u32, mirror(py, h) as u32);
        p.unwrap().iter().map(|v| (*v).into()).collect()
    };
    let centre = pixel(x, y);
    let (mut sums, mut total) = (vec![0u64; c], 0u64);
    for (j, dy) in (-r..=r).enumerate() {
        for (i, dx) in (-r..=r).enumerate() {
            let p = pixel(x + dx, y + dy);
            let diff = |k: usize| p[k].abs_diff(centre[k]);
            let d = if c == 3 {
                (diff(0) + 2 * diff(1) + diff(2)) / 4
            } else {
                diff(0)
            };
            let weight = u64::from(f.spatial()[j * (2 * r as usize + 1) + i])
                * u64::from(f.range()[d as usize]);
            total += weight;
            for k in 0..c {
                sums[k] += weight * u64::from(p[k]);
            }
        }
    }
    sums.iter()
        .map(|&s| ((s + total / 2) / total) as u32)
        .collect()
}

/// A test pattern of `w × h` of `c` channels, noisy, in 12 bits.
fn pattern(w: u32, h: u32, c: u8) -> Image<u16> {
    let base = test_pattern(w, h, 12);
    let values: Vec<u16> = match c {
        3 => base.samples().to_vec(),
        _ => base.samples().iter().step_by(3).copied().collect(),
    };
    Image::new(w, h, c, noisy(&values, 70.0, 4_095, u64::from(w))).unwrap()
}

#[test]
fn the_filter_is_its_definition_at_every_pixel() {
    for (w, h, c, s, r) in [
        (9, 7, 1, 1.5, 60.0),
        (8, 6, 3, 1.0, 120.0),
        (11, 9, 3, 2.5, 300.0),
        (16, 8, 1, 3.5, 30.0),
    ] {
        let image = pattern(w, h, c);
        let f = Bilateral::new(s, r).unwrap();
        let out = bilateral(image.view(), &f).unwrap();
        // Bytes: the same, a sixteenth of the counts.
        let bytes = image.map(|v| (v >> 4) as u8);
        let out_bytes = bilateral(bytes.view(), &f).unwrap();
        for y in 0..h {
            for x in 0..w {
                let got: Vec<u32> = out
                    .pixel(x, y)
                    .unwrap()
                    .iter()
                    .map(|v| (*v).into())
                    .collect();
                let want = by_hand(&image, &f, x as i32, y as i32);
                assert_eq!(got, want, "{w} × {h} × {c}, ({x}, {y})");
                let got = out_bytes.pixel(x, y).unwrap().iter().map(|v| u32::from(*v));
                let want = by_hand(&bytes, &f, x as i32, y as i32);
                assert_eq!(got.collect::<Vec<_>>(), want, "bytes, ({x}, {y})");
            }
        }
    }
}

#[test]
fn flat_stays_flat_and_an_edge_stays_an_edge() {
    let f = Bilateral::new(1.5, 50.0).unwrap();
    let flat = Image::new(16, 12, 3, [500u16, 1_000, 1_500].repeat(16 * 12)).unwrap();
    assert_eq!(
        bilateral(flat.view(), &f).unwrap().samples(),
        flat.samples()
    );
    // A step of 1,000 between two halves: far beyond σr, so it stays sharp.
    let step: Vec<u16> = (0..12)
        .flat_map(|_| (0..16).map(|x| if x < 8 { 1_000 } else { 2_000 }))
        .collect();
    let edge = Image::new(16, 12, 1, step).unwrap();
    assert_eq!(
        bilateral(edge.view(), &f).unwrap().samples(),
        edge.samples()
    );
}

#[test]
fn noise_falls_in_flat_regions_and_the_psnr_rises() {
    // Noise of σ 80 in 12 bits, filtered with σs 1 and σr 2σ. On the pattern's smooth top
    // band, the PSNR rises by about 7 dB; on the whole pattern, whose zone plate holds detail
    // finer than the filter's window, by about 3.
    let f = Bilateral::new(1.0, 160.0).unwrap();
    let full = test_pattern(96, 96, 12);
    let smooth = Image::new(96, 32, 3, full.samples()[..96 * 32 * 3].to_vec()).unwrap();
    for (clean, gain) in [(smooth, 5.0), (full, 2.5)] {
        let n = Image::new(
            clean.width(),
            clean.height(),
            3,
            noisy(clean.samples(), 80.0, 4_095, 7),
        )
        .unwrap();
        let out = bilateral(n.view(), &f).unwrap();
        let (before, after) = (
            psnr(clean.view(), n.view(), 4_095).unwrap(),
            psnr(clean.view(), out.view(), 4_095).unwrap(),
        );
        assert!(
            after > before + gain,
            "{} rows: {before:.2} dB to {after:.2} dB",
            clean.height()
        );
    }
}

#[test]
fn images_the_filter_cant_take_are_refused() {
    let f = Bilateral::new(1.5, 50.0).unwrap();
    let rgba = Image::new(8, 8, 4, vec![0u16; 256]).unwrap();
    assert_eq!(
        bilateral(rgba.view(), &f).unwrap_err().message(),
        "the bilateral filter takes grey or RGB, not 4 channels"
    );
    let small = Image::new(3, 8, 1, vec![0u16; 24]).unwrap();
    assert_eq!(
        bilateral(small.view(), &f).unwrap_err().message(),
        "a bilateral filter of radius 3 needs an image larger than that, not 3 × 8"
    );
    let four = Image::new(4, 4, 1, vec![0u16; 16]).unwrap();
    assert!(
        bilateral(four.view(), &f).is_ok(),
        "a radius below the size"
    );
}
