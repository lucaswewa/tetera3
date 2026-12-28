//! GenICam's standard features mapped to the HAL: which of them a camera has, what it can
//! do, read as it opens and again after a vendor feature is set (ADR-0038), a configuration
//! written to it in an order every camera takes, and its other features passed through as
//! the HAL's vendor features.
//!
//! The names are SFNC's, GenICam's standard features naming convention, with the older
//! ones GigE Vision cameras still have beside them: `ExposureTimeAbs` beside `ExposureTime`,
//! `AcquisitionFrameRateAbs` beside `AcquisitionFrameRate`, `ResultingFrameRateAbs` beside
//! `ResultingFrameRate`, `BalanceRatioAbs` beside `BalanceRatio`, `GainAbs` beside `Gain`.

use crate::pixels::{self, WireFormat};
use crate::sdk::{CameraInfo, FeatureInfo, FeatureType, FeatureValue, GenicamDevice};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;
use tetera_core::frame::Binning;
use tetera_core::{Error, PixelFormat, Result, ResultExt};
use tetera_hal::{
    Auto, BinningMode, CameraCapabilities, CameraConfig, CameraMode, Feature, FeatureKind,
    ModeField, ModeFormat, RoiSteps, Span, Stamps, Stepped, Trigger, WhiteBalance,
    WhiteBalanceRange,
};

/// The features the core drives itself, which are never vendor features: what the HAL
/// models, and what would change the stream's layout or its pace under it. A name ending
/// in `*` is a prefix.
const DRIVEN: &[&str] = &[
    "Width",
    "Height",
    "WidthMax",
    "HeightMax",
    "OffsetX",
    "OffsetY",
    "PixelFormat",
    "PayloadSize",
    "Binning*",
    "Decimation*",
    "ReverseX",
    "ReverseY",
    "ExposureTime",
    "ExposureTimeAbs",
    "ExposureTimeRaw",
    "ExposureAuto",
    "ExposureMode",
    "ExposureTimeMode",
    "ExposureTimeSelector",
    "GainAuto",
    "GainSelector",
    "Acquisition*",
    "ResultingFrameRate",
    "ResultingFrameRateAbs",
    "Trigger*",
    "Chunk*",
    "Event*",
    "Sequencer*",
    "TLParamsLocked",
    "GevTimestampTickFrequency",
];

/// The gain's features, driven where the HAL models the gain, in dB.
const GAIN: &[&str] = &["Gain", "GainAbs", "GainRaw"];

/// The white balance's features, driven where the HAL models it.
const BALANCE: &[&str] = &[
    "BalanceRatio",
    "BalanceRatioAbs",
    "BalanceRatioRaw",
    "BalanceRatioSelector",
    "BalanceWhiteAuto",
];

/// The colours of a white balance, as `BalanceRatioSelector` names them.
const COLOURS: [&str; 3] = ["Red", "Green", "Blue"];

/// A number's range: its least, its most, and its step if it has one.
type Range = (f64, f64, Option<f64>);

/// A range in the camera's own units, its least and its most: a gain's in dB, a ratio's.
type Ends = Option<(f64, f64)>;

/// Whether `name` is one of `list`'s, a name or a prefix.
fn listed(list: &[&str], name: &str) -> bool {
    list.iter().any(|entry| match entry.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => *entry == name,
    })
}

/// The feature `name` as the camera describes it now.
pub(crate) fn describe(dev: &dyn GenicamDevice, name: &str) -> Result<Option<FeatureInfo>> {
    dev.feature(name).with_context(|| format!("reading {name}"))
}

/// Sets `name` to `value`, saying what failed.
pub(crate) fn set(dev: &dyn GenicamDevice, name: &str, value: FeatureValue) -> Result<()> {
    let said = value.to_string();
    dev.set(name, &value)
        .with_context(|| format!("setting {name} to {said}"))
}

/// Sets `name` to `value` if the camera has it and it writes now: whether it did.
fn set_if(dev: &dyn GenicamDevice, name: &str, value: FeatureValue) -> Result<bool> {
    match describe(dev, name)? {
        Some(info) if info.writable => set(dev, name, value).map(|()| true),
        _ => Ok(false),
    }
}

/// The entries the enumeration `name` takes now, if it is one.
fn entries(dev: &dyn GenicamDevice, name: &str) -> Result<Vec<String>> {
    Ok(match describe(dev, name)? {
        Some(FeatureInfo {
            kind: FeatureType::Enumeration { choices },
            ..
        }) => choices,
        _ => Vec::new(),
    })
}

/// Sets the enumeration `name` to `entry` if the camera has it, takes the entry and writes
/// now: whether it did.
fn choose(dev: &dyn GenicamDevice, name: &str, entry: &str) -> Result<bool> {
    match describe(dev, name)? {
        Some(FeatureInfo {
            kind: FeatureType::Enumeration { choices },
            writable: true,
            ..
        }) if choices.iter().any(|c| c == entry) => {
            set(dev, name, FeatureValue::Enumeration(entry.into())).map(|()| true)
        }
        _ => Ok(false),
    }
}

/// The number `name` holds.
fn number(dev: &dyn GenicamDevice, name: &str) -> Result<f64> {
    let value = dev.get(name).with_context(|| format!("reading {name}"))?;
    (value.as_f64()).ok_or_else(|| Error::hardware(format!("{name} reads {value}, not a number")))
}

/// The text `name` holds: an enumeration's entry or a string.
fn text(dev: &dyn GenicamDevice, name: &str) -> Result<String> {
    let value = dev.get(name).with_context(|| format!("reading {name}"))?;
    (value.as_str().map(str::to_owned))
        .ok_or_else(|| Error::hardware(format!("{name} reads {value}, not text")))
}

/// An integer feature's range, as `(min, max, inc)`.
fn integers(info: &FeatureInfo) -> Option<(i64, i64, i64)> {
    match info.kind {
        FeatureType::Integer { min, max, inc } => Some((min, max, inc.max(1))),
        _ => None,
    }
}

/// A number feature's range, an integer's or a float's, as `(min, max, inc)`.
fn numbers(info: &FeatureInfo) -> Option<(f64, f64, Option<f64>)> {
    match &info.kind {
        FeatureType::Float { min, max, inc, .. } => Some((*min, *max, *inc)),
        FeatureType::Integer { min, max, inc } => {
            Some((*min as f64, *max as f64, Some((*inc).max(1) as f64)))
        }
        _ => None,
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a.max(1) } else { gcd(b, a % b) }
}

fn lcm(a: u32, b: u32) -> u32 {
    let (a, b) = (a.max(1), b.max(1));
    a / gcd(a, b) * b
}

/// `ms` milliseconds, as the HAL reckons a duration from them.
pub(crate) fn duration_ms(ms: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(ms / 1e3).ok()
}

/// An automatic setting as GenICam names it.
fn auto_name(auto: Auto) -> &'static str {
    match auto {
        Auto::Off => "Off",
        Auto::Once => "Once",
        Auto::Continuous => "Continuous",
    }
}

/// The automatic settings an enumeration such as `ExposureAuto` offers, `Off` always.
fn autos(choices: &[String]) -> Vec<Auto> {
    let mut offered = vec![Auto::Off];
    for auto in [Auto::Once, Auto::Continuous] {
        if choices.iter().any(|c| c == auto_name(auto)) {
            offered.push(auto);
        }
    }
    offered
}

/// Which of GenICam's standard names a camera has.
#[derive(Debug, Clone)]
pub(crate) struct Names {
    /// Every feature it has, in the camera's order.
    order: Vec<String>,
    all: BTreeSet<String>,
    /// Its exposure in µs: `ExposureTime`, or `ExposureTimeAbs` on an older camera.
    pub exposure: &'static str,
    /// Its gain, if it has one by name: `Gain`, or `GainAbs`.
    pub gain: Option<&'static str>,
    /// Its white balance's ratio: `BalanceRatio`, or `BalanceRatioAbs`.
    pub ratio: Option<&'static str>,
    /// The frame rate it can be held to: `AcquisitionFrameRate`, or its `Abs`.
    pub frame_rate: Option<&'static str>,
    /// The frame rate it reaches as set: `ResultingFrameRate`, or its `Abs`.
    pub resulting: Option<&'static str>,
}

impl Names {
    /// The names `dev` has. A camera without an exposure can't be driven.
    pub fn find(dev: &dyn GenicamDevice) -> Result<Self> {
        let order = dev.names().context("listing the camera's features")?;
        let all: BTreeSet<String> = order.iter().cloned().collect();
        let first = |options: &[&'static str]| options.iter().copied().find(|n| all.contains(*n));
        let exposure = first(&["ExposureTime", "ExposureTimeAbs"]).ok_or_else(|| {
            Error::hardware("the camera has neither ExposureTime nor ExposureTimeAbs")
        })?;
        Ok(Self {
            gain: first(&["Gain", "GainAbs"]),
            ratio: first(&["BalanceRatio", "BalanceRatioAbs"]),
            frame_rate: first(&["AcquisitionFrameRate", "AcquisitionFrameRateAbs"]),
            resulting: first(&["ResultingFrameRate", "ResultingFrameRateAbs"]),
            exposure,
            order,
            all,
        })
    }

    /// Whether the camera has `name`.
    pub fn has(&self, name: &str) -> bool {
        self.all.contains(name)
    }
}

/// Puts a camera as the core drives it, once it opens and each time it opens again: every
/// trigger off, acquisition continuous, exposure timed, nothing automatic, the gain over
/// all the channels, no reversing, no chunks, no binning or decimation, and the whole
/// sensor read.
pub(crate) fn prepare(dev: &dyn GenicamDevice, names: &Names) -> Result<()> {
    if names.has("TriggerSelector") {
        for entry in entries(dev, "TriggerSelector")? {
            set(dev, "TriggerSelector", FeatureValue::Enumeration(entry))?;
            choose(dev, "TriggerMode", "Off")?;
        }
    } else {
        choose(dev, "TriggerMode", "Off")?;
    }
    choose(dev, "AcquisitionMode", "Continuous")?;
    choose(dev, "ExposureMode", "Timed")?;
    for auto in ["ExposureAuto", "GainAuto", "BalanceWhiteAuto"] {
        choose(dev, auto, "Off")?;
    }
    choose(dev, "GainSelector", "All")?;
    for flag in ["ReverseX", "ReverseY", "ChunkModeActive"] {
        if names.has(flag) {
            set_if(dev, flag, FeatureValue::Boolean(false))?;
        }
    }
    for name in ["OffsetX", "OffsetY"] {
        if names.has(name) {
            set_if(dev, name, FeatureValue::Integer(0))?;
        }
    }
    for name in [
        "BinningHorizontal",
        "BinningVertical",
        "DecimationHorizontal",
        "DecimationVertical",
    ] {
        if names.has(name) {
            set_if(dev, name, FeatureValue::Integer(1))?;
        }
    }
    for name in ["Width", "Height"] {
        if let Some((_, max, _)) = describe(dev, name)?.as_ref().and_then(integers) {
            set_if(dev, name, FeatureValue::Integer(max))?;
        }
    }
    Ok(())
}

/// A format the camera sends for the HAL, and its exposures in µs, as the camera has them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Carried {
    /// The format that reaches the sink.
    pub format: PixelFormat,
    /// How the camera sends it.
    pub wire: &'static WireFormat,
    /// Its least and most exposures, in µs.
    pub exposure_us: (f64, f64),
}

/// A camera's features mapped to the HAL, read as it opens, and read again whole after a
/// vendor feature may have changed what it can do.
#[derive(Debug, Clone)]
pub(crate) struct Map {
    /// The standard names it has.
    pub names: Names,
    /// What it can do.
    pub caps: CameraCapabilities,
    /// The format the camera sends for each the HAL offers.
    pub carried: Vec<Carried>,
    /// Its gain's range in dB, where the HAL models its gain.
    pub gain_db: Option<(f64, f64)>,
    /// Its white balance's ratios, where the HAL models it.
    pub ratio: Option<(f64, f64)>,
    /// How many ticks a second its frames' timestamps count, where that is known.
    pub tick_hz: Option<u64>,
}

/// The sizes a camera reads, as its features give them with the whole sensor read.
#[derive(Debug, Clone, Copy)]
struct Sizes {
    width: u32,
    height: u32,
    /// The steps and least of a width and a height, and the steps of the offsets.
    width_inc: u32,
    height_inc: u32,
    width_min: u32,
    height_min: u32,
    offset_x_inc: u32,
    offset_y_inc: u32,
}

impl Sizes {
    fn read(dev: &dyn GenicamDevice) -> Result<Self> {
        let range = |name: &str| -> Result<(i64, i64, i64)> {
            describe(dev, name)?
                .as_ref()
                .and_then(integers)
                .ok_or_else(|| Error::hardware(format!("the camera has no integer {name}")))
        };
        let (width_min, width, width_inc) = range("Width")?;
        let (height_min, height, height_inc) = range("Height")?;
        let inc = |name: &str| -> Result<u32> {
            Ok(match describe(dev, name)?.as_ref().and_then(integers) {
                Some((_, _, inc)) => inc as u32,
                None => 1,
            })
        };
        let whole = |v: i64| u32::try_from(v.max(1)).unwrap_or(u32::MAX);
        Ok(Self {
            width: whole(width),
            height: whole(height),
            width_inc: whole(width_inc),
            height_inc: whole(height_inc),
            width_min: whole(width_min),
            height_min: whole(height_min),
            offset_x_inc: inc("OffsetX")?,
            offset_y_inc: inc("OffsetY")?,
        })
    }

    /// Both formats' sizes: the least whole, the coarsest steps, the greatest least.
    fn and(self, other: Sizes) -> Sizes {
        Sizes {
            width: self.width.min(other.width),
            height: self.height.min(other.height),
            width_inc: lcm(self.width_inc, other.width_inc),
            height_inc: lcm(self.height_inc, other.height_inc),
            width_min: self.width_min.max(other.width_min),
            height_min: self.height_min.max(other.height_min),
            offset_x_inc: lcm(self.offset_x_inc, other.offset_x_inc),
            offset_y_inc: lcm(self.offset_y_inc, other.offset_y_inc),
        }
    }
}

impl Map {
    /// Reads what `dev` can do, set as [`prepare`] leaves it: each format it sends that the
    /// HAL takes, set in turn for its exposures and its fastest frame.
    pub fn read(dev: &dyn GenicamDevice, names: Names, info: &CameraInfo) -> Result<Self> {
        let carried = carried_formats(dev)?;
        let mut sizes: Option<Sizes> = None;
        let mut formats = Vec::new();
        let mut held: Option<Range> = None;
        let mut out = Vec::new();
        for &c in &carried {
            set(dev, "PixelFormat", FeatureValue::Enumeration(c.name.into()))?;
            let here = Sizes::read(dev)?;
            sizes = Some(sizes.map_or(here, |s| s.and(here)));
            let exposure = (describe(dev, names.exposure)?.as_ref().and_then(numbers))
                .ok_or_else(|| Error::hardware(format!("{} isn't a number", names.exposure)))?;
            let (fps, rate) = fastest(dev, &names, exposure.0)?;
            if let Some((min, max, inc)) = rate {
                held = Some(match held {
                    Some((lo, hi, step)) => (lo.min(min), hi.max(max), step.or(inc)),
                    None => (min, max, inc),
                });
            }
            formats.push(ModeFormat {
                format: c.format,
                max_fps: fps,
                exposure_ms: Stepped {
                    span: Span {
                        min: exposure.0 / 1e3,
                        max: exposure.1 / 1e3,
                    },
                    step: exposure.2.filter(|s| *s > 0.0).map(|s| s / 1e3),
                },
            });
            out.push(Carried {
                format: c.format,
                wire: c,
                exposure_us: (exposure.0, exposure.1),
            });
        }
        let sizes = sizes.ok_or_else(|| Error::hardware("the camera sends no pixel format"))?;
        let has_frame_rate_enable = names.has("AcquisitionFrameRateEnable");
        if has_frame_rate_enable {
            set_if(
                dev,
                "AcquisitionFrameRateEnable",
                FeatureValue::Boolean(false),
            )?;
        }
        let (gain, gain_db) = gain(dev, &names)?;
        let (white_balance, ratio) = white_balance(dev, &names)?;
        let (horizontal, vertical) = (
            factors(
                dev,
                "BinningHorizontal",
                sizes.width,
                sizes.width_inc,
                sizes.width_min,
                &formats,
            )?,
            factors(
                dev,
                "BinningVertical",
                sizes.height,
                sizes.height_inc,
                sizes.height_min,
                &formats,
            )?,
        );
        let mut binnings = Vec::new();
        for &x in &horizontal {
            for &y in &vertical {
                if (x, y) != (1, 1) {
                    binnings.push(Binning { x, y });
                }
            }
        }
        let binning_modes = if binnings.is_empty() {
            Vec::new()
        } else {
            binning_modes(dev, &names)?
        };
        // Every ROI must work at every binning: the camera's steps and least are in its
        // binned pixels, so an ROI in the mode's comes in steps of each factor's.
        let (lx, ly) = (
            horizontal.iter().fold(1, |l, &f| lcm(l, u32::from(f))),
            vertical.iter().fold(1, |l, &f| lcm(l, u32::from(f))),
        );
        let (mx, my) = (
            u32::from(horizontal.iter().copied().max().unwrap_or(1)),
            u32::from(vertical.iter().copied().max().unwrap_or(1)),
        );
        let movable = |name: &str| -> Result<bool> {
            Ok(describe(dev, name)?.is_some_and(|info| info.writable))
        };
        let roi = (movable("OffsetX")? && movable("OffsetY")?).then_some(RoiSteps {
            offset: (lx * sizes.offset_x_inc, ly * sizes.offset_y_inc),
            size: (lx * sizes.width_inc, ly * sizes.height_inc),
            min: (mx * sizes.width_min, my * sizes.height_min),
        });
        let exposure_auto = if names.has("ExposureAuto") {
            autos(&entries(dev, "ExposureAuto")?)
        } else {
            vec![Auto::Off]
        };
        let frame_rate = held
            .filter(|(min, max, _)| min.is_finite() && max.is_finite() && *max > 0.0)
            .map(|(min, max, step)| Stepped {
                span: Span {
                    min: min.max(f64::MIN_POSITIVE),
                    max,
                },
                step: step.filter(|s| *s > 0.0),
            });
        let triggers = triggers(dev, &names)?;
        let tick_hz = match dev.tick_hz() {
            Some(hz) => Some(hz),
            None if names.has("GevTimestampTickFrequency") => {
                let hz = number(dev, "GevTimestampTickFrequency")?;
                (hz >= 1.0).then_some(hz as u64)
            }
            None => None,
        }
        .filter(|hz| *hz > 0);
        let pixel_um = if names.has("SensorPixelWidth") {
            Some(number(dev, "SensorPixelWidth")?).filter(|um| um.is_finite() && *um > 0.0)
        } else {
            None
        };
        let caps = CameraCapabilities {
            model: info.maker_and_model(),
            serial: (!info.serial.is_empty()).then(|| info.serial.clone()),
            modes: vec![CameraMode {
                id: 0,
                name: "the whole sensor".into(),
                width: sizes.width,
                height: sizes.height,
                field: ModeField::Full,
                formats,
                pixel_um,
            }],
            binnings,
            binning_modes,
            roi,
            exposure_auto,
            gain,
            white_balance,
            frame_rate,
            triggers,
            stamps: if tick_hz.is_some() {
                Stamps::Camera
            } else {
                Stamps::Arrival
            },
        };
        Ok(Self {
            names,
            caps,
            carried: out,
            gain_db,
            ratio,
            tick_hz,
        })
    }

    /// What carries the HAL's `format`.
    pub fn carrier(&self, format: PixelFormat) -> Result<&Carried> {
        (self.carried.iter().find(|c| c.format == format))
            .ok_or_else(|| Error::invalid_argument(format!("the camera doesn't send {format:?}")))
    }

    /// Writes `to` to the camera, as it was set to `from`, or as it may be after
    /// [`prepare`] when `from` is `None`: only what changes, in an order every camera
    /// takes. The format, the binning and the ROI first, the offsets at nought while the
    /// size changes; then the trigger; then the exposure, with its automatic setting off
    /// while it is written; then the gain, the white balance and the frame rate. A new
    /// layout writes the exposure, the gain and a frame rate held again, as their ranges
    /// hang on it and a camera may have moved them into their new ones.
    pub fn write(
        &self,
        dev: &dyn GenicamDevice,
        from: Option<&CameraConfig>,
        to: &CameraConfig,
    ) -> Result<()> {
        let names = &self.names;
        let differs = |same: &dyn Fn(&CameraConfig) -> bool| from.is_none_or(|f| !same(f));
        let made = |c: &CameraConfig| (c.binning != Binning::NONE).then_some(c.binning_mode);
        let relaid = differs(&|f| {
            (f.mode, f.format, f.binning, made(f), f.roi)
                == (to.mode, to.format, to.binning, made(to), to.roi)
        });
        if relaid {
            let carried = self.carrier(to.format)?;
            if differs(&|f| f.format == to.format) {
                set(
                    dev,
                    "PixelFormat",
                    FeatureValue::Enumeration(carried.wire.name.into()),
                )?;
            }
            for name in ["OffsetX", "OffsetY"] {
                if names.has(name) {
                    set_if(dev, name, FeatureValue::Integer(0))?;
                }
            }
            let Binning { x, y } = to.binning;
            for (name, factor, mode) in [
                ("BinningHorizontal", x, "BinningHorizontalMode"),
                ("BinningVertical", y, "BinningVerticalMode"),
            ] {
                if names.has(name) {
                    set(dev, name, FeatureValue::Integer(i64::from(factor)))?;
                }
                if to.binning != Binning::NONE && names.has(mode) {
                    let entry = match to.binning_mode {
                        BinningMode::Sum => "Sum",
                        BinningMode::Average => "Average",
                    };
                    choose(dev, mode, entry)?;
                }
            }
            let layout = self.caps.layout(to)?;
            set(dev, "Width", FeatureValue::Integer(i64::from(layout.width)))?;
            set(
                dev,
                "Height",
                FeatureValue::Integer(i64::from(layout.height)),
            )?;
            if let Some(roi) = to.roi {
                let (bx, by) = (u32::from(x.max(1)), u32::from(y.max(1)));
                set(dev, "OffsetX", FeatureValue::Integer(i64::from(roi.x / bx)))?;
                set(dev, "OffsetY", FeatureValue::Integer(i64::from(roi.y / by)))?;
            }
        }
        if differs(&|f| f.trigger == to.trigger) {
            if names.has("TriggerSelector") {
                choose(dev, "TriggerSelector", "FrameStart")?;
            }
            match to.trigger {
                Trigger::FreeRun => {
                    choose(dev, "TriggerMode", "Off")?;
                }
                Trigger::Software => {
                    set(
                        dev,
                        "TriggerSource",
                        FeatureValue::Enumeration("Software".into()),
                    )?;
                    set(dev, "TriggerMode", FeatureValue::Enumeration("On".into()))?;
                }
                other => {
                    return Err(Error::invalid_argument(format!(
                        "the trigger {other:?}, which a GenICam camera isn't set to here"
                    )));
                }
            }
        }
        let exposed = relaid
            || differs(&|f| (f.exposure, f.exposure_auto) == (to.exposure, to.exposure_auto));
        let paced =
            differs(&|f| f.frame_rate == to.frame_rate) || (to.frame_rate.is_some() && exposed);
        // A frame rate let go before the exposure grows, so it doesn't hold the exposure.
        if paced && to.frame_rate.is_none() && names.has("AcquisitionFrameRateEnable") {
            set_if(
                dev,
                "AcquisitionFrameRateEnable",
                FeatureValue::Boolean(false),
            )?;
        }
        if exposed {
            if names.has("ExposureAuto") {
                choose(dev, "ExposureAuto", "Off")?;
            }
            let carried = self.carrier(to.format)?;
            let (least, most) = carried.exposure_us;
            let us = (to.exposure.as_secs_f64() * 1e6).clamp(least, most);
            set(dev, names.exposure, FeatureValue::Float(us))?;
            if to.exposure_auto != Auto::Off {
                let auto = auto_name(to.exposure_auto);
                set(dev, "ExposureAuto", FeatureValue::Enumeration(auto.into()))?;
            }
        }
        if let (Some(name), Some((least, most)), Some(gain)) = (names.gain, self.gain_db, to.gain)
            && (relaid || differs(&|f| f.gain == to.gain))
        {
            let db = (20.0 * gain.log10()).clamp(least, most);
            set(dev, name, FeatureValue::Float(db))?;
        }
        if let (Some(name), Some((least, most)), Some(balance)) =
            (names.ratio, self.ratio, to.white_balance)
            && differs(&|f| {
                (f.white_balance, f.white_balance_auto) == (to.white_balance, to.white_balance_auto)
            })
        {
            if names.has("BalanceWhiteAuto") {
                choose(dev, "BalanceWhiteAuto", "Off")?;
            }
            let WhiteBalance { red, green, blue } = balance;
            for (colour, v) in COLOURS.into_iter().zip([red, green, blue]) {
                set(
                    dev,
                    "BalanceRatioSelector",
                    FeatureValue::Enumeration(colour.into()),
                )?;
                set(dev, name, FeatureValue::Float(v.clamp(least, most)))?;
            }
            if to.white_balance_auto != Auto::Off {
                let auto = auto_name(to.white_balance_auto);
                set(
                    dev,
                    "BalanceWhiteAuto",
                    FeatureValue::Enumeration(auto.into()),
                )?;
            }
        }
        if paced && let Some(name) = names.frame_rate.filter(|_| self.caps.frame_rate.is_some()) {
            match to.frame_rate {
                Some(fps) => {
                    if names.has("AcquisitionFrameRateEnable") {
                        set_if(
                            dev,
                            "AcquisitionFrameRateEnable",
                            FeatureValue::Boolean(true),
                        )?;
                    }
                    // Held to what it can reach as exposed now.
                    let (least, most, _) = (describe(dev, name)?.as_ref().and_then(numbers))
                        .ok_or_else(|| Error::hardware(format!("{name} isn't a number")))?;
                    set(dev, name, FeatureValue::Float(fps.clamp(least, most)))?;
                }
                None if !names.has("AcquisitionFrameRateEnable") => {
                    if let Some((_, most, _)) = describe(dev, name)?.as_ref().and_then(numbers) {
                        set_if(dev, name, FeatureValue::Float(most))?;
                    }
                }
                None => {}
            }
        }
        Ok(())
    }

    /// The exposure the camera is at now, as `config`'s mode and format round it.
    pub fn exposure_now(&self, dev: &dyn GenicamDevice, config: &CameraConfig) -> Result<Duration> {
        let us = number(dev, self.names.exposure)?;
        let f = (self.caps.mode_format(config))
            .ok_or_else(|| Error::internal("the configuration's format isn't the camera's"))?;
        let Span { min, max } = f.exposure_ms.span;
        let ms = (us / 1e3).clamp(min, max);
        let exposure =
            duration_ms(ms).ok_or_else(|| Error::hardware(format!("an exposure of {us} µs")))?;
        Ok(f.nearest_exposure(exposure))
    }

    /// The white balance the camera is at now, as its range rounds it.
    pub fn balance_now(&self, dev: &dyn GenicamDevice) -> Result<Option<WhiteBalance>> {
        let (Some(name), Some(range)) = (self.names.ratio, &self.caps.white_balance) else {
            return Ok(None);
        };
        let mut ratios = [1.0; 3];
        for (colour, ratio) in COLOURS.into_iter().zip(&mut ratios) {
            set(
                dev,
                "BalanceRatioSelector",
                FeatureValue::Enumeration(colour.into()),
            )?;
            let Span { min, max } = range.ratio.span;
            *ratio = range.ratio.nearest(number(dev, name)?.clamp(min, max));
        }
        let [red, green, blue] = ratios;
        Ok(Some(WhiteBalance { red, green, blue }))
    }

    /// Whether the automatic setting `name`, `ExposureAuto` or `BalanceWhiteAuto`, has
    /// settled: off again.
    pub fn settled(&self, dev: &dyn GenicamDevice, name: &str) -> Result<bool> {
        Ok(text(dev, name)? == auto_name(Auto::Off))
    }

    /// Turns the automatic setting `name` off.
    pub fn turn_off(&self, dev: &dyn GenicamDevice, name: &str) -> Result<()> {
        set(
            dev,
            name,
            FeatureValue::Enumeration(auto_name(Auto::Off).into()),
        )
    }

    /// Whether `name` is the core's own, never a vendor feature.
    pub fn driven(&self, name: &str) -> bool {
        listed(DRIVEN, name)
            || (self.gain_db.is_some() && listed(GAIN, name))
            || (self.ratio.is_some() && listed(BALANCE, name))
    }

    /// The camera's other features, as the HAL's vendor features: each that reads, of a
    /// type the HAL has, whose value its own schema takes. A text whose longest the SDK
    /// doesn't say is read only, and so is a value the camera keeps through its power
    /// ([`crate::kept`]), its help saying why.
    pub fn vendor(&self, dev: &dyn GenicamDevice) -> Vec<Feature> {
        let mut features = Vec::new();
        for name in &self.names.order {
            if self.driven(name) {
                continue;
            }
            let Ok(Some(info)) = dev.feature(name) else {
                continue;
            };
            if !info.readable {
                continue;
            }
            let Ok(value) = dev.get(name) else {
                continue;
            };
            let value = to_json(&value);
            let kept = crate::kept::kept(name).is_some();
            let mut writable = info.writable && !kept;
            let kind = match &info.kind {
                FeatureType::Integer { min, max, inc } => FeatureKind::Integer {
                    min: *min,
                    max: *max,
                    step: (*inc).max(1),
                },
                FeatureType::Float { min, max, unit, .. } if min.is_finite() && max.is_finite() => {
                    FeatureKind::Number {
                        span: Span {
                            min: *min,
                            max: *max,
                        },
                        unit: (!unit.is_empty()).then(|| unit.clone()),
                    }
                }
                FeatureType::Enumeration { choices } if !choices.is_empty() => {
                    FeatureKind::Choice {
                        choices: choices.clone(),
                    }
                }
                FeatureType::Boolean => FeatureKind::Bool,
                FeatureType::Text { max_len } => {
                    writable &= max_len.is_some();
                    let len = value.as_str().map_or(0, |s| s.chars().count());
                    FeatureKind::Text {
                        max_len: max_len.unwrap_or(len),
                    }
                }
                _ => continue,
            };
            let help = if kept {
                let why = "The camera keeps it through its power, so Tetera reads it and never \
                           sets it.";
                Some(
                    info.help
                        .as_ref()
                        .map_or(why.to_owned(), |h| format!("{h} {why}")),
                )
            } else {
                info.help.clone()
            };
            let feature = Feature {
                name: name.clone(),
                label: info.label.clone().unwrap_or_else(|| name.clone()),
                help,
                kind,
                writable,
                while_streaming: writable,
            };
            if feature.check(&value).is_ok() {
                features.push(feature);
            }
        }
        features
    }
}

/// The formats `dev` sends that the HAL takes, one for each format that reaches the sink,
/// as [`pixels::rather`] chooses: the camera's own format now first, then in its order.
fn carried_formats(dev: &dyn GenicamDevice) -> Result<Vec<&'static WireFormat>> {
    let choices = entries(dev, "PixelFormat")?;
    let now = text(dev, "PixelFormat")?;
    let mut chosen: Vec<&'static WireFormat> = Vec::new();
    for name in std::iter::once(&now).chain(&choices) {
        let Some(wire) = pixels::by_name(name).filter(|_| choices.contains(name)) else {
            continue;
        };
        match chosen.iter_mut().find(|c| c.format == wire.format) {
            Some(c) if pixels::rather(wire, c) => *c = wire,
            Some(_) => {}
            None => chosen.push(wire),
        }
    }
    if chosen.is_empty() {
        return Err(Error::hardware(format!(
            "the camera sends none of the pixel formats the HAL takes: {}",
            choices.join(", ")
        )));
    }
    Ok(chosen)
}

/// The fastest frame rate in the format set now: at the least exposure, with no frame
/// rate held, as `ResultingFrameRate` says; without it, the most `AcquisitionFrameRate`
/// takes; without either, the least exposure's. With it, the range of frame rates it can
/// be held to.
fn fastest(dev: &dyn GenicamDevice, names: &Names, least_us: f64) -> Result<(f64, Option<Range>)> {
    set(dev, names.exposure, FeatureValue::Float(least_us))?;
    let enable = names.has("AcquisitionFrameRateEnable");
    if enable {
        set_if(
            dev,
            "AcquisitionFrameRateEnable",
            FeatureValue::Boolean(false),
        )?;
    }
    let resulting = match names.resulting {
        Some(name) => Some(number(dev, name)?).filter(|fps| fps.is_finite() && *fps > 0.0),
        None => None,
    };
    // The frame rate held: its range shows with it on, where it has a switch.
    let rate = match names.frame_rate {
        Some(name) => {
            if enable {
                set_if(
                    dev,
                    "AcquisitionFrameRateEnable",
                    FeatureValue::Boolean(true),
                )?;
            }
            let info = describe(dev, name)?;
            let range = info.as_ref().filter(|info| info.writable).and_then(numbers);
            if enable {
                set_if(
                    dev,
                    "AcquisitionFrameRateEnable",
                    FeatureValue::Boolean(false),
                )?;
            }
            range
        }
        None => None,
    };
    let fps = resulting
        .or(rate
            .map(|(_, max, _)| max)
            .filter(|fps| fps.is_finite() && *fps > 0.0))
        .unwrap_or(1e6 / least_us.max(1.0));
    Ok((fps, rate))
}

/// The gain the HAL models, as a factor, and its range in dB: a `Gain` or `GainAbs` in dB
/// that writes. A gain in units of the camera's own is a vendor feature.
fn gain(dev: &dyn GenicamDevice, names: &Names) -> Result<(Option<Stepped>, Ends)> {
    let Some(name) = names.gain else {
        return Ok((None, None));
    };
    let Some(info) = describe(dev, name)? else {
        return Ok((None, None));
    };
    match &info.kind {
        FeatureType::Float { min, max, unit, .. }
            if info.writable
                && (unit.is_empty() || unit.eq_ignore_ascii_case("db"))
                && min.is_finite()
                && max.is_finite()
                && min <= max =>
        {
            let factor = |db: f64| 10f64.powf(db / 20.0);
            let range = Stepped {
                span: Span {
                    min: factor(*min),
                    max: factor(*max),
                },
                step: None,
            };
            Ok((Some(range), Some((*min, *max))))
        }
        _ => Ok((None, None)),
    }
}

/// The white balance the HAL models: a ratio for each of red, green and blue, by
/// `BalanceRatioSelector`, in the range all three take.
fn white_balance(
    dev: &dyn GenicamDevice,
    names: &Names,
) -> Result<(Option<WhiteBalanceRange>, Ends)> {
    let Some(name) = names.ratio else {
        return Ok((None, None));
    };
    let selectors = entries(dev, "BalanceRatioSelector")?;
    if !COLOURS.iter().all(|c| selectors.iter().any(|s| s == c)) {
        return Ok((None, None));
    }
    let mut range: Option<Range> = None;
    for colour in COLOURS {
        set(
            dev,
            "BalanceRatioSelector",
            FeatureValue::Enumeration(colour.into()),
        )?;
        let Some(info) = describe(dev, name)?.filter(|info| info.writable) else {
            return Ok((None, None));
        };
        let Some((min, max, inc)) = numbers(&info) else {
            return Ok((None, None));
        };
        range = Some(match range {
            Some((lo, hi, step)) => (lo.max(min), hi.min(max), step.or(inc)),
            None => (min, max, inc),
        });
    }
    let Some((min, max, step)) =
        range.filter(|(lo, hi, _)| lo.is_finite() && hi.is_finite() && lo <= hi)
    else {
        return Ok((None, None));
    };
    let auto = if names.has("BalanceWhiteAuto") {
        autos(&entries(dev, "BalanceWhiteAuto")?)
    } else {
        vec![Auto::Off]
    };
    let range = WhiteBalanceRange {
        ratio: Stepped {
            span: Span { min, max },
            step: step.filter(|s| *s > 0.0),
        },
        auto,
    };
    Ok((Some(range), Some((min, max))))
}

/// The factors the binning `name` takes, up to the HAL's 4, 1 always: those whose whole
/// frame, binned, the camera can read in every format, the size and its least being in
/// binned pixels.
fn factors(
    dev: &dyn GenicamDevice,
    name: &str,
    extent: u32,
    inc: u32,
    least: u32,
    formats: &[ModeFormat],
) -> Result<Vec<u8>> {
    let mut factors = vec![1];
    let Some(info) = describe(dev, name)?.filter(|info| info.writable) else {
        return Ok(factors);
    };
    let Some((min, max, step)) = integers(&info) else {
        return Ok(factors);
    };
    for factor in 2..=4u8 {
        let f = i64::from(factor);
        if f < min || f > max || (f - min) % step != 0 {
            continue;
        }
        let fits = formats.iter().all(|m| {
            let binned = extent / u32::from(factor);
            let binned = if m.format.bayer_pattern().is_some() {
                binned & !1
            } else {
                binned
            };
            // A size is its least and whole steps, as GenICam's `Width` is.
            binned >= least && (binned - least).is_multiple_of(inc.max(1))
        });
        if fits {
            factors.push(factor);
        }
    }
    Ok(factors)
}

/// How the camera's binnings make a pixel: the modes both its axes offer, Sum first; Sum
/// alone where it doesn't say, as SFNC's binning sums by default.
fn binning_modes(dev: &dyn GenicamDevice, names: &Names) -> Result<Vec<BinningMode>> {
    let axes = ["BinningHorizontalMode", "BinningVerticalMode"];
    let said: Vec<Vec<String>> = (axes.iter())
        .filter(|name| names.has(name))
        .map(|name| entries(dev, name))
        .collect::<Result<_>>()?;
    if said.is_empty() {
        return Ok(vec![BinningMode::Sum]);
    }
    let modes: Vec<BinningMode> = [("Sum", BinningMode::Sum), ("Average", BinningMode::Average)]
        .into_iter()
        .filter(|(entry, _)| {
            said.iter()
                .all(|choices| choices.iter().any(|c| c == entry))
        })
        .map(|(_, mode)| mode)
        .collect();
    Ok(if modes.is_empty() {
        vec![BinningMode::Sum]
    } else {
        modes
    })
}

/// The triggers it takes: free-running, and a software trigger where `FrameStart` can be
/// set on, from software, and `TriggerSoftware` runs.
fn triggers(dev: &dyn GenicamDevice, names: &Names) -> Result<Vec<Trigger>> {
    let mut triggers = vec![Trigger::FreeRun];
    if names.has("TriggerSelector") && !choose(dev, "TriggerSelector", "FrameStart")? {
        return Ok(triggers);
    }
    let on = entries(dev, "TriggerMode")?.iter().any(|e| e == "On");
    let software = entries(dev, "TriggerSource")?
        .iter()
        .any(|e| e == "Software");
    if on && software && names.has("TriggerSoftware") {
        triggers.push(Trigger::Software);
    }
    Ok(triggers)
}

/// A feature's value as JSON: a float that isn't finite is `null`, which no schema takes.
pub(crate) fn to_json(value: &FeatureValue) -> Value {
    match value {
        FeatureValue::Integer(v) => json!(v),
        FeatureValue::Float(v) => json!(v),
        FeatureValue::Enumeration(v) | FeatureValue::Text(v) => json!(v),
        FeatureValue::Boolean(v) => json!(v),
    }
}

/// A value `kind` takes, checked by its feature, as the SDK sets it.
pub(crate) fn from_json(kind: &FeatureKind, value: &Value) -> Result<FeatureValue> {
    let wrong = || Error::invalid_argument(format!("{value} isn't a value of {kind:?}"));
    Ok(match kind {
        FeatureKind::Bool => FeatureValue::Boolean(value.as_bool().ok_or_else(wrong)?),
        FeatureKind::Integer { .. } => FeatureValue::Integer(value.as_i64().ok_or_else(wrong)?),
        FeatureKind::Number { .. } => FeatureValue::Float(value.as_f64().ok_or_else(wrong)?),
        FeatureKind::Choice { .. } => {
            FeatureValue::Enumeration(value.as_str().ok_or_else(wrong)?.to_owned())
        }
        FeatureKind::Text { .. } => {
            FeatureValue::Text(value.as_str().ok_or_else(wrong)?.to_owned())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_core_keeps_its_own_features_and_passes_on_the_rest() {
        for name in [
            "Width",
            "BinningHorizontalMode",
            "AcquisitionFrameRateEnable",
            "TriggerSoftware",
        ] {
            assert!(listed(DRIVEN, name), "{name}");
        }
        for name in ["Gamma", "BlackLevel", "DeviceUserID", "Gain", "Trigge"] {
            assert!(!listed(DRIVEN, name), "{name}");
        }
        assert_eq!((lcm(4, 6), lcm(0, 3), gcd(12, 8)), (12, 3, 4));
        assert_eq!(
            autos(&["Off".into(), "Continuous".into()]),
            [Auto::Off, Auto::Continuous]
        );
    }

    #[test]
    fn values_cross_to_json_and_back_by_their_kinds() {
        let number = FeatureKind::Number {
            span: Span { min: 0.0, max: 2.0 },
            unit: None,
        };
        assert_eq!(to_json(&FeatureValue::Float(1.0)), json!(1.0));
        assert_eq!(
            from_json(&number, &json!(1)).unwrap(),
            FeatureValue::Float(1.0)
        );
        assert_eq!(to_json(&FeatureValue::Float(f64::NAN)), Value::Null);
        let choice = FeatureKind::Choice {
            choices: vec!["A".into()],
        };
        assert_eq!(
            from_json(&choice, &json!("A")).unwrap(),
            FeatureValue::Enumeration("A".into())
        );
        assert!(from_json(&FeatureKind::Bool, &json!(1)).is_err());
        let text = FeatureKind::Text { max_len: 4 };
        assert_eq!(
            from_json(&text, &json!("ab")).unwrap(),
            FeatureValue::Text("ab".into())
        );
        let int = FeatureKind::Integer {
            min: 0,
            max: 9,
            step: 1,
        };
        assert_eq!(
            from_json(&int, &json!(3)).unwrap(),
            FeatureValue::Integer(3)
        );
        assert!(from_json(&int, &json!(3.5)).is_err());
    }
}
