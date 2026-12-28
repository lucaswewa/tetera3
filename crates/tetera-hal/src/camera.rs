//! The camera (ADR-0008): what one can do, how it is set, the frames it streams, its vendor
//! features, its events, and the trait every camera implements: a driver, the simulator, a
//! fake, or a bridge to another process.
//!
//! - [`CameraCapabilities`] says what a camera can do, and checks a [`CameraConfig`] against
//!   it with one function that every camera uses, [`CameraCapabilities::check`], naming
//!   every [`Problem`]. [`CameraCapabilities::rounded`] puts each value on its step, as every
//!   camera applies it.
//! - [`Camera::start`] streams frames from the camera's own pool into a [`FrameSink`];
//!   [`Camera::stop`] is a promise that no frame follows.
//! - [`Feature`]s are the settings the HAL doesn't model, each with its schema.
//! - [`CameraEvent`]s come on a channel per subscriber.
//!
//! **Units.** Exposures are in ms, frame rates in frames a second. A gain is a factor, as a
//! frame's metadata has it: 1 gains nothing. A camera whose gain is in units of its own, with
//! no known factor for each, offers it as a vendor [`Feature`] until its factors are
//! measured, and has no gain here. A format is what reaches the sink: a driver unpacks pixels
//! that came packed, and offers RGB where the camera offers both RGB and BGR.

use crate::problem::{Problem, refuse};
use crate::span::Span;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::any::Any;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_core::frame::{Binning, FrameLayout, PixelFormat};
use tetera_core::{Cancel, Error, ErrorKind, Frame, Rect, Result, Timestamp};

/// A setting's range, and the step its values come in.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stepped {
    /// The values it takes, both ends included.
    pub span: Span,
    /// The step from the least value up, if the camera has one; any value in the span
    /// otherwise.
    pub step: Option<f64>,
}

impl Stepped {
    /// Whether `v` is finite and within the span. A value between steps is held: it is
    /// rounded, not refused.
    pub fn holds(&self, v: f64) -> bool {
        self.span.holds(v)
    }

    /// `v` on the nearest step, kept within the span; `v` itself without a step.
    pub fn nearest(&self, v: f64) -> f64 {
        let Span { min, max } = self.span;
        match self.step {
            Some(step) if step > 0.0 && step.is_finite() && v.is_finite() => {
                let most = ((max - min) / step + 1e-9).floor().max(0.0);
                min + ((v - min) / step).round().clamp(0.0, most) * step
            }
            _ => v,
        }
    }
}

/// What a mode reads out of the sensor.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModeField {
    /// The whole sensor, a pixel a site.
    Full,
    /// The whole sensor, each pixel `binning` sites together.
    Binned {
        /// The sites to a pixel.
        binning: Binning,
    },
    /// A part of the sensor, a pixel a site.
    Cropped {
        /// The part, in the sensor's sites.
        region: Rect,
    },
}

/// A pixel format a mode gives, and how fast.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModeFormat {
    /// The format of the frames, as they reach the sink, before an ROI shifts their Bayer
    /// pattern.
    pub format: PixelFormat,
    /// The fastest frame rate in it: the whole mode, the shortest exposure.
    pub max_fps: f64,
    /// The exposures it takes, in ms. They hang on the mode and the format where a sensor
    /// exposes in rows: TUCam's least exposure and its step are a row's time, which the mode
    /// and the bit depth set.
    pub exposure_ms: Stepped,
}

impl ModeFormat {
    /// Whether it exposes for `exposure`. The range's ends are compared as durations, to
    /// the nanosecond, so that an end such as 0.0184 ms is held exactly.
    pub fn takes_exposure(&self, exposure: Duration) -> bool {
        let Span { min, max } = self.exposure_ms.span;
        match (duration_ms(min.max(0.0)), duration_ms(max)) {
            (Some(least), Some(most)) => (least..=most).contains(&exposure),
            _ => false,
        }
    }

    /// `exposure` on its nearest step, within its range; as it is, if it has no step.
    pub fn nearest_exposure(&self, exposure: Duration) -> Duration {
        if self.exposure_ms.step.is_none() {
            return exposure;
        }
        let ms = self.exposure_ms.nearest(exposure.as_secs_f64() * 1e3);
        duration_ms(ms).unwrap_or(exposure)
    }
}

/// One of a camera's readout modes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraMode {
    /// Its number, as the driver knows it.
    pub id: u32,
    /// Its name, for people.
    pub name: String,
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// Whether it bins or crops the sensor.
    pub field: ModeField,
    /// The formats it gives; the first is the default.
    pub formats: Vec<ModeFormat>,
    /// A pixel's size on the sensor in this mode, in µm, a binned pixel's sites together;
    /// unknown when `None`.
    pub pixel_um: Option<f64>,
}

impl CameraMode {
    /// What it gives in `format`, if it gives it.
    pub fn format(&self, format: PixelFormat) -> Option<&ModeFormat> {
        self.formats.iter().find(|f| f.format == format)
    }

    /// The bit depths its formats give, each once, deepest first.
    pub fn bit_depths(&self) -> Vec<u8> {
        let mut bits: Vec<u8> = (self.formats.iter())
            .filter_map(|f| f.format.significant_bits())
            .collect();
        bits.sort_unstable_by(|a, b| b.cmp(a));
        bits.dedup();
        bits
    }
}

/// A setting the camera adjusts by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Auto {
    /// Set by hand.
    Off,
    /// Adjusted over the next frames, then held, and `Off` again: work that
    /// [`Camera::wait`] waits for.
    Once,
    /// Adjusted frame after frame.
    Continuous,
}

/// Each colour's gain in a colour camera's white balance, as a factor: 1 is none.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WhiteBalance {
    /// Red's.
    pub red: f64,
    /// Green's.
    pub green: f64,
    /// Blue's.
    pub blue: f64,
}

impl WhiteBalance {
    /// No colour gained over another.
    pub const NEUTRAL: Self = Self {
        red: 1.0,
        green: 1.0,
        blue: 1.0,
    };

    fn colours(self) -> [(&'static str, f64); 3] {
        [
            ("red", self.red),
            ("green", self.green),
            ("blue", self.blue),
        ]
    }
}

/// What a camera's white balance takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WhiteBalanceRange {
    /// Each colour's gain.
    pub ratio: Stepped,
    /// How it adjusts itself; `Off` is always one.
    pub auto: Vec<Auto>,
}

/// What starts each frame.
///
/// A 1.x may add a trigger, as a camera's hardware line (ADR-0035). So a match outside
/// this crate has an arm for one it doesn't know:
///
/// ```
/// use tetera_hal::Trigger;
///
/// fn said(trigger: Trigger) -> &'static str {
///     match trigger {
///         Trigger::FreeRun => "its own pace",
///         Trigger::Software => "a call to trigger",
///         _ => "another trigger",
///     }
/// }
/// assert_eq!(said(Trigger::Software), "a call to trigger");
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_hal::Trigger;
/// # fn said(trigger: Trigger) -> &'static str {
/// match trigger {
///     Trigger::FreeRun => "its own pace",
///     Trigger::Software => "a call to trigger",
/// }
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Trigger {
    /// The camera's own pace: frame after frame.
    FreeRun,
    /// One frame for each call to [`Camera::trigger`].
    Software,
}

/// The steps an ROI comes in, in the mode's pixels: across, then down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoiSteps {
    /// The steps its corner comes in.
    pub offset: (u32, u32),
    /// The steps its size comes in.
    pub size: (u32, u32),
    /// Its least size.
    pub min: (u32, u32),
}

/// How a binning on top of a mode makes a pixel of its sites. At 2 × 2 the two differ
/// fourfold in a pixel's level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BinningMode {
    /// The sites' sum: brighter, as a pixel the size of them all would be.
    #[default]
    Sum,
    /// The sites' mean: as bright as one site, with less noise.
    Average,
}

/// Where the times of a camera's frames come from: how near their
/// [`FrameMeta::exposure_start`](tetera_core::frame::FrameMeta) is to when each exposure
/// began. Either way a frame's times are on the HAL's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stamps {
    /// The camera's: it stamps each frame in ticks of its own, which the driver maps to the
    /// clock once, at the start, keeping the camera's spacing. So a stream's times are as
    /// near to the clock as that one mapping, and drift from it as the camera's own clock
    /// does: an Alvium 1800 U-507m's by about 40 ppm, 144 ms an hour (ADR-0038).
    Camera,
    /// The driver's: when each frame came, less the frame's time, as near as its coming is
    /// steady. A camera that stamps nothing, or stamps every frame 0, is stamped so.
    Arrival,
}

/// What a camera can do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraCapabilities {
    /// Its maker and model.
    pub model: String,
    /// Its serial number, where it gives one.
    pub serial: Option<String>,
    /// Its modes; the first is the default. Each mode's formats say the exposures it
    /// takes in each.
    pub modes: Vec<CameraMode>,
    /// The binnings it does on top of a mode; no binning is always one.
    pub binnings: Vec<Binning>,
    /// How those binnings make a pixel of their sites; the first is the default. One at
    /// least if it has binnings, and none if it has none.
    pub binning_modes: Vec<BinningMode>,
    /// How an ROI is cut, if it takes one.
    pub roi: Option<RoiSteps>,
    /// How its exposure adjusts itself; `Off` is always one.
    pub exposure_auto: Vec<Auto>,
    /// The gains it takes, as a factor: 1 is none. `None` if it has no gain, or none whose
    /// factors are known.
    pub gain: Option<Stepped>,
    /// Its white balance, if it is a colour camera with one.
    pub white_balance: Option<WhiteBalanceRange>,
    /// The frame rates it can be held to, in frames a second, if it can be.
    pub frame_rate: Option<Stepped>,
    /// The triggers it takes; free-running is always one.
    pub triggers: Vec<Trigger>,
    /// Where its frames' times come from.
    pub stamps: Stamps,
}

/// How a camera is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraConfig {
    /// The mode, by its number.
    pub mode: u32,
    /// The pixel format, one the mode gives.
    pub format: PixelFormat,
    /// The binning on top of the mode.
    pub binning: Binning,
    /// How the binning makes a pixel of its sites: one the camera's binnings take, while it
    /// bins. Unbinned, it says nothing.
    pub binning_mode: BinningMode,
    /// The region read out, in the mode's pixels, before binning; the whole mode when
    /// `None`.
    pub roi: Option<Rect>,
    /// The exposure, in ms, one the mode takes in the format.
    #[serde(with = "tetera_core::units::ms")]
    #[schemars(with = "f64")]
    pub exposure: Duration,
    /// Whether the camera adjusts its exposure by itself.
    pub exposure_auto: Auto,
    /// The gain, as a factor: 1 is none. A camera's with a gain, and `None` for any other,
    /// whose frames say 1.
    pub gain: Option<f64>,
    /// The white balance: a colour camera's with one, and `None` for any other.
    pub white_balance: Option<WhiteBalance>,
    /// Whether the camera adjusts its white balance by itself.
    pub white_balance_auto: Auto,
    /// The frame rate it is held to; as fast as it goes when `None`.
    pub frame_rate: Option<f64>,
    /// What starts each frame.
    pub trigger: Trigger,
}

impl CameraConfig {
    /// Whether `other` streams the same frames: the same layout, made the same way, on the
    /// same trigger. A change to anything else (the exposure, the gain, the white balance,
    /// the frame rate, the automatic settings) applies while the camera streams.
    pub fn same_stream(&self, other: &CameraConfig) -> bool {
        // The binning's mode matters only while it bins.
        let made = |c: &CameraConfig| (c.binning != Binning::NONE).then_some(c.binning_mode);
        (self.mode, self.format, self.binning, made(self), self.roi)
            == (
                other.mode,
                other.format,
                other.binning,
                made(other),
                other.roi,
            )
            && self.trigger == other.trigger
    }

    /// The gain its frames say: its own, or 1 for a camera without one.
    pub fn frame_gain(&self) -> f64 {
        self.gain.unwrap_or(1.0)
    }
}

/// A format as people name it: `Bayer16 RGGB, 12 bits`.
pub fn describe(format: PixelFormat) -> String {
    let tile = |pattern| format!("{pattern:?}").to_uppercase();
    match format {
        PixelFormat::Bayer8 { pattern } => format!("Bayer8 {}", tile(pattern)),
        PixelFormat::Bayer16 {
            pattern,
            significant_bits,
        } => format!("Bayer16 {}, {significant_bits} bits", tile(pattern)),
        PixelFormat::Mono16 { significant_bits } => format!("Mono16, {significant_bits} bits"),
        other => format!("{other:?}"),
    }
}

impl CameraCapabilities {
    /// The configuration a camera starts in: its first mode in its first format, unbinned
    /// and whole, the exposure nearest 10 ms it takes there, the least gain, a neutral
    /// white balance where it has one, nothing automatic, as fast as it goes, free-running.
    pub fn default_config(&self) -> CameraConfig {
        let mode = self.modes.first();
        let first = mode.and_then(|m| m.formats.first());
        let ms = first.map_or(10.0, |f| {
            let Span { min, max } = f.exposure_ms.span;
            min.max(10.0).min(max)
        });
        let config = CameraConfig {
            mode: mode.map_or(0, |m| m.id),
            format: first.map_or(PixelFormat::Mono8, |f| f.format),
            binning: Binning::NONE,
            binning_mode: self.binning_modes.first().copied().unwrap_or_default(),
            roi: None,
            exposure: duration_ms(ms).unwrap_or(Duration::from_millis(10)),
            exposure_auto: Auto::Off,
            gain: self.gain.map(|g| g.span.min),
            white_balance: self.white_balance.as_ref().map(|range| {
                let v = range.ratio.span.min.max(1.0).min(range.ratio.span.max);
                WhiteBalance {
                    red: v,
                    green: v,
                    blue: v,
                }
            }),
            white_balance_auto: Auto::Off,
            frame_rate: None,
            trigger: Trigger::FreeRun,
        };
        self.rounded(&config)
    }

    /// The mode numbered `id`.
    pub fn mode(&self, id: u32) -> Result<&CameraMode> {
        self.modes.iter().find(|m| m.id == id).ok_or_else(|| {
            let ids: Vec<String> = self.modes.iter().map(|m| m.id.to_string()).collect();
            Error::invalid_argument(format!(
                "the camera has no mode {id}; its modes are {}",
                ids.join(", ")
            ))
        })
    }

    /// Everything wrong with `config` for this camera, each with its setting; none if it
    /// takes it.
    pub fn problems(&self, config: &CameraConfig) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut bad =
            |setting: &str, message: String| problems.push(Problem::new(setting, message));
        let mode = self.mode(config.mode);
        if let Err(e) = &mode {
            bad("mode", e.message().into());
        }
        let mode = mode.ok();
        if let Some(mode) = mode
            && mode.format(config.format).is_none()
        {
            let formats: Vec<String> = mode.formats.iter().map(|f| describe(f.format)).collect();
            bad(
                "format",
                format!(
                    "mode {} gives {}, not {}",
                    mode.id,
                    formats.join(" or "),
                    describe(config.format)
                ),
            );
        }
        if config.binning != Binning::NONE && !self.binnings.contains(&config.binning) {
            let Binning { x, y } = config.binning;
            bad("binning", format!("the camera doesn't bin {x} × {y}"));
        }
        // A camera without binnings refuses the binning itself, above.
        if config.binning != Binning::NONE
            && !self.binning_modes.is_empty()
            && !self.binning_modes.contains(&config.binning_mode)
        {
            let made = |m: BinningMode| match m {
                BinningMode::Sum => "sum",
                BinningMode::Average => "average",
            };
            let can: Vec<&str> = self.binning_modes.iter().map(|&m| made(m)).collect();
            bad(
                "binning_mode",
                format!(
                    "the camera's binnings {} a pixel's sites; they don't {}",
                    can.join(" or "),
                    made(config.binning_mode)
                ),
            );
        }
        if let (Some(roi), Some(mode)) = (config.roi, mode) {
            for message in self.roi_problems(roi, mode) {
                bad("roi", message);
            }
        }
        if let Some(mode) = mode
            && config.binning != Binning::NONE
            && mode.format(config.format).is_some()
            && let Ok(whole) = FrameLayout::new(config.format, mode.width, mode.height)
            && let Ok(cut) = config.roi.map_or(Ok(whole), |roi| whole.cropped(roi))
        {
            let (w, h) = config.binning.size(cut.width, cut.height, cut.format);
            if w == 0 || h == 0 {
                let Binning { x, y } = config.binning;
                let (cw, ch) = (cut.width, cut.height);
                bad(
                    "binning",
                    format!("{x} × {y} leaves no pixel of a {cw} × {ch} frame"),
                );
            }
        }
        if let Some(f) = self.mode_format(config)
            && !f.takes_exposure(config.exposure)
        {
            let Span { min, max } = f.exposure_ms.span;
            let ms = config.exposure.as_secs_f64() * 1e3;
            let format = describe(config.format);
            bad(
                "exposure",
                format!(
                    "mode {} in {format} exposes {min} to {max} ms, not {ms}",
                    config.mode
                ),
            );
        }
        if config.exposure_auto != Auto::Off && !self.exposure_auto.contains(&config.exposure_auto)
        {
            let auto = config.exposure_auto;
            bad(
                "exposure_auto",
                format!("the camera's exposure can't be {auto:?}"),
            );
        }
        match (&self.gain, config.gain) {
            (None, Some(_)) => bad("gain", "the camera has no gain; leave it out".into()),
            (Some(_), None) => bad("gain", "the camera has a gain: give it, as a factor".into()),
            (Some(range), Some(gain)) if !range.holds(gain) => {
                let Span { min, max } = range.span;
                bad(
                    "gain",
                    format!("the camera's gain is {min} to {max}, not {gain}"),
                );
            }
            _ => {}
        }
        match (&self.white_balance, config.white_balance) {
            (None, Some(_)) => bad(
                "white_balance",
                "the camera has no white balance; leave it out".into(),
            ),
            (Some(_), None) => bad(
                "white_balance",
                "the camera has a white balance: give each colour's gain".into(),
            ),
            (Some(range), Some(balance)) => {
                for (colour, v) in balance.colours() {
                    if !range.ratio.holds(v) {
                        let Span { min, max } = range.ratio.span;
                        bad(
                            "white_balance",
                            format!("{colour}'s gain is {min} to {max}, not {v}"),
                        );
                    }
                }
            }
            (None, None) => {}
        }
        let auto = config.white_balance_auto;
        let offered = (self.white_balance.as_ref()).is_some_and(|range| range.auto.contains(&auto));
        if auto != Auto::Off && !offered {
            bad(
                "white_balance_auto",
                format!("the camera's white balance can't be {auto:?}"),
            );
        }
        match (&self.frame_rate, config.frame_rate) {
            (None, Some(_)) => bad(
                "frame_rate",
                "the camera can't be held to a frame rate".into(),
            ),
            (Some(range), Some(fps)) if !range.holds(fps) || fps <= 0.0 => {
                let Span { min, max } = range.span;
                bad(
                    "frame_rate",
                    format!("the camera runs at {min} to {max} frames a second, not {fps}"),
                );
            }
            _ => {}
        }
        if config.trigger != Trigger::FreeRun && !self.triggers.contains(&config.trigger) {
            let trigger = config.trigger;
            bad(
                "trigger",
                format!("the camera takes no {trigger:?} trigger"),
            );
        }
        problems
    }

    /// What `config`'s mode gives in its format, if the camera has the mode and the mode
    /// the format: the exposures it takes there, and how fast it goes.
    pub fn mode_format(&self, config: &CameraConfig) -> Option<&ModeFormat> {
        let mode = self.modes.iter().find(|m| m.id == config.mode)?;
        mode.format(config.format)
    }

    fn roi_problems(&self, roi: Rect, mode: &CameraMode) -> Vec<String> {
        let Some(steps) = self.roi else {
            return vec!["the camera reads out the whole mode; it takes no ROI".into()];
        };
        let mut problems = Vec::new();
        let whole = Rect::new(0, 0, mode.width, mode.height);
        if roi.is_empty() || !whole.contains_rect(&roi) {
            problems.push(format!(
                "{roi:?} isn't inside mode {}'s {} × {} pixels",
                mode.id, mode.width, mode.height
            ));
        }
        let ((ox, oy), (sx, sy), (mx, my)) = (steps.offset, steps.size, steps.min);
        if !roi.x.is_multiple_of(ox.max(1)) || !roi.y.is_multiple_of(oy.max(1)) {
            problems.push(format!(
                "its corner comes in steps of {ox} across and {oy} down, not ({}, {})",
                roi.x, roi.y
            ));
        }
        if !roi.width.is_multiple_of(sx.max(1)) || !roi.height.is_multiple_of(sy.max(1)) {
            problems.push(format!(
                "its size comes in steps of {sx} across and {sy} down, not {} × {}",
                roi.width, roi.height
            ));
        }
        if roi.width < mx || roi.height < my {
            problems.push(format!(
                "it is at least {mx} × {my}, not {} × {}",
                roi.width, roi.height
            ));
        }
        problems
    }

    /// Whether this camera takes `config`: an [`ErrorKind::InvalidArgument`] error naming
    /// every problem if it doesn't. Every camera checks its configuration with this.
    pub fn check(&self, config: &CameraConfig) -> Result<()> {
        refuse(&self.problems(config))
    }

    /// `config` as a camera applies it: the exposure on its nearest step in the mode and
    /// format, and the gain, the white balance and the frame rate each on theirs, each
    /// within its range. Every camera applies a configuration so, and reads back what it
    /// applied.
    pub fn rounded(&self, config: &CameraConfig) -> CameraConfig {
        let mut c = config.clone();
        if let Some(f) = self.mode_format(config) {
            c.exposure = f.nearest_exposure(c.exposure);
        }
        if let (Some(range), Some(gain)) = (&self.gain, &mut c.gain) {
            *gain = range.nearest(*gain);
        }
        if let (Some(range), Some(balance)) = (&self.white_balance, &mut c.white_balance) {
            for v in [&mut balance.red, &mut balance.green, &mut balance.blue] {
                *v = range.ratio.nearest(*v);
            }
        }
        if let (Some(range), Some(fps)) = (&self.frame_rate, &mut c.frame_rate) {
            *fps = range.nearest(*fps);
        }
        c
    }

    /// The layout of the frames `config` gives: the mode, cut to the ROI, binned. A Bayer
    /// mosaic binned keeps whole tiles; unbinned, it keeps the ROI's size.
    pub fn layout(&self, config: &CameraConfig) -> Result<FrameLayout> {
        self.check(config)?;
        let mode = self.mode(config.mode)?;
        let whole = FrameLayout::new(config.format, mode.width, mode.height)?;
        let cut = match config.roi {
            Some(roi) => whole.cropped(roi)?,
            None => whole,
        };
        match config.binning {
            Binning::NONE => Ok(cut),
            binning => cut.binned(binning),
        }
    }

    /// The region of the sensor `config` reads, in the sensor's sites: what its frames'
    /// metadata records as their ROI.
    pub fn sensor_region(&self, config: &CameraConfig) -> Result<Rect> {
        self.check(config)?;
        let mode = self.mode(config.mode)?;
        let roi = (config.roi).unwrap_or(Rect::new(0, 0, mode.width, mode.height));
        Ok(match mode.field {
            ModeField::Full => roi,
            ModeField::Binned { binning } => {
                let (x, y) = (u32::from(binning.x), u32::from(binning.y));
                let (w, h) = (roi.width.saturating_mul(x), roi.height.saturating_mul(y));
                Rect::new(roi.x.saturating_mul(x), roi.y.saturating_mul(y), w, h)
            }
            ModeField::Cropped { region } => {
                let (x, y) = (
                    region.x.saturating_add(roi.x),
                    region.y.saturating_add(roi.y),
                );
                Rect::new(x, y, roi.width, roi.height)
            }
        })
    }

    /// The time from one frame's start to the next's when free-running: the longest of the
    /// mode's fastest frame, the exposure, and the frame rate it is held to.
    pub fn frame_time(&self, config: &CameraConfig) -> Result<Duration> {
        self.check(config)?;
        let mode = self.mode(config.mode)?;
        let fastest = mode.format(config.format).map_or(0.0, |f| f.max_fps);
        let held = config.frame_rate.unwrap_or(f64::INFINITY).min(fastest);
        let readout = Duration::try_from_secs_f64(1.0 / held).unwrap_or(Duration::ZERO);
        Ok(readout.max(config.exposure))
    }
}

/// `ms` milliseconds, if that is a duration.
fn duration_ms(ms: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(ms / 1e3).ok()
}

/// Why a camera dropped frames.
///
/// A 1.x may add a reason (ADR-0035). So a match outside this crate has an arm for one it
/// doesn't know:
///
/// ```
/// use tetera_hal::DropReason;
///
/// fn said(reason: DropReason) -> &'static str {
///     match reason {
///         DropReason::NoBuffer => "no buffer was free",
///         DropReason::Missed => "the camera never gave them",
///         DropReason::Broken => "they came broken",
///         DropReason::Malformed => "they came otherwise than it was set",
///         _ => "another reason",
///     }
/// }
/// assert_eq!(said(DropReason::Missed), "the camera never gave them");
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_hal::DropReason;
/// # fn said(reason: DropReason) -> &'static str {
/// match reason {
///     DropReason::NoBuffer => "no buffer was free",
///     DropReason::Missed => "the camera never gave them",
///     DropReason::Broken => "they came broken",
///     DropReason::Malformed => "they came otherwise than it was set",
/// }
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DropReason {
    /// No buffer of the pool was free: the sink keeps its frames longer than they come.
    NoBuffer,
    /// The camera never gave them: a gap in its stream, or the driver fell behind it.
    Missed,
    /// They came broken, a part missing, as the MIChrome 20's green sites can be.
    Broken,
    /// They came otherwise than the camera was set: of another size or layout.
    Malformed,
}

/// What a camera reports as it goes.
///
/// A 1.x may add an event (ADR-0035). So a match outside this crate has an arm for one it
/// doesn't know:
///
/// ```
/// use tetera_hal::CameraEvent;
///
/// fn said(event: &CameraEvent) -> &'static str {
///     match event {
///         CameraEvent::Configured { .. } => "configured",
///         CameraEvent::Settled { .. } => "settled",
///         CameraEvent::FeatureSet { .. } => "a feature set",
///         CameraEvent::Started => "started",
///         CameraEvent::Dropped { .. } => "frames dropped",
///         CameraEvent::Stopped => "stopped",
///         CameraEvent::Disconnected { .. } => "disconnected",
///         CameraEvent::Reconnected { .. } => "reconnected",
///         CameraEvent::Error { .. } => "failed",
///         _ => "another event",
///     }
/// }
/// assert_eq!(said(&CameraEvent::Started), "started");
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_hal::CameraEvent;
/// # fn said(event: &CameraEvent) -> &'static str {
/// match event {
///     // Each named as above, and no arm for the rest.
/// #   CameraEvent::Configured { .. } => "configured",
/// #   CameraEvent::Settled { .. } => "settled",
/// #   CameraEvent::FeatureSet { .. } => "a feature set",
/// #   CameraEvent::Started => "started",
/// #   CameraEvent::Dropped { .. } => "frames dropped",
/// #   CameraEvent::Stopped => "stopped",
/// #   CameraEvent::Disconnected { .. } => "disconnected",
/// #   CameraEvent::Reconnected { .. } => "reconnected",
/// #   CameraEvent::Error { .. } => "failed",
/// }
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
#[non_exhaustive]
pub enum CameraEvent {
    /// Set to a new configuration, as it applied it. Said too when the camera read its
    /// capabilities again and they, or the configuration they take, had changed
    /// ([`Camera::capabilities`]).
    Configured {
        /// The configuration.
        config: CameraConfig,
    },
    /// An automatic exposure or white balance run `Once` has settled: the settings it
    /// chose, back to `Off`.
    Settled {
        /// The configuration now.
        config: CameraConfig,
    },
    /// A vendor feature was set, which may have changed the capabilities
    /// ([`Camera::capabilities`]).
    FeatureSet {
        /// The feature's name.
        name: String,
        /// Its value now.
        value: Value,
    },
    /// Streaming started.
    Started,
    /// Frames lost, and why.
    Dropped {
        /// How many.
        count: u64,
        /// Why.
        reason: DropReason,
    },
    /// Streaming stopped, by `stop` or by a failure: no frame comes after it.
    Stopped,
    /// The camera has gone, unplugged or silent. Until it is back, every call that needs
    /// it fails as [`ErrorKind::Hardware`], and a stream delivers nothing.
    Disconnected {
        /// When it was found gone, on the camera's clock.
        at: Timestamp,
        /// How.
        message: String,
    },
    /// The camera is back, set as it was: a stream that was running delivers again, into
    /// the same sink.
    Reconnected {
        /// When, on the camera's clock.
        at: Timestamp,
    },
    /// Something went wrong out of any call, such as a stream that failed.
    Error {
        /// Its kind.
        kind: ErrorKind,
        /// What went wrong.
        message: String,
    },
}

/// What a vendor feature's value is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FeatureKind {
    /// On or off.
    Bool,
    /// A whole number from `min` up in steps of `step`, to `max`.
    Integer {
        /// The least.
        min: i64,
        /// The most.
        max: i64,
        /// The step, 1 or more.
        step: i64,
    },
    /// A number within `span`.
    Number {
        /// The values it takes.
        span: Span,
        /// Its unit, for people, such as `°C`.
        unit: Option<String>,
    },
    /// One of a list, such as GenICam's enumerations.
    Choice {
        /// The choices.
        choices: Vec<String>,
    },
    /// Text of up to `max_len` characters.
    Text {
        /// The most characters.
        max_len: usize,
    },
}

impl FeatureKind {
    /// What is wrong with `value` for this kind, if anything.
    fn problem(&self, value: &Value) -> Option<String> {
        match (self, value) {
            (Self::Bool, Value::Bool(_)) => None,
            (Self::Integer { min, max, step }, Value::Number(n)) => match n.as_i64() {
                // Its steps are counted from `min` unsigned, as a range may span every i64, as
                // many of GenApi's do: `v - min` would overflow.
                Some(v)
                    if (*min..=*max).contains(&v)
                        && v.abs_diff(*min) % (*step).max(1).unsigned_abs() == 0 =>
                {
                    None
                }
                _ => Some(format!("a whole number {min} to {max} in steps of {step}")),
            },
            (Self::Number { span, .. }, Value::Number(n)) => match n.as_f64() {
                Some(v) if span.holds(v) => None,
                _ => Some(format!("a number {} to {}", span.min, span.max)),
            },
            (Self::Choice { choices }, Value::String(s)) if choices.contains(s) => None,
            (Self::Choice { choices }, _) => Some(format!("one of {}", choices.join(", "))),
            (Self::Text { max_len }, Value::String(s)) if s.chars().count() <= *max_len => None,
            (Self::Text { max_len }, _) => Some(format!("text of up to {max_len} characters")),
            (Self::Bool, _) => Some("true or false".into()),
            (Self::Integer { min, max, step }, _) => {
                Some(format!("a whole number {min} to {max} in steps of {step}"))
            }
            (Self::Number { span, .. }, _) => {
                Some(format!("a number {} to {}", span.min, span.max))
            }
        }
    }

    /// Its values' JSON Schema.
    pub fn schema(&self) -> Value {
        match self {
            Self::Bool => json!({"type": "boolean"}),
            Self::Integer { min, max, step } => {
                let mut schema = json!({"type": "integer", "minimum": min, "maximum": max});
                // JSON Schema counts `multipleOf` from 0, and a feature its steps from `min`:
                // the two agree only where `min` is a multiple of the step. Elsewhere the
                // schema says less, and `check` refuses a value between the steps.
                let step = (*step).max(1);
                if min.rem_euclid(step) == 0 {
                    schema["multipleOf"] = json!(step);
                }
                schema
            }
            Self::Number { span, unit } => {
                let mut schema =
                    json!({"type": "number", "minimum": span.min, "maximum": span.max});
                if let Some(unit) = unit {
                    schema["unit"] = json!(unit);
                }
                schema
            }
            Self::Choice { choices } => json!({"type": "string", "enum": choices}),
            Self::Text { max_len } => json!({"type": "string", "maxLength": max_len}),
        }
    }
}

/// A vendor feature: a setting the HAL doesn't model, such as a GenICam feature or Tucsen's
/// processing, which the app's manual settings panel shows from its schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Feature {
    /// Its name, unique to the camera: GenICam's for a GenICam camera, such as `Gamma`.
    pub name: String,
    /// Its name, for people.
    pub label: String,
    /// What it does, for people.
    pub help: Option<String>,
    /// What its value is.
    pub kind: FeatureKind,
    /// Whether it can be set, or only read.
    pub writable: bool,
    /// Whether it can be set while the camera streams.
    pub while_streaming: bool,
}

impl Feature {
    /// The feature named `name` among `features`, or [`ErrorKind::NotFound`].
    pub fn find<'a>(features: &'a [Feature], name: &str) -> Result<&'a Feature> {
        (features.iter().find(|f| f.name == name))
            .ok_or_else(|| Error::not_found(format!("the camera has no feature {name:?}")))
    }

    /// Whether `value` is one it takes: an [`ErrorKind::InvalidArgument`] error saying what
    /// it takes if not.
    pub fn check(&self, value: &Value) -> Result<()> {
        match self.kind.problem(value) {
            None => Ok(()),
            Some(takes) => Err(Error::invalid_argument(format!(
                "{} takes {takes}, not {value}",
                self.name
            ))),
        }
    }

    /// Its value's JSON Schema, with its label, its help, and whether it is read only.
    pub fn schema(&self) -> Value {
        let mut schema = self.kind.schema();
        schema["title"] = json!(self.label);
        if let Some(help) = &self.help {
            schema["description"] = json!(help);
        }
        if !self.writable {
            schema["readOnly"] = json!(true);
        }
        schema
    }
}

/// Where a streaming camera delivers its frames. Frames come from a pool the camera owns,
/// and a sink may keep them as long as it likes: the camera drops frames meanwhile, and
/// says so, as [`DropReason::NoBuffer`]. A sink is called on the camera's thread, so it
/// hands frames on rather than working on them. One slow to return holds that thread: the
/// frames that come meanwhile may be lost before they reach the pool, and are said as
/// [`DropReason::Missed`], or as [`DropReason::Broken`] where one came only in part.
pub trait FrameSink: Send + Sync {
    /// One frame, in order.
    fn deliver(&self, frame: Frame);
}

impl<F: Fn(Frame) + Send + Sync> FrameSink for F {
    fn deliver(&self, frame: Frame) {
        self(frame)
    }
}

/// A camera, shared by every thread that uses it.
///
/// Calls that start work return at once: [`Camera::start`], [`Camera::trigger`], and a
/// [`Camera::configure`] that sets an automatic setting `Once`. [`Camera::wait`] and the
/// events say when the work ends. Calls that block for the camera ([`Camera::snap`] and
/// [`Camera::wait`]) take a timeout, measured on the camera's clock, and a [`Cancel`].
///
/// Errors: a setting the capabilities refuse is [`ErrorKind::InvalidArgument`], whatever
/// the camera is doing, and changes nothing; what can't be done while streaming is
/// [`ErrorKind::Busy`]; while the camera is gone, every call that needs it is
/// [`ErrorKind::Hardware`], and `capabilities` and `config` still answer.
pub trait Camera: Send + Sync {
    /// What it can do.
    ///
    /// Setting a vendor feature can change it, as a GenICam camera's link's throughput
    /// limit changes each format's exposures and fastest rate (ADR-0038). So a client that
    /// keeps the capabilities reads them again after [`CameraEvent::FeatureSet`] and after
    /// [`CameraEvent::Configured`]:
    ///
    /// - a camera answers with what it can do since the feature was set;
    /// - one that can read them again only while stopped answers as before until its stream
    ///   stops, then reads them again, and says `Configured` if they changed;
    /// - a configuration they no longer take is fitted to them, and said as `Configured`.
    fn capabilities(&self) -> CameraCapabilities;

    /// How it is set now: as it applied the last configuration, with what its automatic
    /// settings have chosen since.
    fn config(&self) -> CameraConfig;

    /// Sets it to `config`, checked by [`CameraCapabilities::check`] and applied as
    /// [`CameraCapabilities::rounded`] gives it. While streaming, a configuration that
    /// changes the stream ([`CameraConfig::same_stream`]) is `Busy`; any other is applied
    /// as the stream goes on, and reaches its frames as the next paragraph says.
    ///
    /// **Which frames a change while streaming reaches.** Each frame whose exposure begins
    /// after `configure` returns is taken with the new settings, and its metadata says so. A
    /// frame whose exposure began before it returned may have been taken with the old
    /// settings or the new, and its metadata may say either. On an Alvium 1800 U-507m, the
    /// frame in flight keeps its old exposure, a new gain applied as it is read out may
    /// reach it, and the driver labels it with the configuration it last wrote (ADR-0038).
    /// So a client that needs a frame's settings exactly takes them from the first frame
    /// whose [`FrameMeta::exposure_start`](tetera_core::frame::FrameMeta) is after its own
    /// clock's time of the return: a boundary as near as the camera's [`Stamps`] place
    /// each exposure.
    fn configure(&self, config: &CameraConfig) -> Result<()>;

    /// Starts streaming frames to `sink`; `Busy` if it is streaming already.
    fn start(&self, sink: Arc<dyn FrameSink>) -> Result<()>;

    /// Stops streaming. Once it returns, no frame reaches the sink, and the camera holds no
    /// clone of it. Stopping a camera that isn't streaming does nothing.
    fn stop(&self) -> Result<()>;

    /// Whether it is streaming.
    fn is_streaming(&self) -> bool;

    /// One frame, as configured, whatever the trigger: within `timeout` or
    /// [`ErrorKind::Timeout`]; `Busy` while streaming.
    fn snap(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame>;

    /// Starts one frame, while streaming on a software trigger; `InvalidArgument`
    /// otherwise.
    fn trigger(&self) -> Result<()>;

    /// Waits until no automatic setting runs `Once`, and gives the configuration then; at
    /// once if none does. A run settles over frames, so it waits for frames to come.
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<CameraConfig>;

    /// Its vendor features. What the camera would keep through its power, as the settings
    /// it loads as it starts, is offered read-only, or not offered: a GenICam camera's is
    /// listed by SFNC's names (ADR-0038).
    fn features(&self) -> Vec<Feature>;

    /// The value of the feature `name`; [`ErrorKind::NotFound`] if it has none.
    fn feature(&self, name: &str) -> Result<Value>;

    /// Sets the feature `name` to `value`, checked by [`Feature::check`]. A read-only
    /// feature is `InvalidArgument`; one that can't be set while streaming is `Busy` then.
    /// The capabilities may change with it, as [`Camera::capabilities`] says.
    fn set_feature(&self, name: &str, value: &Value) -> Result<()>;

    /// Its events, from now on.
    fn subscribe(&self) -> Receiver<CameraEvent>;

    /// The camera as its own type, for a crate that knows its kind: a simulator's controls,
    /// or a driver's own features. `None` unless the implementation offers it, as
    /// `Some(self)`, which [`FakeCamera`](crate::fake::FakeCamera) does. Never for what
    /// this trait already says (ADR-0008, rule 9); [`Stage::as_any`](crate::Stage::as_any)
    /// shows its use.
    fn as_any(&self) -> Option<&dyn Any> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::frame::BayerPattern;

    fn bayer(bits: u8) -> PixelFormat {
        PixelFormat::bayer16(BayerPattern::Rggb, bits).unwrap()
    }

    fn stepped(min: f64, max: f64, step: Option<f64>) -> Stepped {
        Stepped {
            span: Span { min, max },
            step,
        }
    }

    pub(crate) fn caps() -> CameraCapabilities {
        // As TUCam's, each format's exposures come in steps of its own row's time.
        let format = |format, max_fps, exposure_ms| ModeFormat {
            format,
            max_fps,
            exposure_ms,
        };
        CameraCapabilities {
            model: "Test".into(),
            serial: None,
            modes: vec![
                CameraMode {
                    id: 0,
                    name: "full".into(),
                    width: 64,
                    height: 48,
                    field: ModeField::Full,
                    formats: vec![
                        format(bayer(12), 15.0, stepped(0.1, 1_000.0, Some(0.1))),
                        format(
                            PixelFormat::Bayer8 {
                                pattern: BayerPattern::Rggb,
                            },
                            30.0,
                            stepped(0.05, 500.0, Some(0.05)),
                        ),
                    ],
                    pixel_um: Some(2.4),
                },
                CameraMode {
                    id: 3,
                    name: "half".into(),
                    width: 32,
                    height: 24,
                    field: ModeField::Binned {
                        binning: Binning::new(2, 2).unwrap(),
                    },
                    formats: vec![format(
                        PixelFormat::Mono8,
                        60.0,
                        stepped(0.5, 250.0, Some(0.5)),
                    )],
                    pixel_um: None,
                },
            ],
            binnings: vec![Binning::new(2, 2).unwrap()],
            binning_modes: vec![BinningMode::Sum],
            roi: Some(RoiSteps {
                offset: (2, 2),
                size: (4, 2),
                min: (8, 2),
            }),
            exposure_auto: vec![Auto::Off, Auto::Once],
            gain: Some(stepped(1.0, 16.0, None)),
            white_balance: Some(WhiteBalanceRange {
                ratio: stepped(0.5, 4.0, Some(0.25)),
                auto: vec![Auto::Off, Auto::Continuous],
            }),
            frame_rate: Some(stepped(1.0, 60.0, None)),
            triggers: vec![Trigger::FreeRun, Trigger::Software],
            stamps: Stamps::Camera,
        }
    }

    /// `caps` with every format's exposures `exposure_ms`.
    fn exposing(mut caps: CameraCapabilities, exposure_ms: Stepped) -> CameraCapabilities {
        for mode in &mut caps.modes {
            for f in &mut mode.formats {
                f.exposure_ms = exposure_ms;
            }
        }
        caps
    }

    fn settings(c: &CameraCapabilities, config: &CameraConfig) -> Vec<String> {
        c.problems(config).into_iter().map(|p| p.setting).collect()
    }

    #[test]
    fn the_default_config_is_taken_and_lays_out_the_whole_mode() {
        let c = caps();
        let config = c.default_config();
        assert_eq!(
            (config.mode, config.format, config.exposure, config.gain),
            (0, bayer(12), Duration::from_millis(10), Some(1.0))
        );
        assert_eq!(config.white_balance, Some(WhiteBalance::NEUTRAL));
        assert_eq!(config.binning_mode, BinningMode::Sum);
        c.check(&config).unwrap();
        let layout = c.layout(&config).unwrap();
        assert_eq!(
            (layout.width, layout.height, layout.format),
            (64, 48, bayer(12))
        );
        assert_eq!(
            c.frame_time(&config).unwrap(),
            Duration::from_secs_f64(1.0 / 15.0)
        );
        let short = CameraCapabilities {
            white_balance: None,
            gain: None,
            ..exposing(caps(), stepped(0.1, 5.0, None))
        };
        let config = short.default_config();
        assert_eq!(
            (config.exposure, config.white_balance, config.gain),
            (Duration::from_millis(5), None, None)
        );
        assert_eq!(
            config.frame_gain(),
            1.0,
            "a camera without gain gains nothing"
        );
        short.check(&config).unwrap();
        assert_eq!(caps().modes[0].bit_depths(), [12, 8]);
    }

    #[test]
    fn an_roi_and_binning_shape_the_frames_and_shift_the_pattern() {
        let c = caps();
        let config = CameraConfig {
            roi: Some(Rect::new(4, 2, 32, 20)),
            binning: Binning::new(2, 2).unwrap(),
            ..c.default_config()
        };
        let layout = c.layout(&config).unwrap();
        assert_eq!((layout.width, layout.height), (16, 10));
        let odd = CameraCapabilities {
            roi: Some(RoiSteps {
                offset: (1, 1),
                size: (2, 2),
                min: (2, 2),
            }),
            ..caps()
        };
        let config = CameraConfig {
            roi: Some(Rect::new(1, 0, 8, 2)),
            ..c.default_config()
        };
        let pattern = odd.layout(&config).unwrap().format.bayer_pattern();
        assert_eq!(pattern, Some(BayerPattern::Grbg), "an odd column first");
    }

    #[test]
    fn each_thing_wrong_is_named_with_its_setting_and_all_are_said() {
        let c = caps();
        let base = c.default_config();
        let with = |change: fn(&mut CameraConfig)| {
            let mut config = base.clone();
            change(&mut config);
            config
        };
        let two = Binning::new(2, 2).unwrap();
        let four = Binning::new(4, 4).unwrap();
        let cases: [(CameraConfig, &[&str]); 18] = [
            (with(|c| c.mode = 9), &["mode"]),
            (with(|c| c.mode = 3), &["format"]),
            (
                with(|c| c.binning = Binning::new(4, 4).unwrap()),
                &["binning"],
            ),
            (with(|c| c.roi = Some(Rect::new(1, 0, 6, 1))), &["roi"; 3]),
            (with(|c| c.roi = Some(Rect::new(60, 0, 8, 2))), &["roi"]),
            (
                with(|c| (c.exposure, c.gain) = (Duration::ZERO, Some(f64::NAN))),
                &["exposure", "gain"],
            ),
            // 600 ms is mode 0's in 12 bits, and beyond it in 8 bits or in mode 3.
            (with(|c| c.exposure = Duration::from_millis(600)), &[]),
            (
                with(|c| {
                    c.exposure = Duration::from_millis(600);
                    c.format = PixelFormat::Bayer8 {
                        pattern: BayerPattern::Rggb,
                    };
                }),
                &["exposure"],
            ),
            (
                with(|c| {
                    (c.mode, c.format) = (3, PixelFormat::Mono8);
                    c.exposure = Duration::from_millis(600);
                }),
                &["exposure"],
            ),
            (with(|c| c.gain = None), &["gain"]),
            (
                with(|c| (c.exposure_auto, c.white_balance_auto) = (Auto::Continuous, Auto::Once)),
                &["exposure_auto", "white_balance_auto"],
            ),
            (with(|c| c.white_balance = None), &["white_balance"]),
            (
                with(|c| {
                    let wrong = WhiteBalance {
                        red: 9.0,
                        blue: 0.0,
                        ..WhiteBalance::NEUTRAL
                    };
                    c.white_balance = Some(wrong);
                }),
                &["white_balance"; 2],
            ),
            (with(|c| c.frame_rate = Some(0.5)), &["frame_rate"]),
            (
                CameraConfig {
                    roi: Some(Rect::new(0, 0, 8, 4)),
                    binning: two,
                    format: PixelFormat::Bayer8 {
                        pattern: BayerPattern::Rggb,
                    },
                    ..base.clone()
                },
                &[],
            ),
            (
                CameraConfig {
                    roi: Some(Rect::new(0, 0, 8, 2)),
                    binning: four,
                    ..base.clone()
                },
                &["binning"; 2],
            ),
            // The binning's mode counts only while it bins.
            (with(|c| c.binning_mode = BinningMode::Average), &[]),
            (
                CameraConfig {
                    binning: two,
                    binning_mode: BinningMode::Average,
                    ..base.clone()
                },
                &["binning_mode"],
            ),
        ];
        for (config, expected) in cases {
            assert_eq!(settings(&c, &config), expected, "{config:?}");
        }
        let err = c
            .check(&CameraConfig {
                mode: 9,
                gain: Some(0.5),
                ..base.clone()
            })
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidArgument);
        assert_eq!(
            err.to_string(),
            "mode: the camera has no mode 9; its modes are 0, 3; \
             gain: the camera's gain is 1 to 16, not 0.5"
        );
        let said = |c: &CameraCapabilities, config: &CameraConfig| {
            c.check(config).unwrap_err().to_string()
        };
        let mono8 = CameraConfig {
            mode: 3,
            format: PixelFormat::Mono8,
            exposure: Duration::from_millis(600),
            binning: two,
            binning_mode: BinningMode::Average,
            ..base.clone()
        };
        assert_eq!(
            said(&c, &mono8),
            "binning_mode: the camera's binnings sum a pixel's sites; they don't average; \
             exposure: mode 3 in Mono8 exposes 0.5 to 250 ms, not 600"
        );
        let unbinned = CameraCapabilities {
            binnings: Vec::new(),
            binning_modes: Vec::new(),
            ..caps()
        };
        assert_eq!(
            said(
                &unbinned,
                &CameraConfig {
                    binning: two,
                    ..base.clone()
                }
            ),
            "binning: the camera doesn't bin 2 × 2"
        );
        let without_gain = CameraCapabilities {
            gain: None,
            ..caps()
        };
        assert_eq!(
            said(&without_gain, &base),
            "gain: the camera has no gain; leave it out"
        );
        assert_eq!(
            said(
                &c,
                &CameraConfig {
                    gain: None,
                    ..base.clone()
                }
            ),
            "gain: the camera has a gain: give it, as a factor"
        );
        let mono = CameraCapabilities {
            white_balance: None,
            frame_rate: None,
            triggers: vec![Trigger::FreeRun],
            roi: None,
            ..caps()
        };
        let wrong = CameraConfig {
            frame_rate: Some(10.0),
            trigger: Trigger::Software,
            roi: Some(Rect::new(0, 0, 8, 2)),
            ..base.clone()
        };
        assert_eq!(
            settings(&mono, &wrong),
            ["roi", "white_balance", "frame_rate", "trigger"]
        );
        assert!(c.layout(&CameraConfig { mode: 9, ..base }).is_err());
    }

    #[test]
    fn values_are_rounded_to_their_steps_within_their_ranges() {
        let s = stepped(0.0184, 19_340.0, Some(0.0049));
        assert!((s.nearest(1.0) - (0.0184 + 200.0 * 0.0049)).abs() < 1e-12);
        assert_eq!(s.nearest(-5.0), 0.0184, "never below the least");
        assert!(s.nearest(1e9) <= 19_340.0, "never above the most");
        assert_eq!(stepped(1.0, 2.0, None).nearest(1.234), 1.234);
        let c = caps();
        let config = CameraConfig {
            exposure: Duration::from_micros(2_540),
            gain: Some(3.3),
            white_balance: Some(WhiteBalance {
                red: 1.4,
                green: 1.0,
                blue: 3.9,
            }),
            ..c.default_config()
        };
        let r = c.rounded(&config);
        assert_eq!(r.exposure, Duration::from_micros(2_500));
        assert_eq!(r.gain, Some(3.3), "no step");
        assert_eq!(
            r.white_balance,
            Some(WhiteBalance {
                red: 1.5,
                green: 1.0,
                blue: 4.0
            })
        );
        assert_eq!(c.rounded(&r), r, "once is enough");
        // Each mode and format rounds to its own step: 2.8 ms is a step of mode 0's in 12
        // bits, and between two of mode 3's, which are 0.5 ms.
        let at = |mode, format| {
            let config = CameraConfig {
                mode,
                format,
                exposure: Duration::from_micros(2_800),
                ..c.default_config()
            };
            c.rounded(&config).exposure
        };
        assert_eq!(at(0, bayer(12)), Duration::from_micros(2_800));
        assert_eq!(at(3, PixelFormat::Mono8), Duration::from_millis(3));
        assert_eq!(
            at(9, PixelFormat::Mono8),
            Duration::from_micros(2_800),
            "a mode it hasn't, as it is"
        );
    }

    #[test]
    fn a_live_change_keeps_the_stream_and_a_layout_change_does_not() {
        let base = caps().default_config();
        let live = CameraConfig {
            exposure: Duration::from_millis(20),
            gain: Some(2.0),
            exposure_auto: Auto::Once,
            frame_rate: Some(5.0),
            binning_mode: BinningMode::Average,
            ..base.clone()
        };
        assert!(base.same_stream(&live), "the binning's mode, unbinned, too");
        let binned = CameraConfig {
            binning: Binning::new(2, 2).unwrap(),
            ..base.clone()
        };
        for other in [
            CameraConfig {
                mode: 3,
                ..base.clone()
            },
            CameraConfig {
                roi: Some(Rect::new(0, 0, 8, 2)),
                ..base.clone()
            },
            CameraConfig {
                trigger: Trigger::Software,
                ..base.clone()
            },
            binned.clone(),
        ] {
            assert!(!base.same_stream(&other), "{other:?}");
        }
        let averaged = CameraConfig {
            binning_mode: BinningMode::Average,
            ..binned.clone()
        };
        assert!(!binned.same_stream(&averaged), "the binning's mode, binned");
    }

    #[test]
    fn features_check_their_values_and_describe_them_as_json_schema() {
        let feature = |kind| Feature {
            name: "F".into(),
            label: "A feature".into(),
            help: Some("For tests".into()),
            kind,
            writable: false,
            while_streaming: true,
        };
        let int = feature(FeatureKind::Integer {
            min: 0,
            max: 255,
            step: 5,
        });
        int.check(&json!(25)).unwrap();
        for bad in [json!(26), json!(260), json!(1.5), json!("25")] {
            assert_eq!(
                int.check(&bad).unwrap_err().kind(),
                ErrorKind::InvalidArgument
            );
        }
        assert_eq!(
            int.check(&json!(26)).unwrap_err().to_string(),
            "F takes a whole number 0 to 255 in steps of 5, not 26"
        );
        // A range of every i64, as GenApi gives many, is checked without overflowing.
        let every = feature(FeatureKind::Integer {
            min: i64::MIN,
            max: i64::MAX,
            step: 1,
        });
        for good in [i64::MIN, -1, 0, 1, i64::MAX] {
            every.check(&json!(good)).unwrap();
        }
        let even = feature(FeatureKind::Integer {
            min: i64::MIN,
            max: i64::MAX,
            step: 2,
        });
        even.check(&json!(i64::MAX - 1)).unwrap();
        even.check(&json!(i64::MIN + 2)).unwrap();
        assert_eq!(
            even.check(&json!(i64::MAX)).unwrap_err().kind(),
            ErrorKind::InvalidArgument,
            "an odd number of steps from the least"
        );
        assert_eq!(every.schema()["multipleOf"], json!(1), "{}", every.schema());
        // Steps from a least that isn't a multiple of the step: 1, 3, 5, 7 and 9. JSON
        // Schema's `multipleOf` would refuse them all, so the schema leaves it out.
        let odd = feature(FeatureKind::Integer {
            min: 1,
            max: 9,
            step: 2,
        });
        odd.check(&json!(3)).unwrap();
        assert_eq!(
            odd.check(&json!(4)).unwrap_err().to_string(),
            "F takes a whole number 1 to 9 in steps of 2, not 4"
        );
        assert_eq!(
            odd.schema(),
            json!({"type": "integer", "minimum": 1, "maximum": 9,
                   "title": "A feature", "description": "For tests", "readOnly": true})
        );
        let negative = feature(FeatureKind::Integer {
            min: -10,
            max: 10,
            step: 5,
        });
        assert_eq!(
            negative.schema()["multipleOf"],
            json!(5),
            "-10 is a multiple of 5"
        );
        assert_eq!(
            int.schema(),
            json!({"type": "integer", "minimum": 0, "maximum": 255, "multipleOf": 5,
                   "title": "A feature", "description": "For tests", "readOnly": true})
        );
        let choice = feature(FeatureKind::Choice {
            choices: vec!["a".into(), "b".into()],
        });
        choice.check(&json!("b")).unwrap();
        assert!(choice.check(&json!("c")).is_err() && choice.check(&json!(1)).is_err());
        let number = feature(FeatureKind::Number {
            span: Span {
                min: -1.0,
                max: 1.0,
            },
            unit: Some("°C".into()),
        });
        number.check(&json!(0.5)).unwrap();
        assert!(number.check(&json!(2)).is_err() && number.check(&json!(true)).is_err());
        assert_eq!(number.kind.schema()["unit"], "°C");
        let text = feature(FeatureKind::Text { max_len: 3 });
        text.check(&json!("µm!")).unwrap();
        assert!(text.check(&json!("four")).is_err() && text.check(&json!(4)).is_err());
        let flag = feature(FeatureKind::Bool);
        flag.check(&json!(false)).unwrap();
        assert!(flag.check(&json!(0)).is_err());
        let all = [int, flag];
        assert_eq!(
            Feature::find(&all, "F").unwrap().kind,
            FeatureKind::Integer {
                min: 0,
                max: 255,
                step: 5
            }
        );
        assert_eq!(
            Feature::find(&all, "G").unwrap_err().kind(),
            ErrorKind::NotFound
        );
    }

    #[test]
    fn capabilities_configs_and_events_round_trip_through_json() {
        let c = caps();
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(
            serde_json::from_str::<CameraCapabilities>(&json).unwrap(),
            c
        );
        let value = serde_json::to_value(&c).unwrap();
        assert_eq!(
            (&value["binning_modes"], &value["stamps"]),
            (&json!(["sum"]), &json!("camera"))
        );
        assert_eq!(
            value["modes"][0]["formats"][0]["exposure_ms"],
            json!({"span": {"min": 0.1, "max": 1000.0}, "step": 0.1})
        );
        let config = CameraConfig {
            roi: Some(Rect::new(4, 2, 8, 4)),
            exposure: Duration::from_micros(2_500),
            ..c.default_config()
        };
        let json = serde_json::to_value(&config).unwrap();
        assert_eq!(
            (&json["exposure"], &json["trigger"], &json["exposure_auto"]),
            (&json!(2.5), &json!("free_run"), &json!("off"))
        );
        assert_eq!(
            (&json["gain"], &json["binning_mode"]),
            (&json!(1.0), &json!("sum"))
        );
        assert_eq!(json["format"]["kind"], "bayer16");
        assert_eq!(
            serde_json::from_value::<CameraConfig>(json).unwrap(),
            config
        );
        let without_gain = CameraConfig {
            gain: None,
            ..config.clone()
        };
        let json = serde_json::to_value(&without_gain).unwrap();
        assert_eq!(
            json["gain"],
            Value::Null,
            "a camera without gain gives none"
        );
        assert_eq!(
            serde_json::from_value::<CameraConfig>(json).unwrap(),
            without_gain
        );
        for event in [
            CameraEvent::Configured {
                config: config.clone(),
            },
            CameraEvent::Settled { config },
            CameraEvent::FeatureSet {
                name: "Gamma".into(),
                value: json!(1.2),
            },
            CameraEvent::Started,
            CameraEvent::Dropped {
                count: 2,
                reason: DropReason::NoBuffer,
            },
            CameraEvent::Stopped,
            CameraEvent::Disconnected {
                at: Timestamp::default(),
                message: "gone".into(),
            },
            CameraEvent::Reconnected {
                at: Timestamp::default(),
            },
            CameraEvent::Error {
                kind: ErrorKind::Hardware,
                message: "gone".into(),
            },
        ] {
            let json = serde_json::to_string(&event).unwrap();
            assert_eq!(serde_json::from_str::<CameraEvent>(&json).unwrap(), event);
        }
        assert_eq!(
            serde_json::to_value(CameraEvent::Dropped {
                count: 2,
                reason: DropReason::Missed
            })
            .unwrap(),
            json!({"event": "dropped", "count": 2, "reason": "missed"})
        );
        assert_eq!(describe(bayer(12)), "Bayer16 RGGB, 12 bits");
        assert_eq!(
            describe(PixelFormat::Bayer8 {
                pattern: BayerPattern::Gbrg
            }),
            "Bayer8 GBRG"
        );
        assert_eq!(
            describe(PixelFormat::mono16(10).unwrap()),
            "Mono16, 10 bits"
        );
        assert_eq!(describe(PixelFormat::Rgb8), "Rgb8");
    }
}
