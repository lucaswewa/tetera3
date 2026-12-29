//! The workflow `dark`: master darks, frames averaged with the light off, at the camera's
//! exposure and gain, at each exposure and gain its settings list, and at the current flat's
//! where the flat waits for its dark; recorded as the next version of the camera's set.
//!
//! **The light off.** A run is refused while a channel of the instrument's light is on. The
//! camera says no black level, so a light left on that no channel shows, or a lens left
//! open, is found by the frames: their mean at the darks' longest exposure and at a short
//! one, whose difference is the light alone, as the sensor's offset is the same in both. A
//! dark lit by more than [`DARK_LIMIT`] of full scale that way is refused, saying how lit.
//!
//! **Frames** are the preview's while the camera streams, each exposed after the camera was
//! set and after the one before, as the frames' metadata says; snapped while it doesn't. The
//! camera is set back as the run found it, however the run ends.

use super::frames::{self, Borrowed, Colours, averaged, quantile};
use crate::Isp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::hal::camera::{Camera, CameraCapabilities, CameraConfig};
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::node::Value;
use tetera_ext_api::ui::panel::{Button, Integer, Toggle};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::workflow::parse;
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor};
use tetera_store::calibration::{
    EXPOSURE_TOLERANCE, MasterDark, Measurement, Part, Version, same_gain,
};

/// The settings' version.
pub const VERSION: u32 = 1;

/// The most frames a master averages.
pub const MOST_FRAMES: u32 = 256;

/// The most versions of a set kept.
pub const MOST_KEPT: u32 = 100;

/// How lit a dark may be, a share of full scale: a light left on, or a lens not capped, is
/// far more (Tetera's Q104).
pub const DARK_LIMIT: f64 = 0.01;

/// How far above its colour's median a hot pixel is, in σ, σ the interquartile range over
/// 1.349: Tetera's.
pub const HOT_SIGMA: f64 = 10.0;

/// The most hot pixels a report places; it counts them all.
pub const HOT_PLACED: usize = 1_000;

/// Frames of each exposure the light check averages.
const PROBE_FRAMES: u32 = 2;

/// What the app says `dark` does.
const BLURB: &str = "Takes master darks with the light off, at the camera's exposure and gain \
                     and at those its settings list, for the live view to subtract.";

/// What a run of `dark` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct DarkSettings {
    /// Frames averaged into each master: 16, as Tetera's.
    #[schemars(range(min = 1, max = 256))]
    pub frames: u32,
    /// Exposures to take darks at besides the camera's own, ms, each at each gain.
    pub exposures_ms: Vec<f64>,
    /// Gains to take darks at besides the camera's own, as factors.
    pub gains: Vec<f64>,
    /// Versions of the camera's calibration set kept, its current one among them.
    #[schemars(range(min = 1, max = 100))]
    pub versions_kept: u32,
    /// Take the darks out of the current set, measuring none: their correction turns off.
    pub take_out: bool,
}

impl Default for DarkSettings {
    fn default() -> Self {
        Self {
            frames: 16,
            exposures_ms: Vec::new(),
            gains: Vec::new(),
            versions_kept: 10,
            take_out: false,
        }
    }
}

impl DarkSettings {
    /// What is wrong with them, each said: none if they can run.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !(1..=MOST_FRAMES).contains(&self.frames) {
            problems.push(format!(
                "a master averages 1 to {MOST_FRAMES} frames, not {}",
                self.frames
            ));
        }
        for e in &self.exposures_ms {
            if !(e.is_finite() && *e > 0.0) {
                problems.push(format!("an exposure is above 0 ms, not {e}"));
            }
        }
        for g in &self.gains {
            if !(g.is_finite() && *g > 0.0) {
                problems.push(format!("a gain is above 0, not {g}"));
            }
        }
        if !(1..=MOST_KEPT).contains(&self.versions_kept) {
            problems.push(format!(
                "a set keeps 1 to {MOST_KEPT} versions, not {}",
                self.versions_kept
            ));
        }
        problems
    }

    /// Refused, saying what is wrong, unless they can run.
    pub fn check(&self) -> Result<()> {
        match self.problems().as_slice() {
            [] => Ok(()),
            problems => Err(Error::invalid_argument(problems.join("; "))),
        }
    }
}

/// What a master dark says of itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DarkReport {
    /// Its frames' exposure, ms, as the camera took it.
    pub exposure_ms: f64,
    /// Their gain.
    pub gain: f64,
    /// Frames averaged.
    pub frames: u32,
    /// Its mean, counts.
    pub mean: f64,
    /// Its samples' spread, counts rms.
    pub spread: f64,
    /// Its median, counts: the sensor's offset, as no black level is said.
    pub median: f64,
    /// σ, its interquartile range over 1.349, counts.
    pub sigma: f64,
    /// Its hot pixels, [`HOT_SIGMA`] σ or more above its median.
    pub hot: u64,
    /// The first [`HOT_PLACED`] of them: column and row.
    pub hot_at: Vec<[u32; 2]>,
}

/// How lit the darks were found, by two exposures' frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LightCheck {
    /// The exposures, ms: a short one, and a long.
    pub exposures_ms: [f64; 2],
    /// Their frames' means, a share of full scale.
    pub levels: [f64; 2],
    /// How lit the longest dark is, a share of full scale: under [`DARK_LIMIT`].
    pub lit: f64,
}

/// What a run of `dark` gives back, as its job's output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DarkTaken {
    /// The camera's calibration set.
    pub set: u32,
    /// Its new version, now its current.
    pub version: u32,
    /// Each master taken; none where they were taken out.
    pub darks: Vec<DarkReport>,
    /// How lit they were found; none where none was measured.
    pub light: Option<LightCheck>,
    /// Whether the set's flat applies now, having its dark.
    pub flat_applies: bool,
}

/// The workflow `dark`, recording into the ISP's sets.
pub(crate) struct DarkWorkflow {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    isp: Arc<Isp>,
}

impl DarkWorkflow {
    /// `dark`, recording into `isp`'s sets.
    pub(crate) fn new(isp: Arc<Isp>) -> Result<Self> {
        let settings = Settings::typed::<DarkSettings>(VERSION)?;
        let descriptor = WorkflowDescriptor::new(
            super::ID,
            "Darks",
            Category::Calibration,
            settings.schema().clone(),
        )
        .blurb(BLURB)
        .panel(panel());
        Ok(Self {
            descriptor,
            settings,
            isp,
        })
    }

    /// The masters, measured and recorded.
    fn take(&self, ctx: &Context, settings: &DarkSettings) -> Result<DarkTaken> {
        let camera = ctx.camera()?.clone();
        let now = frames::now(ctx, &*camera)?;
        let sets = self.isp.calibrations();
        let kept = settings.versions_kept as usize;
        let full = frames::full_scale(camera.config().format)?;
        light_off(ctx)?;
        let current = sets.current(&now.setup);
        let plan = plan(&camera, settings, current.as_ref().map(|c| &*c.version))?;
        let borrowed = Borrowed::new(camera.clone());
        let light = light_check(ctx, &camera, &borrowed, &plan, full)?;
        let total = u64::from(settings.frames) * plan.len() as u64;
        let mut taken = Vec::new();
        for (i, (exposure, gain)) in plan.iter().enumerate() {
            let config = borrowed.set(*exposure, *gain)?;
            let exposure_ms = ms(config.exposure);
            let done = u64::from(settings.frames) * i as u64;
            let said = format!("A dark at {exposure_ms} ms and a gain of {gain}");
            let stack = averaged(ctx, &camera, settings.frames, |k| {
                ctx.progress(Progress::new(&said).with_items(done + k, Some(total)));
            })?;
            taken.push((exposure_ms, config.frame_gain(), stack));
        }
        drop(borrowed);
        let mut darks = Vec::new();
        let mut reports = Vec::new();
        for (exposure_ms, gain, stack) in taken {
            let pixels = stack.mean()?;
            let report = report(exposure_ms, gain, stack.frames(), &pixels)?;
            let json = serde_json::to_value(&report).map_err(internal)?;
            reports.push(report);
            let dark = MasterDark {
                exposure_ms,
                gain,
                pixels,
            };
            darks.push((dark, json));
        }
        let recorded = sets.record(&now.setup, Measurement::Darks(darks), kept)?;
        let flat_applies = (recorded.version.flat.as_ref()).is_some_and(|f| f.dark.is_some());
        Ok(DarkTaken {
            set: recorded.set,
            version: recorded.version.version,
            darks: reports,
            light: Some(light),
            flat_applies,
        })
    }
}

impl Workflow for DarkWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<DarkSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: DarkSettings = parse(settings)?;
        settings.check()?;
        ctx.check()?;
        if settings.take_out {
            let camera = ctx.camera()?;
            let now = frames::now(ctx, &**camera)?;
            let kept = settings.versions_kept as usize;
            let current = self
                .isp
                .calibrations()
                .take_out(&now.setup, Part::Darks, kept)?;
            let taken = DarkTaken {
                set: current.set,
                version: current.version.version,
                darks: Vec::new(),
                light: None,
                flat_applies: false,
            };
            let output = serde_json::to_value(&taken).map_err(internal)?;
            let summary = format!(
                "Took the darks out of calibration set {}, as its version {}",
                taken.set, taken.version
            );
            return Ok(JobResult::summary(summary).with_output(output));
        }
        let taken = self.take(ctx, &settings)?;
        let output = serde_json::to_value(&taken).map_err(internal)?;
        let mut summary = format!(
            "Took {} master dark{} into calibration set {}, as its version {}",
            taken.darks.len(),
            if taken.darks.len() == 1 { "" } else { "s" },
            taken.set,
            taken.version
        );
        if taken.flat_applies {
            summary.push_str("; its flat applies");
        }
        Ok(JobResult::summary(summary).with_output(output))
    }
}

/// The settings' panel: the frames, the versions kept, taking the darks out, and the button
/// that runs it.
fn panel() -> Panel {
    Panel::new(vec![
        Integer::new("frames", "Frames")
            .range(1, i64::from(MOST_FRAMES))
            .into(),
        Integer::new("versions_kept", "Versions kept")
            .range(1, i64::from(MOST_KEPT))
            .into(),
        Toggle::new("take_out", "Take the darks out").into(),
        Button::new("run", "Take darks").into(),
    ])
}

/// An error that is a bug's, as a value that won't serialise.
fn internal(e: serde_json::Error) -> Error {
    Error::internal(format!("a dark's report as JSON: {e}"))
}

/// `d` in ms.
fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// Refused while a channel of the instrument's light is on, naming it.
fn light_off(ctx: &Context) -> Result<()> {
    let Ok(light) = ctx.illumination() else {
        return Ok(());
    };
    for channel in light.capabilities().channels {
        let state = light.state(&channel.name)?;
        if state.on {
            return Err(Error::invalid_argument(format!(
                "the light's channel `{}` is on: switch it off, and take the darks again",
                channel.name
            )));
        }
    }
    Ok(())
}

/// The exposures and gains to take darks at: the camera's own, first; each of `settings`'
/// exposures at each of its gains and the camera's; and the current flat's, where it waits
/// for its dark. Each once, within [`EXPOSURE_TOLERANCE`]; each refused unless the camera
/// takes it.
fn plan(
    camera: &Arc<dyn Camera>,
    settings: &DarkSettings,
    current: Option<&Version>,
) -> Result<Vec<(Duration, f64)>> {
    let capabilities = camera.capabilities();
    let config = camera.config();
    let own = (config.exposure, config.frame_gain());
    let mut gains = vec![own.1];
    gains.extend(settings.gains.iter().copied());
    let mut exposures = vec![config.exposure];
    for e in &settings.exposures_ms {
        exposures.push(Duration::from_secs_f64(e / 1e3));
    }
    let mut asked: Vec<(Duration, f64)> = vec![own];
    for gain in &gains {
        for exposure in &exposures {
            asked.push((*exposure, *gain));
        }
    }
    let waiting = current
        .and_then(|v| v.flat.as_ref())
        .filter(|f| f.dark.is_none());
    if let Some(flat) = waiting {
        asked.push((Duration::from_secs_f64(flat.exposure_ms / 1e3), flat.gain));
    }
    let mut plan: Vec<(Duration, f64)> = Vec::new();
    for (exposure, gain) in asked {
        let exposure = takes(&capabilities, &config, exposure)?;
        if gain != 1.0 || config.gain.is_some() {
            gain_taken(&capabilities, gain)?;
        }
        let e = ms(exposure);
        let has = plan
            .iter()
            .any(|(x, g)| same_gain(*g, gain) && (ms(*x) - e).abs() <= EXPOSURE_TOLERANCE * e);
        if !has {
            plan.push((exposure, gain));
        }
    }
    Ok(plan)
}

/// `exposure`, as the camera set as `config` takes it, rounded to its step: refused, saying
/// its range, if it takes none so long or so short.
fn takes(
    capabilities: &CameraCapabilities,
    config: &CameraConfig,
    exposure: Duration,
) -> Result<Duration> {
    let mode = capabilities.mode(config.mode)?;
    let format = mode.format(config.format).ok_or_else(|| {
        Error::invalid_argument(format!(
            "the camera's mode {} has no format {:?}",
            config.mode, config.format
        ))
    })?;
    let exposure = format.nearest_exposure(exposure);
    if !format.takes_exposure(exposure) {
        let span = format.exposure_ms.span;
        return Err(Error::invalid_argument(format!(
            "the camera takes exposures from {} to {} ms, not {}",
            span.min,
            span.max,
            ms(exposure)
        )));
    }
    Ok(exposure)
}

/// Refused, saying why, unless the camera takes the gain `gain`.
fn gain_taken(capabilities: &CameraCapabilities, gain: f64) -> Result<()> {
    match &capabilities.gain {
        Some(range) if range.holds(gain) => Ok(()),
        Some(range) => Err(Error::invalid_argument(format!(
            "the camera's gain is from {} to {}, not {gain}",
            range.span.min, range.span.max
        ))),
        None => Err(Error::invalid_argument(format!(
            "the camera sets no gain, so a dark at a gain of {gain} can't be taken"
        ))),
    }
}

/// How lit the darks of `plan` would be, by frames at its longest exposure and at a short
/// one, at its first gain, the camera's own: refused over [`DARK_LIMIT`], saying how lit.
/// Where the camera takes no second exposure, unchecked, and said so.
fn light_check(
    ctx: &Context,
    camera: &Arc<dyn Camera>,
    borrowed: &Borrowed,
    plan: &[(Duration, f64)],
    full: f64,
) -> Result<LightCheck> {
    let gain = plan[0].1;
    let longest = (plan.iter().map(|(e, _)| *e).max()).unwrap_or(borrowed.found().exposure);
    let capabilities = camera.capabilities();
    let config = camera.config();
    let mode = capabilities.mode(config.mode)?;
    let span = (mode.format(config.format))
        .map(|f| f.exposure_ms.span)
        .ok_or_else(|| Error::internal("the camera's format has no exposures"))?;
    let shortest = takes(
        &capabilities,
        &config,
        Duration::from_secs_f64(span.min.max(1e-3) / 1e3),
    )?;
    // The pair as far apart as the camera allows: the longest dark and the shortest exposure,
    // or, for a dark at the shortest, four times it.
    let (short, long) = if ms(longest) >= 2.0 * ms(shortest) {
        (shortest, longest)
    } else {
        let four = takes(&capabilities, &config, shortest.saturating_mul(4));
        match four {
            Ok(four) if ms(four) >= 2.0 * ms(shortest) => (shortest, four),
            _ => {
                ctx.warn("the camera takes no exposure far enough from the darks' to check them for light: the darks are unchecked");
                let level = 0.0;
                return Ok(LightCheck {
                    exposures_ms: [ms(longest), ms(longest)],
                    levels: [level, level],
                    lit: 0.0,
                });
            }
        }
    };
    ctx.progress(Progress::new("Checking for light"));
    let level = |exposure: Duration| -> Result<(f64, f64)> {
        let config = borrowed.set(exposure, gain)?;
        let stack = averaged(ctx, camera, PROBE_FRAMES, |_| {})?;
        let mean = stack.means().iter().sum::<f64>() / stack.means().len().max(1) as f64;
        Ok((ms(config.exposure), mean / full))
    };
    let (short_ms, short_level) = level(short)?;
    let (long_ms, long_level) = level(long)?;
    let rate = (long_level - short_level).max(0.0) / (long_ms - short_ms);
    let lit = rate * ms(longest);
    let check = LightCheck {
        exposures_ms: [short_ms, long_ms],
        levels: [short_level, long_level],
        lit,
    };
    if lit > DARK_LIMIT {
        return Err(Error::invalid_argument(format!(
            "light reaches the sensor: frames at {long_ms} ms are {:.1} % of full scale brighter \
             than at {short_ms} ms, so a dark at {} ms is {:.1} % lit, and a dark is under \
             {:.0} %; switch the light off, or cover the camera, and take them again",
            100.0 * (long_level - short_level),
            ms(longest),
            100.0 * lit,
            100.0 * DARK_LIMIT
        )));
    }
    Ok(check)
}

/// What the master dark `pixels`, of `frames` frames at `exposure_ms` and `gain`, says of
/// itself: its level, its spread, and its hot pixels, judged against its own colour's.
fn report(exposure_ms: f64, gain: f64, frames: u32, pixels: &Value) -> Result<DarkReport> {
    let values = frames::values(pixels)?;
    let colours = Colours::of(pixels)?;
    let n = values.len().max(1) as f64;
    let mean = values.iter().sum::<f64>() / n;
    let spread = (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt();
    let mut sorted = values.clone();
    let median = quantile(&mut sorted, 0.5);
    let sigma = (quantile(&mut sorted, 0.75) - quantile(&mut sorted, 0.25)) / 1.349;
    // A count's rounding has a σ of 1/√12 of a count: an 8-bit master's quartiles can meet.
    let above = median + HOT_SIGMA * sigma.max(1.0 / 12f64.sqrt());
    let (mut hot, mut hot_at) = (0u64, Vec::new());
    let per_row = colours.width * colours.channels;
    for (k, v) in values.iter().enumerate() {
        if *v >= above {
            hot += 1;
            if hot_at.len() < HOT_PLACED {
                let x = (k % per_row) / colours.channels;
                hot_at.push([x as u32, (k / per_row) as u32]);
            }
        }
    }
    Ok(DarkReport {
        exposure_ms,
        gain,
        frames,
        mean,
        spread,
        median,
        sigma,
        hot,
        hot_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::frame::BayerPattern;
    use tetera_ext_api::node::{Channels, Image, Mosaic, Sites};

    #[test]
    fn the_settings_say_what_is_wrong_with_them() {
        assert!(DarkSettings::default().problems().is_empty());
        let wrong = DarkSettings {
            frames: 0,
            exposures_ms: vec![-1.0],
            gains: vec![f64::NAN],
            versions_kept: 0,
            take_out: false,
        };
        let problems = wrong.problems();
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert!(
            wrong
                .check()
                .unwrap_err()
                .message()
                .contains("1 to 256 frames")
        );
    }

    #[test]
    fn a_reports_hot_pixels_are_far_above_the_median_and_placed() {
        let mut sites = vec![100u16; 64 * 8];
        for (k, v) in sites.iter_mut().enumerate() {
            *v += (k % 5) as u16;
        }
        sites[64 * 3 + 9] = 2_000;
        let image = Image::new(64, 8, Channels::One, sites).unwrap();
        let dark = Value::Raw(Mosaic::new(BayerPattern::Rggb, 12, Sites::from(image)).unwrap());
        let report = report(10.0, 1.0, 16, &dark).unwrap();
        assert_eq!(
            (report.hot, report.hot_at.as_slice()),
            (1, [[9, 3]].as_slice())
        );
        assert_eq!(report.median, 102.0);
    }
}
