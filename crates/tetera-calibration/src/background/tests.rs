//! The background measured and tested on raw frames made here: an empty view, vignetted,
//! in a tinted light, with the sensor's noise, and fields with a sample in them. The
//! simulator's own frames test it in `tetera-wf-calibration`'s tests.

use super::field::tests::{frame, rggb12};
use super::*;
use serde_json::{Value, json};
use tetera_core::frame::Binning;
use tetera_core::{ErrorKind, Frame, PixelFormat};
use tetera_ui_api::MemorySettings;

const WIDTH: u32 = 640;
const HEIGHT: u32 = 480;

/// The light's colour through bare glass, as a raw frame sees it: not white-balanced.
const TINT: [f64; 3] = [0.82, 1.0, 0.64];

/// A number in -1 to 1 for each site and `seed`: the sensor's noise, the same each run.
fn noise(x: u32, y: u32, seed: u64) -> f64 {
    let mut h = u64::from(x) << 32 ^ u64::from(y) ^ seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= h >> 33;
    h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    h ^= h >> 33;
    h = h.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    h ^= h >> 33;
    (h % 20_001) as f64 / 10_000.0 - 1.0
}

/// How much of the light reaches the site at `x`, `y`: the vignetting, 15 % down at the
/// corners.
fn vignetting(x: u32, y: u32) -> f64 {
    let (dx, dy) = (
        f64::from(x) / f64::from(WIDTH) - 0.5,
        f64::from(y) / f64::from(HEIGHT) - 0.5,
    );
    1.0 - 0.15 * (dx * dx + dy * dy) / 0.5
}

/// A 640 × 480 RGGB frame at 12 bits: the light at `level` of full scale through the
/// glass, less what `absorbed(x, y, colour)` takes, with noise of `seed`, over a black level
/// of 100.
fn view(level: f64, seed: u64, absorbed: impl Fn(u32, u32, usize) -> f64) -> Frame {
    frame(rggb12(), WIDTH, HEIGHT, |x, y, _| {
        let colour = match (x % 2, y % 2) {
            (0, 0) => 0,
            (1, 1) => 2,
            _ => 1,
        };
        let light = level * 4095.0 * TINT[colour] * vignetting(x, y);
        let counts = 100.0 + light * (1.0 - absorbed(x, y, colour)) + 25.0 * noise(x, y, seed);
        counts.clamp(0.0, 4095.0) as u16
    })
}

fn empty(seed: u64) -> Frame {
    view(0.6, seed, |_, _, _| 0.0)
}

/// What an H&E stain takes of each colour: green most, so it looks pink.
const PINK: [f64; 3] = [0.15, 0.55, 0.3];

/// A stain over the left `share` of the field, in stripes four sites wide that take
/// `PINK`, and half as much between them.
fn stained(share: f64, seed: u64) -> Frame {
    view(0.6, seed, move |x, _, colour| {
        if f64::from(x) >= share * f64::from(WIDTH) {
            return 0.0;
        }
        PINK[colour] * if (x / 4) % 2 == 0 { 1.0 } else { 0.5 }
    })
}

fn setup_of(frame: &Frame) -> Setup {
    let layout = frame.layout();
    Setup {
        camera: "Made in a test".into(),
        serial: None,
        mode: 0,
        format: layout.format,
        binning: Binning::NONE,
        roi: None,
        width: layout.width,
        height: layout.height,
        objective: Some("10x".into()),
    }
}

fn measure(frame: &Frame, detection: Detection) -> Result<Background> {
    Background::measure(frame, setup_of(frame), UtcTime::UNIX_EPOCH, detection)
}

fn colour() -> Detection {
    Detection {
        detector: Detector::Colour,
        ..Detection::default()
    }
}

#[test]
fn an_empty_view_is_measured_at_the_backgrounds_binning_and_white() {
    let background = measure(&empty(1), Detection::default()).unwrap();
    assert_eq!(background.binning, 2, "640 across, binned to 320");
    assert_eq!((background.width, background.height), (320, 240));
    assert!(!background.monochrome);
    // The white is each colour's mean: the light's tint, over the black level.
    let ratio = |c: usize| (background.white[c] - 100.0) / (background.white[1] - 100.0);
    assert!((ratio(0) - TINT[0]).abs() < 0.01, "{:?}", background.white);
    assert!((ratio(2) - TINT[2]).abs() < 0.01, "{:?}", background.white);
    // Divided by it, the glass is grey wherever the vignetting darkens it.
    let Statistics { means, deviations } = background.field;
    assert!((means[0] - 100.0).abs() < 1.0, "{means:?}");
    assert!(means[1].abs() < 1.0 && means[2].abs() < 1.0, "{means:?}");
    assert!(
        deviations.iter().all(|d| *d >= DEVIATION_FLOOR),
        "{deviations:?}"
    );
    assert_eq!(background.cells.len(), GRID * GRID);
    assert!(background.texture.iter().all(|d| *d >= DEVIATION_FLOOR));
}

#[test]
fn the_empty_view_tests_as_background_by_either_detector() {
    for detection in [Detection::default(), colour()] {
        let background = measure(&empty(1), detection).unwrap();
        for seed in [1, 2] {
            let verdict = background.test(&empty(seed), &detection).unwrap();
            assert!(!verdict.sample, "{seed}: {verdict}");
            assert!(verdict.coverage < 1.0, "{seed}: {verdict}");
        }
    }
}

#[test]
fn a_stained_field_holds_a_sample_by_either_detector() {
    for detection in [Detection::default(), colour()] {
        let background = measure(&empty(1), detection).unwrap();
        let verdict = background.test(&stained(0.5, 3), &detection).unwrap();
        assert!(verdict.sample, "{verdict}");
        assert!((40.0..=60.0).contains(&verdict.coverage), "{verdict}");
        // A field a tenth stained covers too little of it to be a sample.
        let edge = background.test(&stained(0.1, 4), &detection).unwrap();
        assert!(!edge.sample && edge.coverage > 0.0, "{edge}");
    }
}

#[test]
fn a_change_in_the_lights_colour_is_sample_by_colour_but_not_by_texture() {
    // As microscope's P27 found: colour alone takes a tinted background for sample, which
    // is why texture is the default.
    let tinted = view(0.6, 5, |_, _, colour| [0.0, 0.25, 0.1][colour]);
    let by_colour = measure(&empty(1), colour()).unwrap();
    assert!(by_colour.test(&tinted, &colour()).unwrap().sample);
    let by_texture = measure(&empty(1), Detection::default()).unwrap();
    let verdict = by_texture.test(&tinted, &Detection::default()).unwrap();
    assert!(!verdict.sample, "{verdict}");
}

#[test]
fn a_view_too_dark_clipped_or_blank_is_refused_saying_what_to_do() {
    let refused = |frame: Frame, words: &str| {
        let error = measure(&frame, Detection::default()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument, "{error}");
        assert!(error.to_string().contains(words), "{error}");
    };
    refused(view(0.03, 1, |_, _, _| 0.0), "too dark to measure");
    refused(view(1.3, 1, |_, _, _| 0.0), "the view clips");
    let blank = frame(rggb12(), WIDTH, HEIGHT, |_, _, _| 2000);
    refused(blank, "doesn't vary");
}

#[test]
fn a_field_of_another_size_or_format_is_refused() {
    let background = measure(&empty(1), Detection::default()).unwrap();
    let small = frame(rggb12(), 320, 240, |_, _, _| 2000);
    let error = background.test(&small, &Detection::default()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidArgument);
    assert!(
        error.to_string().contains("measure the background again"),
        "{error}"
    );
    let grey = frame(
        PixelFormat::Mono16 {
            significant_bits: 12,
        },
        WIDTH,
        HEIGHT,
        |_, _, _| 2000,
    );
    assert!(background.test(&grey, &Detection::default()).is_err());
}

#[test]
fn a_detection_out_of_range_is_refused() {
    let background = measure(&empty(1), Detection::default()).unwrap();
    for wrong in [
        Detection {
            tolerance: 0.0,
            ..Detection::default()
        },
        Detection {
            coverage: 101.0,
            ..Detection::default()
        },
        Detection {
            tolerance: f64::NAN,
            ..Detection::default()
        },
    ] {
        let error = background.test(&empty(2), &wrong).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument, "{error}");
    }
    let refused = Detection {
        coverage: -1.0,
        ..Detection::default()
    };
    assert!(measure(&empty(1), refused).is_err());
}

/// A 640 × 480 grey frame at 8 bits: the light at `level` of full scale, vignetted, less
/// what `absorbed(x, y)` takes, with noise of `seed`.
fn grey(level: f64, seed: u64, absorbed: impl Fn(u32, u32) -> f64) -> Frame {
    frame(PixelFormat::Mono8, WIDTH, HEIGHT, |x, y, _| {
        let light = level * 255.0 * vignetting(x, y) * (1.0 - absorbed(x, y));
        (4.0 + light + 2.0 * noise(x, y, seed)).clamp(0.0, 255.0) as u16
    })
}

#[test]
fn a_grey_cameras_background_varies_in_lightness_alone() {
    let background = measure(&grey(0.6, 1, |_, _| 0.0), Detection::default()).unwrap();
    assert!(background.monochrome);
    assert_eq!(background.binning, 2);
    assert_eq!(background.field.means[1..], [0.0, 0.0]);
    assert_eq!(background.field.deviations[1..], [DEVIATION_FLOOR; 2]);
    assert_eq!(background.texture[1..], [DEVIATION_FLOOR; 2]);
    let detection = Detection::default();
    let empty = background
        .test(&grey(0.6, 2, |_, _| 0.0), &detection)
        .unwrap();
    assert!(!empty.sample, "{empty}");
    let striped = grey(0.6, 3, |x, _| {
        if x < 400 && (x / 4) % 2 == 0 {
            0.5
        } else {
            0.0
        }
    });
    let verdict = background.test(&striped, &detection).unwrap();
    assert!(verdict.sample, "{verdict}");
    // It sees no colour.
    let error = background.test(&striped, &colour()).unwrap_err();
    assert!(error.to_string().contains("monochrome"), "{error}");
    assert!(measure(&grey(0.6, 1, |_, _| 0.0), colour()).is_err());
}

#[test]
fn the_record_reads_back_and_a_stale_one_is_missing() {
    let frame = empty(1);
    let background = measure(&frame, colour()).unwrap();
    let store = MemorySettings::new();
    let setup = setup_of(&frame);
    assert_eq!(current(&store, &setup).unwrap(), None);
    crate::save(&store, &background).unwrap();
    assert_eq!(current(&store, &setup).unwrap(), Some(background.clone()));
    let moved = Setup {
        objective: Some("20x".into()),
        ..setup
    };
    assert_eq!(current(&store, &moved).unwrap(), None, "another objective");
    let json = serde_json::to_value(&background).unwrap();
    let Value::Object(fields) = &json else {
        panic!("{json}")
    };
    let mut keys: Vec<&str> = fields.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "binning",
            "cells",
            "detection",
            "field",
            "height",
            "made",
            "monochrome",
            "setup",
            "texture",
            "white",
            "width",
        ]
    );
    assert_eq!(
        json["detection"],
        json!({"detector": "colour", "tolerance": 7.0, "coverage": 25.0})
    );
    assert_eq!(json["made"], json!("1970-01-01T00:00:00Z"));
    // A detection kept in part reads with the rest by default.
    let partial: Detection = serde_json::from_value(json!({"tolerance": 5})).unwrap();
    assert_eq!(partial.detector, Detector::Texture);
    assert_eq!((partial.tolerance, partial.coverage), (5.0, 25.0));
}

#[test]
fn a_verdict_says_what_it_found() {
    let verdict = Verdict {
        sample: true,
        coverage: 43.2,
        detection: Detection::default(),
    };
    assert_eq!(
        verdict.to_string(),
        "sample: 43 % of the field by its texture, more than 25 %"
    );
    let verdict = Verdict {
        sample: false,
        coverage: 3.0,
        detection: colour(),
    };
    assert_eq!(
        verdict.to_string(),
        "background: 3 % of the field by its colour, no more than 25 %"
    );
}
