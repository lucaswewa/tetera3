//! What P2.05 could check only on its fake, on a real Allied Vision camera (P2.26): the
//! capabilities against the camera's own features, each format's exposures, its binning on
//! its own test pattern, and a slow command, `UserSetLoad`, run through VmbC. With
//! `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it, as `camera.rs` is.
//!
//! The camera's features are read through VmbC before the core opens it, and what the core
//! makes of them is checked against them. The camera is left as its default user set has
//! it, as it powers up.

mod common;

use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::frame::Binning;
use tetera_core::{Cancel, Clock, Frame, SystemClock};
use tetera_genicam::pixels::{self, WireFormat};
use tetera_genicam::{
    CameraInfo, FeatureType, FeatureValue, GenicamCamera, GenicamDevice, GenicamSdk, Lost,
};
use tetera_hal::{
    Auto, BinningMode, Camera, CameraCapabilities, CameraConfig, Feature, FeatureKind, ModeFormat,
    Stamps, Trigger,
};
use tetera_vimba::Vimba;

/// A float's range as the camera says it: its least, its most, and its step.
type Range = (f64, f64, Option<f64>);

/// What the camera says of itself through VmbC, before the core opens it.
#[derive(Debug)]
struct Said {
    /// `Gain`'s range, in dB.
    gain_db: (f64, f64),
    /// `ExposureAuto`'s entries.
    exposure_auto: Vec<String>,
    /// `BinningHorizontalMode`'s entries.
    binning_modes: Vec<String>,
    /// The most `BinningHorizontal` and `BinningVertical` take.
    binning_max: (i64, i64),
    /// Whether it has `SensorPixelWidth`.
    pixel_size: bool,
    /// `DeviceFirmwareVersion`.
    firmware: String,
    /// `TriggerSource`'s entries.
    trigger_sources: Vec<String>,
    /// Each `PixelFormat` it sends that the core takes: `ExposureTime`'s range in it, in µs,
    /// and `AcquisitionFrameRate` there at its least exposure, with no frame rate held.
    formats: Vec<(&'static WireFormat, Range, f64)>,
    /// `ExposureTime`'s range in its first format, binned 2 × 2.
    binned: Range,
}

#[test]
fn the_cameras_features_are_what_the_core_makes_of_them() {
    let Some(id) = common::camera("the features of a camera") else {
        return;
    };
    let (session, info) = common::start_for(&id);
    let sdk: Arc<dyn GenicamSdk> = Arc::new(Vimba::new(session));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());

    let said = {
        let dev = (sdk.open(&info, Lost::new(|_| {}))).unwrap_or_else(|e| panic!("{id}: {e}"));
        load_the_default_set(&*dev);
        read(&*dev)
    };
    eprintln!("{id} says: {said:#?}");

    let camera = GenicamCamera::open(sdk.clone(), Some(&info.id), clock.clone());
    let camera = camera.unwrap_or_else(|e| panic!("{id} opens: {e}"));
    let caps = camera.capabilities();
    capabilities(&caps, &said);
    firmware(&camera, &said);
    let base = caps.default_config();
    exposures(&camera, &caps, &base);
    binning(&camera, &caps, &base);
    camera
        .set_feature("TestPattern", &json!("Off"))
        .expect("the pattern is off");
    camera.configure(&base).expect("the default configuration");
    drop(camera);

    user_set_load(&*sdk, &info, &*clock, &said);
}

/// The capabilities against what the camera said.
fn capabilities(caps: &CameraCapabilities, said: &Said) {
    // The gain, in dB on the camera, a factor in the HAL.
    let factor = |db: f64| 10f64.powf(db / 20.0);
    let gain = caps.gain.as_ref().expect("the camera has a gain");
    close(gain.span.min, factor(said.gain_db.0), "the least gain");
    close(gain.span.max, factor(said.gain_db.1), "the most gain");
    assert_eq!(gain.step, None, "a step in dB is none as a factor");

    // Its automatic exposure, as its entries name it.
    let autos: Vec<Auto> = (said.exposure_auto.iter())
        .map(|e| match e.as_str() {
            "Off" => Auto::Off,
            "Once" => Auto::Once,
            "Continuous" => Auto::Continuous,
            other => panic!("ExposureAuto has an entry the HAL doesn't name: {other}"),
        })
        .collect();
    assert_eq!(
        sorted_autos(&caps.exposure_auto),
        sorted_autos(&autos),
        "ExposureAuto's entries"
    );

    // Its binnings, within what it takes, in the modes it names.
    let modes: Vec<BinningMode> = (said.binning_modes.iter())
        .filter_map(|m| match m.as_str() {
            "Sum" => Some(BinningMode::Sum),
            "Average" => Some(BinningMode::Average),
            _ => None,
        })
        .collect();
    assert_eq!(caps.binning_modes, modes, "BinningHorizontalMode's entries");
    assert!(
        caps.binnings.contains(&Binning { x: 2, y: 2 }),
        "{:?}",
        caps.binnings
    );
    for b in &caps.binnings {
        assert!(
            i64::from(b.x) <= said.binning_max.0 && i64::from(b.y) <= said.binning_max.1,
            "{b:?} is beyond what the camera takes, {:?}",
            said.binning_max
        );
    }

    // A pixel's size, only where the camera says it.
    let mode = &caps.modes[0];
    assert_eq!(
        mode.pixel_um.is_some(),
        said.pixel_size,
        "a pixel's size, {:?}, is the camera's SensorPixelWidth",
        mode.pixel_um
    );

    // Each format, with its exposures and its fastest frame in it, as the camera says them
    // in the wire format the core prefers for it.
    let mut wanted: Vec<&'static WireFormat> = Vec::new();
    for &(wire, _, _) in &said.formats {
        match wanted.iter_mut().find(|w| w.format == wire.format) {
            Some(w) if pixels::rather(wire, w) => *w = wire,
            Some(_) => {}
            None => wanted.push(wire),
        }
    }
    let formats: Vec<_> = mode.formats.iter().map(|f| f.format).collect();
    let carried: Vec<_> = wanted.iter().map(|w| w.format).collect();
    assert_eq!(formats, carried, "the formats, each once");
    for f in &mode.formats {
        let wire = wanted
            .iter()
            .find(|w| w.format == f.format)
            .expect("carried");
        let (_, (min, max, step), fps) = (said.formats.iter())
            .find(|(w, _, _)| w.name == wire.name)
            .expect("said");
        let what = |end: &str| format!("{:?}'s {end}, in {}", f.format, wire.name);
        close(f.exposure_ms.span.min, min / 1e3, &what("least exposure"));
        close(f.exposure_ms.span.max, max / 1e3, &what("most exposure"));
        match (f.exposure_ms.step, step) {
            (Some(a), Some(b)) => close(a, b / 1e3, &what("exposure's step")),
            (a, b) => assert_eq!(a.is_some(), b.is_some(), "{}", what("exposure's step")),
        }
        close(f.max_fps, *fps, &what("fastest frame rate"));
    }
    // The HAL keeps one range of exposures for a mode and a format, whatever the binning.
    let first = said.formats[0].1;
    assert_eq!(
        said.binned, first,
        "binned 2 × 2, the camera takes other exposures than unbinned"
    );

    // A mono camera has no white balance, whatever its description declares.
    let mono = (mode.formats.iter()).all(|f| f.format.bayer_pattern().is_none());
    if mono {
        assert_eq!(caps.white_balance, None, "a mono camera's white balance");
    }
    assert!(caps.triggers.contains(&Trigger::FreeRun));
    assert_eq!(
        caps.triggers.contains(&Trigger::Software),
        said.trigger_sources.iter().any(|s| s == "Software"),
        "a software trigger, where TriggerSource has one: {:?}",
        caps.triggers
    );
    assert_eq!(caps.stamps, Stamps::Camera, "Vimba X stamps in nanoseconds");
}

/// Its firmware's version, a vendor feature read only, as the camera says it.
fn firmware(camera: &GenicamCamera, said: &Said) {
    let features = camera.features();
    let version = Feature::find(&features, "DeviceFirmwareVersion").expect("a feature");
    assert!(!version.writable, "{version:?}");
    assert!(
        matches!(version.kind, FeatureKind::Text { .. }),
        "{version:?}"
    );
    let read = camera.feature("DeviceFirmwareVersion").expect("it reads");
    assert_eq!(read, json!(said.firmware));
}

/// Each format's least exposure and the default's, taken in that format; and the least of
/// one format refused in another that takes none so short.
fn exposures(camera: &GenicamCamera, caps: &CameraCapabilities, base: &CameraConfig) {
    let formats = &caps.modes[0].formats;
    for f in formats {
        let least = Duration::from_secs_f64(f.exposure_ms.span.min / 1e3);
        for exposure in [least, base.exposure] {
            let config = caps.rounded(&CameraConfig {
                format: f.format,
                exposure,
                ..base.clone()
            });
            assert!(f.takes_exposure(config.exposure), "{config:?}");
            let frame = snap(camera, &config);
            assert_eq!(frame.layout().format, f.format);
            assert_eq!(frame.meta().exposure, config.exposure, "{:?}", f.format);
        }
    }
    let least = |f: &ModeFormat| f.exposure_ms.span.min;
    let shortest = (formats.iter()).min_by(|a, b| least(a).total_cmp(&least(b)));
    let longest = (formats.iter()).max_by(|a, b| least(a).total_cmp(&least(b)));
    if let (Some(short), Some(long)) = (shortest, longest)
        && least(short) < least(long)
    {
        let config = CameraConfig {
            format: long.format,
            exposure: Duration::from_secs_f64(least(short) / 1e3),
            ..base.clone()
        };
        let refused = camera
            .configure(&config)
            .expect_err("too short for its format");
        assert_eq!(refused.kind(), tetera_core::ErrorKind::InvalidArgument);
    }
}

/// Each binning the camera offers, in each of its modes, on its own test pattern, a ramp
/// across: in its deepest format, the frame the camera bins is the one its unbinned frame
/// bins to here, a sum clipped at the format's most and a mean rounded half up; and each
/// shallower format carries the deepest's top bits, binned or not, so that the camera bins
/// at its deepest before it cuts the bits.
fn binning(camera: &GenicamCamera, caps: &CameraCapabilities, base: &CameraConfig) {
    camera
        .set_feature("TestPattern", &json!("GreyHorizontalRamp"))
        .expect("the camera has a test pattern");
    let formats = &caps.modes[0].formats;
    let bits = |f: &ModeFormat| f.format.significant_bits().expect("integers");
    let deepest = formats.iter().max_by_key(|f| bits(f)).expect("a format");
    let deep = bits(deepest);
    let top = (1u32 << deep) - 1;
    let at = |format, binning, binning_mode| {
        caps.rounded(&CameraConfig {
            format,
            binning,
            binning_mode,
            ..base.clone()
        })
    };
    let unbinned = snap(
        camera,
        &at(deepest.format, Binning::NONE, base.binning_mode),
    );
    let (width, height) = (unbinned.layout().width, unbinned.layout().height);
    let across: Vec<u32> = (0..width).map(|x| common::pixel(&unbinned, x, 0)).collect();
    assert!(
        across.windows(2).filter(|w| w[1] > w[0]).count() > across.len() / 8,
        "the test pattern ramps across"
    );
    let mut binnings = vec![Binning::NONE];
    binnings.extend(caps.binnings.iter().copied());
    for &b in &binnings {
        let modes: &[BinningMode] = if b == Binning::NONE {
            &[BinningMode::Sum]
        } else {
            &caps.binning_modes
        };
        for &mode in modes {
            let frame = snap(camera, &at(deepest.format, b, mode));
            let (bx, by) = (u32::from(b.x), u32::from(b.y));
            let (w, h) = (width / bx, height / by);
            let what = format!("{b:?} {mode:?} in {:?}", deepest.format);
            assert_eq!(
                (frame.layout().width, frame.layout().height),
                (w, h),
                "{what}"
            );
            assert_eq!(frame.meta().binning, b, "{what}");
            let n = bx * by;
            differ(&frame, &what, |x, y| {
                let mut sum = 0;
                for dy in 0..by {
                    for dx in 0..bx {
                        sum += common::pixel(&unbinned, x * bx + dx, y * by + dy);
                    }
                }
                match mode {
                    BinningMode::Sum => sum.min(top),
                    BinningMode::Average => (sum + n / 2) / n,
                }
            });
            for shallow in formats.iter().filter(|f| bits(f) < deep) {
                let cut = snap(camera, &at(shallow.format, b, mode));
                let what = format!("{b:?} {mode:?} in {:?}", shallow.format);
                let shift = deep - bits(shallow);
                differ(&cut, &what, |x, y| common::pixel(&frame, x, y) >> shift);
            }
        }
    }
}

/// Fails if any of `frame`'s pixels isn't what `want` says of it, naming the first.
fn differ(frame: &Frame, what: &str, want: impl Fn(u32, u32) -> u32) {
    let (mut wrong, mut first) = (0usize, None);
    for y in 0..frame.layout().height {
        for x in 0..frame.layout().width {
            let (got, want) = (common::pixel(frame, x, y), want(x, y));
            if got != want {
                wrong += 1;
                first.get_or_insert((x, y, got, want));
            }
        }
    }
    assert_eq!(
        wrong, 0,
        "{what}: {wrong} pixels aren't what they should be; the first, (x, y, is, should \
         be): {first:?}"
    );
}

/// `UserSetLoad`, as slow a command as the camera has: it returns once the camera has loaded
/// the set, so that every feature read next is the set's. P2.05's `execute` runs a command
/// without waiting on `VmbFeatureCommandIsDone`, and needn't on this one.
fn user_set_load(sdk: &dyn GenicamSdk, info: &CameraInfo, clock: &dyn Clock, said: &Said) {
    let dev = (sdk.open(info, Lost::new(|_| {}))).expect("it opens again");
    let dev = &*dev;
    let loaded = load_the_default_set(dev);
    let deepest = (said.formats.iter())
        .max_by_key(|(w, _, _)| w.bits())
        .map(|(w, _, _)| w.name)
        .expect("a format");
    let changed = [
        ("Gain", FeatureValue::Float(12.0)),
        ("ExposureTime", FeatureValue::Float(1000.0)),
        ("PixelFormat", FeatureValue::Enumeration(deepest.into())),
        ("BinningHorizontal", FeatureValue::Integer(2)),
        (
            "TestPattern",
            FeatureValue::Enumeration("GreyVerticalBar1".into()),
        ),
    ];
    for (name, value) in &changed {
        set(dev, name, value.clone());
    }
    let now: Vec<_> = USER_SET.iter().map(|n| get(dev, n)).collect();
    assert_ne!(now, loaded, "the features changed");
    let began = clock.now();
    dev.execute("UserSetLoad").expect("the default set loads");
    let took = clock.now().saturating_since(began);
    let again: Vec<_> = USER_SET.iter().map(|n| get(dev, n)).collect();
    assert_eq!(again, loaded, "the set loaded, as UserSetLoad returned");
    eprintln!("UserSetLoad returned, the set loaded, after {took:?}");
}

/// The features `user_set_load` changes, and reads as the set loads them.
const USER_SET: [&str; 6] = [
    "Gain",
    "ExposureTime",
    "PixelFormat",
    "BinningHorizontal",
    "Width",
    "TestPattern",
];

/// Loads the camera's default user set, its settings as it powers up, and says them.
fn load_the_default_set(dev: &dyn GenicamDevice) -> Vec<FeatureValue> {
    set(
        dev,
        "UserSetSelector",
        FeatureValue::Enumeration("Default".into()),
    );
    dev.execute("UserSetLoad").expect("the default set loads");
    USER_SET.iter().map(|n| get(dev, n)).collect()
}

/// What the camera says of itself, as its default set has it.
fn read(dev: &dyn GenicamDevice) -> Said {
    let gain = floats(dev, "Gain");
    let mut formats = Vec::new();
    for name in choices(dev, "PixelFormat") {
        let Some(wire) = pixels::by_name(&name) else {
            continue;
        };
        set(dev, "PixelFormat", FeatureValue::Enumeration(name));
        let exposure = floats(dev, "ExposureTime");
        set(dev, "ExposureTime", FeatureValue::Float(exposure.0));
        let fps = match get(dev, "AcquisitionFrameRate") {
            FeatureValue::Float(fps) => fps,
            other => panic!("AcquisitionFrameRate is {other:?}"),
        };
        formats.push((wire, exposure, fps));
    }
    let first = formats.first().expect("a format the core takes").0.name;
    set(dev, "PixelFormat", FeatureValue::Enumeration(first.into()));
    set(dev, "BinningHorizontal", FeatureValue::Integer(2));
    set(dev, "BinningVertical", FeatureValue::Integer(2));
    let binned = floats(dev, "ExposureTime");
    load_the_default_set(dev);
    let firmware = match get(dev, "DeviceFirmwareVersion") {
        FeatureValue::Text(v) => v,
        other => panic!("DeviceFirmwareVersion is {other:?}"),
    };
    Said {
        gain_db: (gain.0, gain.1),
        exposure_auto: choices(dev, "ExposureAuto"),
        binning_modes: choices(dev, "BinningHorizontalMode"),
        binning_max: (
            integers(dev, "BinningHorizontal").1,
            integers(dev, "BinningVertical").1,
        ),
        pixel_size: dev.feature("SensorPixelWidth").expect("asked").is_some(),
        firmware,
        trigger_sources: choices(dev, "TriggerSource"),
        formats,
        binned,
    }
}

/// The camera set to `config`, and a frame of it.
fn snap(camera: &GenicamCamera, config: &CameraConfig) -> Frame {
    (camera.configure(config)).unwrap_or_else(|e| panic!("{config:?}: {e}"));
    let frame = camera.snap(common::CAMERA_NET, &Cancel::new());
    frame.unwrap_or_else(|e| panic!("a frame at {config:?}: {e}"))
}

/// Fails unless `a` and `b` are the same number, but for a float's last bits.
fn close(a: f64, b: f64, what: &str) {
    assert!(
        (a - b).abs() <= 1e-9 * a.abs().max(b.abs()),
        "{what}: {a} isn't {b}"
    );
}

/// `autos` in one order, to compare as sets.
fn sorted_autos(autos: &[Auto]) -> Vec<String> {
    let mut named: Vec<String> = autos.iter().map(|a| format!("{a:?}")).collect();
    named.sort();
    named
}

fn kind(dev: &dyn GenicamDevice, name: &str) -> FeatureType {
    let info = dev.feature(name).unwrap_or_else(|e| panic!("{name}: {e}"));
    info.unwrap_or_else(|| panic!("the camera has no {name}"))
        .kind
}

fn floats(dev: &dyn GenicamDevice, name: &str) -> Range {
    match kind(dev, name) {
        FeatureType::Float { min, max, inc, .. } => (min, max, inc),
        other => panic!("{name} is {other:?}"),
    }
}

fn integers(dev: &dyn GenicamDevice, name: &str) -> (i64, i64, i64) {
    match kind(dev, name) {
        FeatureType::Integer { min, max, inc } => (min, max, inc),
        other => panic!("{name} is {other:?}"),
    }
}

fn choices(dev: &dyn GenicamDevice, name: &str) -> Vec<String> {
    match kind(dev, name) {
        FeatureType::Enumeration { choices } => choices,
        other => panic!("{name} is {other:?}"),
    }
}

fn get(dev: &dyn GenicamDevice, name: &str) -> FeatureValue {
    dev.get(name)
        .unwrap_or_else(|e| panic!("reading {name}: {e}"))
}

fn set(dev: &dyn GenicamDevice, name: &str, value: FeatureValue) {
    (dev.set(name, &value)).unwrap_or_else(|e| panic!("setting {name} to {value}: {e}"));
}
