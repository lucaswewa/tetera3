//! The loop's arithmetic, and the bright end's measurement, on frames made here. The loop
//! on the simulator's camera, and on the HAL's fake, is in the crate's tests.

use super::*;
use tetera_ext_api::core::Frame;
use tetera_ext_api::core::frame::{BayerPattern, FrameLayout, FramePool, HostAllocator};

/// The simulator's limits: 0.01 ms to 100 ms, by the settings, and a gain of 1 to 16.
fn limits() -> Limits {
    Limits {
        shortest: 0.01,
        longest: 100.0,
        gain: Some((1.0, 16.0)),
    }
}

fn at(exposure_ms: f64, gain: f64) -> Setting {
    Setting {
        exposure_ms,
        gain: Some(gain),
    }
}

fn level(level: f64) -> Measured {
    Measured {
        level,
        clipped: level >= CLIPS,
    }
}

fn set(next: Next) -> Setting {
    match next {
        Next::Set(setting) => setting,
        other => panic!("{other:?}"),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * b.abs().max(1.0)
}

#[test]
fn a_bright_end_within_the_tolerance_is_settled() {
    for found in [0.65, 0.7, 0.75] {
        assert_eq!(
            next(&limits(), at(10.0, 1.0), level(found), 0.7, 0.05),
            Next::Settled
        );
    }
    assert_ne!(
        next(&limits(), at(10.0, 1.0), level(0.64), 0.7, 0.05),
        Next::Settled
    );
}

#[test]
fn the_exposure_moves_by_the_ratio_of_the_target_to_the_bright_end() {
    let longer = set(next(&limits(), at(2.0, 1.0), level(0.2), 0.7, 0.05));
    assert!(close(longer.exposure_ms, 7.0), "{longer:?}");
    assert_eq!(longer.gain, Some(1.0), "the gain stays at its least");
    let shorter = set(next(&limits(), at(20.0, 1.0), level(0.9), 0.7, 0.05));
    assert!(close(shorter.exposure_ms, 20.0 * 0.7 / 0.9), "{shorter:?}");
}

#[test]
fn it_moves_sixteen_times_at_most_and_comes_down_fourfold_from_a_frame_that_clips() {
    let dark = set(next(&limits(), at(0.1, 1.0), level(0.001), 0.7, 0.05));
    assert!(close(dark.exposure_ms, 1.6), "{dark:?}");
    let black = set(next(&limits(), at(0.1, 1.0), level(0.0), 0.7, 0.05));
    assert!(close(black.exposure_ms, 1.6), "{black:?}");
    let clipped = set(next(&limits(), at(40.0, 1.0), level(1.0), 0.7, 0.05));
    assert!(close(clipped.exposure_ms, 10.0), "{clipped:?}");
    // Within 1 % of full scale is clipped, though it measures less.
    assert!(level(0.995).clipped && !level(0.98).clipped);
}

#[test]
fn past_the_longest_exposure_the_gain_rises_and_coming_down_it_falls_first() {
    let gained = set(next(&limits(), at(80.0, 1.0), level(0.35), 0.7, 0.05));
    assert!(close(gained.exposure_ms, 100.0), "{gained:?}");
    assert!(close(gained.gain.unwrap(), 1.6), "{gained:?}");
    let less = set(next(&limits(), at(100.0, 4.0), level(0.875), 0.7, 0.05));
    assert!(close(less.exposure_ms, 100.0), "{less:?}");
    assert!(close(less.gain.unwrap(), 3.2), "{less:?}");
    let shorter = set(next(&limits(), at(100.0, 1.2), level(1.0), 0.7, 0.05));
    assert!(
        close(shorter.gain.unwrap(), 1.0),
        "the least first: {shorter:?}"
    );
    assert!(close(shorter.exposure_ms, 30.0), "{shorter:?}");
}

#[test]
fn a_view_too_dark_or_too_bright_to_set_is_said() {
    let most = next(&limits(), at(100.0, 16.0), level(0.3), 0.7, 0.05);
    assert_eq!(most, Next::TooDark);
    let least = next(&limits(), at(0.01, 1.0), level(1.0), 0.7, 0.05);
    assert_eq!(least, Next::TooBright);
    // Not yet at the most gain: it rises first.
    assert_ne!(
        next(&limits(), at(100.0, 8.0), level(0.3), 0.7, 0.05),
        Next::TooDark
    );
}

#[test]
fn a_camera_without_a_gain_has_its_exposure_alone() {
    let bare = Limits {
        gain: None,
        ..limits()
    };
    let none = Setting {
        exposure_ms: 50.0,
        gain: None,
    };
    let longer = set(next(&bare, none, level(0.2), 0.7, 0.05));
    assert_eq!((longer.exposure_ms, longer.gain), (100.0, None));
    let longest = Setting {
        exposure_ms: 100.0,
        gain: None,
    };
    assert_eq!(next(&bare, longest, level(0.2), 0.7, 0.05), Next::TooDark);
}

/// A camera whose bright end is `black` and `per_ms` of full scale for each ms of exposure
/// at a gain of 1, clipping at full scale, as a sensor's counts are linear in the light.
fn model(black: f64, per_ms: f64) -> impl Fn(Setting) -> Measured {
    move |s| {
        let lit = black + per_ms * s.exposure_ms * s.gain.unwrap_or(1.0);
        level(lit.min(1.0))
    }
}

/// The frames the loop takes from `from` to settle on the defaults' target, or what it
/// stopped at.
fn settle(camera: impl Fn(Setting) -> Measured, from: Setting) -> (u32, Next, Setting) {
    let mut now = from;
    for frames in 1..=16 {
        match next(&limits(), now, camera(now), 0.7, 0.05) {
            Next::Set(setting) => now = setting,
            other => return (frames, other, now),
        }
    }
    panic!("not settled in 16 frames, at {now:?}");
}

#[test]
fn the_loop_settles_from_far_below_and_far_above_on_the_defaults() {
    // The simulator's light: about 4 % of full scale a ms, over a black level of 2.4 %.
    let camera = model(0.024, 0.04);
    for from in [
        at(0.01, 1.0),
        at(10.0, 1.0),
        at(5_000.0, 1.0),
        at(100.0, 16.0),
    ] {
        let (frames, ended, now) = settle(&camera, from);
        assert_eq!(ended, Next::Settled, "from {from:?}");
        assert!(frames <= 8, "{frames} frames from {from:?}");
        let found = camera(now).level;
        assert!((found - 0.7).abs() <= 0.05, "{found} from {from:?}");
        assert!(
            close(now.gain.unwrap(), 1.0),
            "the gain stays least: {now:?}"
        );
    }
    // A dim light: the exposure goes to its longest, then the gain makes up the rest.
    let dim = model(0.024, 0.001);
    let (_, ended, now) = settle(&dim, at(10.0, 1.0));
    assert_eq!(ended, Next::Settled);
    assert!(close(now.exposure_ms, 100.0), "{now:?}");
    assert!((6.0..8.0).contains(&now.gain.unwrap()), "{now:?}");
    // No light at all: too dark, at the longest and the most gain.
    let off = model(0.024, 0.0);
    assert_eq!(settle(&off, at(10.0, 1.0)).1, Next::TooDark);
    // A light too bright to set.
    let glare = model(0.024, 1_000.0);
    assert_eq!(settle(&glare, at(10.0, 1.0)).1, Next::TooBright);
}

/// A `width` × `height` frame of `format`, each sample `sample(x, y, s)`.
fn frame(
    format: PixelFormat,
    width: u32,
    height: u32,
    sample: impl Fn(u32, u32, usize) -> u16,
) -> Frame {
    let layout = FrameLayout::new(format, width, height).unwrap();
    let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
    let mut frame = pool.take().unwrap();
    let per = format.samples_per_pixel();
    let size = format.bytes_per_sample();
    let stride = layout.stride;
    let data = frame.data_mut();
    for y in 0..height {
        for x in 0..width {
            for s in 0..per {
                let i = y as usize * stride + (x as usize * per + s) * size;
                let value = sample(x, y, s);
                if size == 2 {
                    data[i..i + 2].copy_from_slice(&value.to_le_bytes());
                } else {
                    data[i] = u8::try_from(value).unwrap();
                }
            }
        }
    }
    frame.freeze()
}

#[test]
fn the_bright_end_is_the_brightest_colours_percentile() {
    let bayer = PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap();
    // Red at 2867 counts, 70 % of 4095, the greens at 2000, blue at 1000, and a hot pixel
    // in each colour that the 99.9th percentile leaves out.
    let mosaic = frame(bayer, 100, 100, |x, y, _| match (x % 2, y % 2) {
        _ if (x, y) == (50, 50) || (x, y) == (51, 51) || (x, y) == (51, 50) => 4095,
        (0, 0) => 2867,
        (1, 1) => 1000,
        _ => 2000,
    });
    let measured = bright_end(&mosaic, 99.9).unwrap();
    assert!((measured.level - 0.7).abs() < 1e-3, "{measured:?}");
    assert!(!measured.clipped);
    // At the 100th, the hot pixels are the bright end, and it clips.
    assert!(bright_end(&mosaic, 100.0).unwrap().clipped);
}

#[test]
fn grey_and_rgb_frames_are_measured_too() {
    let grey = frame(
        PixelFormat::Mono8,
        64,
        64,
        |x, _, _| if x < 32 { 51 } else { 204 },
    );
    assert!((bright_end(&grey, 99.9).unwrap().level - 0.8).abs() < 1e-9);
    let rgb = frame(PixelFormat::Rgb16, 16, 16, |_, _, s| [100, 200, 39_321][s]);
    let measured = bright_end(&rgb, 50.0).unwrap();
    assert!((measured.level - 0.6).abs() < 1e-4, "{measured:?}");
    let mono12 = PixelFormat::Mono16 {
        significant_bits: 12,
    };
    let saturated = frame(mono12, 8, 8, |_, _, _| 4095);
    assert!(bright_end(&saturated, 99.9).unwrap().clipped);
    let floats = PixelFormat::PlanarF32 { planes: 1 };
    let layout = FrameLayout::new(floats, 4, 4).unwrap();
    let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
    let error = bright_end(&pool.take().unwrap().freeze(), 99.9).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidArgument);
}

#[test]
fn the_percentile_is_the_least_value_that_many_reach() {
    let mut histogram = vec![0u32; 10];
    histogram[2] = 90;
    histogram[9] = 10;
    assert_eq!(at_percentile(&histogram, 90.0), Some(2));
    assert_eq!(at_percentile(&histogram, 90.1), Some(9));
    assert_eq!(at_percentile(&histogram, 100.0), Some(9));
    assert_eq!(
        at_percentile(&histogram, 0.0),
        Some(2),
        "the least value present"
    );
    assert_eq!(at_percentile(&[0; 4], 50.0), None);
}
