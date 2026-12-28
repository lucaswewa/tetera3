//! GenICam's standard features mapped to the HAL: what each shape of camera can do, how it
//! is set as it opens, how a configuration is written, and its other features passed
//! through.

mod common;

use common::rig;
use serde_json::json;
use std::time::Duration;
use tetera_core::frame::{BayerPattern, Binning};
use tetera_core::{ErrorKind, PixelFormat, Rect};
use tetera_genicam::FeatureValue;
use tetera_genicam::fake::{Fault, Shape};
use tetera_hal::{
    Auto, BinningMode, Camera, CameraConfig, CameraEvent, FeatureKind, ModeField, RoiSteps, Span,
    Stamps, Trigger,
};

fn mono16(bits: u8) -> PixelFormat {
    PixelFormat::Mono16 {
        significant_bits: bits,
    }
}

fn bayer16(pattern: BayerPattern, bits: u8) -> PixelFormat {
    PixelFormat::Bayer16 {
        pattern,
        significant_bits: bits,
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// A frame rate of one frame every `bytes` at the fake's 100 MB/s.
fn link_fps(bytes: f64) -> f64 {
    1.0 / Duration::from_secs_f64(bytes / 100e6).as_secs_f64()
}

fn entry(v: &str) -> Option<FeatureValue> {
    Some(FeatureValue::Enumeration(v.into()))
}

fn flag(v: bool) -> Option<FeatureValue> {
    Some(FeatureValue::Boolean(v))
}

#[test]
fn every_standard_feature_maps_to_the_hal() {
    let rig = rig(Shape::Full);
    let caps = rig.camera.capabilities();
    assert_eq!(caps.model, "Tetera Fake Full");
    assert_eq!(caps.serial.as_deref(), Some(rig.sdk.serial()));
    let [mode] = &caps.modes[..] else {
        panic!("one mode: {:?}", caps.modes)
    };
    assert_eq!(
        (mode.id, mode.width, mode.height, mode.field, mode.pixel_um),
        (0, 640, 480, ModeField::Full, Some(3.45))
    );
    // The camera's format first, each the HAL's once, YCbCr left out.
    let formats: Vec<PixelFormat> = mode.formats.iter().map(|f| f.format).collect();
    let rggb = BayerPattern::Rggb;
    assert_eq!(
        formats,
        [
            PixelFormat::Mono8,
            mono16(12),
            PixelFormat::Bayer8 { pattern: rggb },
            bayer16(rggb, 12),
            PixelFormat::Rgb8,
        ]
    );
    let exposures: Vec<(f64, f64, Option<f64>)> = (mode.formats.iter())
        .map(|f| {
            (
                f.exposure_ms.span.min,
                f.exposure_ms.span.max,
                f.exposure_ms.step,
            )
        })
        .collect();
    let (eight, twelve) = ((0.02, 10_000.0, Some(0.001)), (0.03, 10_000.0, Some(0.001)));
    assert_eq!(exposures, [eight, twelve, eight, twelve, eight]);
    // As fast as a frame crosses the link: the packed formats in 12 bits a pixel.
    let fps: Vec<f64> = mode.formats.iter().map(|f| f.max_fps).collect();
    let (mono, packed, rgb) = (640.0 * 480.0, 960.0 * 480.0, 1_920.0 * 480.0);
    for (got, bytes) in fps.iter().zip([mono, packed, mono, packed, rgb]) {
        assert!(close(*got, link_fps(bytes)), "{fps:?}");
    }
    let gain = caps.gain.expect("a gain");
    assert_eq!((gain.span.min, gain.step), (1.0, None));
    assert!(
        close(gain.span.max, 10f64.powf(24.0 / 20.0)),
        "24 dB as a factor"
    );
    let balance = caps.white_balance.clone().expect("a white balance");
    assert_eq!(
        (balance.ratio.span, balance.auto),
        (
            Span {
                min: 0.25,
                max: 8.0
            },
            vec![Auto::Off, Auto::Once, Auto::Continuous]
        )
    );
    // A third of 640 isn't a width in steps of 4, so 3 bins only down.
    let factors = |pick: fn(&Binning) -> u8| {
        let mut f: Vec<u8> = caps.binnings.iter().map(pick).collect();
        f.sort_unstable();
        f.dedup();
        f
    };
    assert_eq!(
        (factors(|b| b.x), factors(|b| b.y)),
        (vec![1, 2, 4], vec![1, 2, 3, 4])
    );
    assert_eq!(
        caps.binnings.len(),
        11,
        "every pair but none: {:?}",
        caps.binnings
    );
    assert!(!caps.binnings.contains(&Binning::NONE));
    assert_eq!(caps.binning_modes, [BinningMode::Sum, BinningMode::Average]);
    assert_eq!(
        caps.roi,
        Some(RoiSteps {
            offset: (16, 24),
            size: (16, 24),
            min: (64, 32),
        }),
        "an ROI that every binning cuts in the camera's own steps"
    );
    assert_eq!(
        caps.exposure_auto,
        [Auto::Off, Auto::Once, Auto::Continuous]
    );
    let rate = caps.frame_rate.expect("a frame rate");
    assert_eq!((rate.span.min, rate.span.max), (0.1, 1_000.0));
    assert_eq!(caps.triggers, [Trigger::FreeRun, Trigger::Software]);
    assert_eq!(caps.stamps, Stamps::Camera);
    assert_eq!(rig.camera.config(), caps.default_config());
}

#[test]
fn pylons_emulator_maps_as_it_has_its_features() {
    let rig = rig(Shape::Pylon);
    let caps = rig.camera.capabilities();
    let mode = &caps.modes[0];
    let formats: Vec<PixelFormat> = mode.formats.iter().map(|f| f.format).collect();
    assert_eq!(formats, [PixelFormat::Mono8, mono16(12)]);
    let fps: Vec<f64> = mode.formats.iter().map(|f| f.max_fps).collect();
    assert_eq!(
        fps,
        [100.0, 100.0],
        "as ResultingFrameRateAbs says, whatever it says"
    );
    assert_eq!(
        mode.formats[0].exposure_ms.step, None,
        "pylon's C API gives no step"
    );
    let gain = caps.gain.expect("a gain");
    assert!(close(gain.span.max, 10f64.powf(48.0 / 20.0)));
    assert!(caps.white_balance.is_none());
    assert_eq!(
        caps.roi,
        Some(RoiSteps {
            offset: (32, 96),
            size: (32, 96),
            min: (32, 32),
        })
    );
    assert_eq!(caps.stamps, Stamps::Arrival, "its frames are stamped 0");
    let names: Vec<String> = rig.camera.features().into_iter().map(|f| f.name).collect();
    assert!(!names.iter().any(|n| n == "ExposureTimeAbs"), "{names:?}");
    let file = rig
        .camera
        .features()
        .into_iter()
        .find(|f| f.name == "ImageFilename");
    let file = file.expect("its test image's file");
    assert!(
        !file.writable && file.kind == FeatureKind::Text { max_len: 0 },
        "a string whose longest pylon doesn't say is read only: {file:?}"
    );
}

#[test]
fn vimba_xs_simulator_maps_as_it_has_its_features() {
    let rig = rig(Shape::Vimba);
    let caps = rig.camera.capabilities();
    let mode = &caps.modes[0];
    let gbrg = BayerPattern::Gbrg;
    let formats: Vec<PixelFormat> = mode.formats.iter().map(|f| f.format).collect();
    assert_eq!(
        formats,
        [
            PixelFormat::Rgb8,
            PixelFormat::Mono8,
            mono16(10),
            mono16(12),
            PixelFormat::Bayer8 { pattern: gbrg },
            bayer16(gbrg, 12),
        ],
        "BGR8 offered as RGB, first as the camera's own"
    );
    // No ResultingFrameRate: the most the frame rate takes, enabled, at the least exposure.
    let fps: Vec<f64> = mode.formats.iter().map(|f| f.max_fps).collect();
    let bytes = [2_400.0, 800.0, 1_000.0, 1_200.0, 800.0, 1_200.0].map(|row| row * 600.0);
    for (got, bytes) in fps.iter().zip(bytes) {
        assert!(close(*got, link_fps(bytes)), "{fps:?}");
    }
    let rate = caps.frame_rate.expect("a frame rate, read while enabled");
    assert_eq!(rate.span.min, 1.0);
    assert!(close(rate.span.max, link_fps(480_000.0)), "{rate:?}");
    assert_eq!(
        (
            caps.gain,
            &caps.white_balance,
            &caps.binnings,
            &caps.binning_modes
        ),
        (None, &None, &vec![], &vec![])
    );
    assert_eq!(caps.exposure_auto, [Auto::Off]);
    assert_eq!(
        caps.roi,
        Some(RoiSteps {
            offset: (8, 2),
            size: (8, 2),
            min: (8, 8),
        })
    );
    assert_eq!(
        caps.stamps,
        Stamps::Camera,
        "in nanoseconds, as Vimba X says"
    );
}

#[test]
fn an_older_gige_vision_camera_maps_as_it_has_its_features() {
    let rig = rig(Shape::Old);
    let caps = rig.camera.capabilities();
    let mode = &caps.modes[0];
    let rggb = BayerPattern::Rggb;
    let formats: Vec<PixelFormat> = mode.formats.iter().map(|f| f.format).collect();
    assert_eq!(
        formats,
        [
            PixelFormat::Bayer8 { pattern: rggb },
            bayer16(rggb, 12),
            PixelFormat::Rgb8
        ]
    );
    assert_eq!(
        mode.formats[0].exposure_ms.span.min, 0.035,
        "from ExposureTimeAbs"
    );
    assert_eq!(caps.gain, None, "a gain in its own units isn't the HAL's");
    let balance = caps.white_balance.expect("a white balance");
    assert_eq!(
        (balance.ratio.span.max, balance.auto),
        (3.98, vec![Auto::Off])
    );
    assert_eq!(caps.exposure_auto, [Auto::Off, Auto::Once]);
    let rate = caps.frame_rate.expect("from AcquisitionFrameRateAbs");
    assert_eq!((rate.span.min, rate.span.max), (0.1, 500.0));
    assert_eq!(caps.triggers, [Trigger::FreeRun, Trigger::Software]);
    assert_eq!(
        caps.stamps,
        Stamps::Camera,
        "from GevTimestampTickFrequency"
    );
    let names: Vec<String> = rig.camera.features().into_iter().map(|f| f.name).collect();
    for name in ["GainRaw", "BlackLevelRaw", "GevSCPSPacketSize"] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
    for name in [
        "BalanceRatioRaw",
        "ExposureTimeRaw",
        "GevTimestampTickFrequency",
    ] {
        assert!(!names.iter().any(|n| n == name), "{name} in {names:?}");
    }
}

#[test]
fn a_camera_is_set_as_the_core_drives_it_as_it_opens() {
    let full = rig(Shape::Full);
    let value = |name: &str| full.sdk.value(name);
    assert_eq!(value("ReverseX"), flag(false), "not reversed");
    assert_eq!(value("ChunkModeActive"), flag(false), "no chunks");
    assert_eq!(
        value("AcquisitionFrameRateEnable"),
        flag(false),
        "as fast as it goes"
    );
    for name in ["ExposureAuto", "GainAuto", "BalanceWhiteAuto"] {
        assert_eq!(value(name), entry("Off"), "{name}");
    }
    assert_eq!(
        value("Gain"),
        Some(FeatureValue::Float(0.0)),
        "the least gain"
    );
    assert_eq!(
        value("ExposureTime"),
        Some(FeatureValue::Float(10_000.0)),
        "10 ms"
    );
    let writes = full.sdk.take_writes();
    let balance: Vec<&(String, FeatureValue)> = (writes.iter())
        .filter(|(name, _)| name.starts_with("BalanceRatio"))
        .collect();
    let ratio = |colour: &str| {
        [
            (
                "BalanceRatioSelector".to_owned(),
                FeatureValue::Enumeration(colour.into()),
            ),
            ("BalanceRatio".to_owned(), FeatureValue::Float(1.0)),
        ]
    };
    let neutral: Vec<(String, FeatureValue)> = ["Red", "Green", "Blue"]
        .into_iter()
        .flat_map(ratio)
        .collect();
    assert!(
        balance.ends_with(&neutral.iter().collect::<Vec<_>>()),
        "a neutral white balance, last: {balance:?}"
    );

    let pylon = rig(Shape::Pylon);
    assert_eq!(pylon.sdk.value("AcquisitionMode"), entry("Continuous"));
    assert_eq!(pylon.sdk.value("AcquisitionFrameRateEnable"), flag(false));

    // An acquisition-start trigger on would hold every frame back.
    let old = rig(Shape::Old);
    let writes = old.sdk.take_writes();
    let started = writes.windows(2).any(|w| {
        w[0] == (
            "TriggerSelector".into(),
            FeatureValue::Enumeration("AcquisitionStart".into()),
        ) && w[1]
            == (
                "TriggerMode".into(),
                FeatureValue::Enumeration("Off".into()),
            )
    });
    assert!(started, "{writes:?}");
}

#[test]
fn a_configuration_is_written_in_an_order_every_camera_takes() {
    let rig = rig(Shape::Full);
    let caps = rig.camera.capabilities();
    rig.sdk.take_writes();
    let config = CameraConfig {
        format: mono16(12),
        binning: Binning { x: 2, y: 2 },
        binning_mode: BinningMode::Average,
        roi: Some(Rect::new(64, 48, 256, 192)),
        trigger: Trigger::Software,
        ..caps.default_config()
    };
    rig.camera.configure(&config).expect("a binned ROI");
    let writes = rig.sdk.take_writes();
    let int = |name: &str, v: i64| (name.to_owned(), FeatureValue::Integer(v));
    let enumeration = |name: &str, v: &str| (name.to_owned(), FeatureValue::Enumeration(v.into()));
    let layout = [
        enumeration("PixelFormat", "Mono12p"),
        int("OffsetX", 0),
        int("OffsetY", 0),
        int("BinningHorizontal", 2),
        enumeration("BinningHorizontalMode", "Average"),
        int("BinningVertical", 2),
        enumeration("BinningVerticalMode", "Average"),
        int("Width", 128),
        int("Height", 96),
        int("OffsetX", 32),
        int("OffsetY", 24),
        enumeration("TriggerSelector", "FrameStart"),
        enumeration("TriggerSource", "Software"),
        enumeration("TriggerMode", "On"),
    ];
    assert_eq!(
        writes[..layout.len()],
        layout,
        "the layout, then the trigger"
    );
    let exposure = writes.iter().position(|(n, _)| n == "ExposureTime");
    assert!(
        exposure.is_some_and(|i| i > layout.len()),
        "the exposure written again for the new format, after: {writes:?}"
    );
    assert_eq!(
        rig.event(),
        CameraEvent::Configured {
            config: caps.rounded(&config)
        }
    );

    // While streaming, only what changes is written.
    let frames = rig.stream();
    drop(frames);
    rig.sdk.take_writes();
    let gain = caps.gain.expect("a gain").span.max;
    let brighter = CameraConfig {
        gain: Some(gain),
        ..rig.camera.config()
    };
    rig.camera
        .configure(&brighter)
        .expect("a gain while streaming");
    let written: Vec<String> = rig.sdk.take_writes().into_iter().map(|(n, _)| n).collect();
    assert_eq!(written, ["Gain"]);
    rig.camera.stop().expect("it stops");
}

#[test]
fn a_configuration_the_camera_refuses_is_put_back() {
    let rig = rig(Shape::Full);
    let caps = rig.camera.capabilities();
    let before = rig.camera.config();
    let exposure = rig.sdk.value("ExposureTime");
    rig.sdk.fault(Fault::FailSet("Gain".into()));
    let config = CameraConfig {
        exposure: Duration::from_millis(20),
        gain: Some(2.0),
        ..before.clone()
    };
    let error = rig
        .camera
        .configure(&config)
        .expect_err("the gain is refused");
    assert_eq!(error.kind(), ErrorKind::Hardware);
    assert!(error.to_string().contains("setting Gain"), "{error}");
    assert_eq!(rig.camera.config(), before, "nothing changes");
    assert_eq!(
        rig.sdk.value("ExposureTime"),
        exposure,
        "the exposure put back"
    );
    assert!(rig.events.try_recv().is_err(), "and nothing is said");
    rig.camera
        .configure(&config)
        .expect("taken the second time");
    assert_eq!(rig.camera.config(), caps.rounded(&config));
}

#[test]
fn vendor_features_are_the_cameras_others() {
    let rig = rig(Shape::Full);
    let features = rig.camera.features();
    let names: Vec<&str> = features.iter().map(|f| f.name.as_str()).collect();
    for name in [
        "Gamma",
        "BlackLevel",
        "DeviceTemperature",
        "DeviceUserID",
        "ImageFilename",
        "UserSetDefault",
        "DeviceLinkThroughputLimit",
        "DeviceFirmwareVersion",
        "TestPattern",
        "LineInverter",
        "DigitalShift",
        "SensorPixelWidth",
        "DeviceModelName",
    ] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    for name in [
        "Width",
        "OffsetX",
        "PixelFormat",
        "PayloadSize",
        "Gain",
        "GainAuto",
        "BalanceRatio",
        "BalanceRatioSelector",
        "ExposureTime",
        "ExposureAuto",
        "AcquisitionFrameRate",
        "ResultingFrameRate",
        "TriggerSoftware",
        "BinningHorizontal",
        "ReverseX",
        "ChunkModeActive",
        "UserSetSave",
        "LUTValueAll",
    ] {
        assert!(!names.contains(&name), "{name} isn't a vendor feature");
    }
    let find = |name: &str| features.iter().find(|f| f.name == name).expect(name);
    assert_eq!(
        find("Gamma").label,
        "Gamma correction",
        "GenICam's display name"
    );
    assert_eq!(find("BlackLevel").label, "BlackLevel", "or the name itself");
    let version = find("DeviceFirmwareVersion");
    assert_eq!(
        (version.writable, &version.kind),
        (false, &FeatureKind::Text { max_len: 5 })
    );
    assert!(!find("DeviceTemperature").writable);
    // What the camera keeps through its power is read only, and says why; it writes no
    // differently from any other on the fake, which keeps nothing.
    for name in ["DeviceUserID", "UserSetDefault"] {
        let kept = find(name);
        assert!(!kept.writable && !kept.while_streaming, "{name}");
        let help = kept.help.as_deref().unwrap_or_default();
        assert!(
            help.ends_with("keeps it through its power, so Tetera reads it and never sets it."),
            "{help}"
        );
        assert!(help.starts_with(&format!("The fake's {name}.")), "{help}");
        let value = rig.camera.feature(name).expect("it reads");
        let refused = rig.camera.set_feature(name, &value).unwrap_err();
        assert_eq!(
            (refused.kind(), refused.to_string()),
            (ErrorKind::InvalidArgument, format!("{name} is read only"))
        );
    }
    assert_eq!(
        rig.sdk.value("DeviceUserID"),
        Some(FeatureValue::Text(String::new())),
        "nothing written"
    );
    rig.camera
        .set_feature("ImageFilename", &json!("slide.png"))
        .expect("a string it doesn't keep writes");
    rig.camera.set_feature("Gamma", &json!(2.0)).expect("set");
    assert_eq!(rig.sdk.value("Gamma"), Some(FeatureValue::Float(2.0)));
    assert_eq!(rig.camera.feature("Gamma").expect("read"), json!(2.0));
    assert_eq!(
        rig.camera
            .set_feature("Gamma", &json!(9.0))
            .map_err(|e| e.kind()),
        Err(ErrorKind::InvalidArgument),
        "out of its range"
    );

    // A feature the camera locks while it streams is busy then, and says so after.
    let frames = rig.stream();
    let set = rig
        .camera
        .set_feature("TestPattern", &json!("GreyDiagonalSawtooth8"));
    assert_eq!(set.map_err(|e| e.kind()), Err(ErrorKind::Busy));
    let pattern = rig
        .camera
        .features()
        .into_iter()
        .find(|f| f.name == "TestPattern");
    assert!(!pattern.expect("TestPattern").while_streaming);
    rig.camera
        .set_feature("Gamma", &json!(1.5))
        .expect("Gamma writes while it streams");
    rig.camera.stop().expect("it stops");
    drop(frames);
    rig.camera
        .set_feature("TestPattern", &json!("GreyDiagonalSawtooth8"))
        .expect("and writes once it stops");
}
