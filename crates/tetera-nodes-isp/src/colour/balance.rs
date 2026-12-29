//! The workflow `white_balance`: each colour's gain from an empty, lit view, recorded as the
//! next version of the camera's set, its colour part. For a colour camera, and refused,
//! saying so, for a monochrome one. P3.04's camera calibration runs it by its ID, with its
//! own settings for it.
//!
//! **Its gains.** The exposure is set where the view's brightest colour is 45 to 80 % of full
//! scale, and its frames are averaged there and at about half of it: each colour's light,
//! counts a ms, is the two means' difference over the exposures', which leaves out the
//! sensor's offset, so the run needs no dark. Each colour's gain is the brightest colour's
//! light over its own: so no colour is lowered, a highlight clipped in every colour stays
//! white, and the glass is as bright in every colour as in its brightest. Tetera held green
//! at 1 and gained red and blue to it, which lowers a colour brighter than green, and turns a
//! highlight it clips coloured.
//!
//! **Judged** by a new frame, less the offsets and gained: its colours' means, each over
//! their mean, which are 1 where the view is white.

use super::measure::{self, Measuring, Region};
use crate::Isp;
use crate::dark::frames::{self, Borrowed, Colours, Frames};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::ui::panel::{Button, Integer, Toggle};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::workflow::parse;
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor};
use tetera_imaging::colour::{MOST_GAIN, NAMES, fixed_gains};
use tetera_store::calibration::{Measurement, Part};

/// The settings' version.
pub const VERSION: u32 = 1;

/// What the app says `white_balance` does.
const BLURB: &str = "Measures each colour's gain on an empty, lit view, so that the live view \
                     shows the glass white under the instrument's own light.";

/// What a run of `white_balance` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct WhiteBalanceSettings {
    /// Frames averaged at each of its two exposures: 8.
    #[schemars(range(min = 1, max = 256))]
    pub frames: u32,
    /// Versions of the camera's calibration set kept, its current one among them.
    #[schemars(range(min = 1, max = 100))]
    pub versions_kept: u32,
    /// Take the white balance out of the current set, measuring none: its correction turns
    /// off.
    pub take_out: bool,
}

impl Default for WhiteBalanceSettings {
    fn default() -> Self {
        Self {
            frames: 8,
            versions_kept: 10,
            take_out: false,
        }
    }
}

impl WhiteBalanceSettings {
    /// What is wrong with them, each said: none if they can run.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let most = crate::dark::MOST_FRAMES;
        if !(1..=most).contains(&self.frames) {
            problems.push(format!(
                "a white balance averages 1 to {most} frames at each exposure, not {}",
                self.frames
            ));
        }
        if !(1..=100).contains(&self.versions_kept) {
            problems.push(format!(
                "a set keeps 1 to 100 versions, not {}",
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

/// What a white balance found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WhiteBalanceReport {
    /// Its two exposures, ms, as the camera took them: the second about half the first.
    pub exposures_ms: [f64; 2],
    /// Their gain.
    pub gain: f64,
    /// Frames averaged at each.
    pub frames: u32,
    /// Each colour's mean at each exposure, red's, green's and blue's, a share of full scale.
    pub levels: [[f64; 3]; 2],
    /// Each colour's light, counts a ms.
    pub rates: [f64; 3],
    /// Each colour's offset, counts: its mean at no exposure, the sensor's own.
    pub offsets: [f64; 3],
    /// Each colour's gain: the brightest colour's light over its own.
    pub gains: [f64; 3],
    /// A new frame's colours, less their offsets and gained, each over their mean: 1 each
    /// where the view is white.
    pub balanced: [f64; 3],
}

/// What a run of `white_balance` gives back, as its job's output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WhiteBalanceTaken {
    /// The camera's calibration set.
    pub set: u32,
    /// Its new version, now its current.
    pub version: u32,
    /// The gains recorded; none where the white balance was taken out.
    pub gains: Option<[f64; 3]>,
    /// What it found; none where it was taken out.
    pub report: Option<WhiteBalanceReport>,
}

/// The workflow `white_balance`, recording into the ISP's sets.
pub(crate) struct BalanceWorkflow {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    isp: Arc<Isp>,
}

impl BalanceWorkflow {
    /// `white_balance`, recording into `isp`'s sets.
    pub(crate) fn new(isp: Arc<Isp>) -> Result<Self> {
        let settings = Settings::typed::<WhiteBalanceSettings>(VERSION)?;
        let descriptor = WorkflowDescriptor::new(
            super::WHITE_BALANCE,
            "White balance",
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

    /// The gains, measured and recorded.
    fn take(&self, ctx: &Context, settings: &WhiteBalanceSettings) -> Result<WhiteBalanceTaken> {
        let camera = ctx.camera()?.clone();
        let config = camera.config();
        let what = "a white balance";
        measure::colour_camera(&config, what)?;
        let now = frames::now(ctx, &*camera)?;
        let full = frames::full_scale(config.format)?;
        measure::light_on(ctx, what)?;
        let measuring = Measuring {
            region: Region::Whole,
            seen: "the empty view",
            what,
            brighter: "raise the light, or take the slide's specimen out of the view",
        };
        let borrowed = Borrowed::new(camera.clone());
        let (config, _) = measure::expose(ctx, &camera, &borrowed, full, &measuring)?;
        let n = settings.frames;
        let rates = measure::rates(ctx, &camera, &borrowed, &config, n, &measuring)?;
        let gains = gains(&rates.rates)?;
        ctx.progress(Progress::new("The white balance judged"));
        borrowed.set(config.exposure, config.frame_gain())?;
        let fresh = Frames::from_now(ctx, &*camera)?.next()?;
        let colours = Colours::of(&fresh)?;
        let means = Region::Whole.means(&colours, &frames::values(&fresh)?);
        let gained: [f64; 3] = std::array::from_fn(|c| (means[c] - rates.offsets[c]) * gains[c]);
        let mean = gained.iter().sum::<f64>() / 3.0;
        let balanced = gained.map(|g| g / mean);
        drop(borrowed);
        let report = WhiteBalanceReport {
            exposures_ms: rates.exposures_ms,
            gain: config.frame_gain(),
            frames: n,
            levels: rates.means.map(|m| m.map(|v| v / full)),
            rates: rates.rates,
            offsets: rates.offsets,
            gains,
            balanced,
        };
        let json = serde_json::to_value(&report).map_err(internal)?;
        let kept = settings.versions_kept as usize;
        let sets = self.isp.calibrations();
        let recorded = sets.record(&now.setup, Measurement::WhiteBalance(gains, json), kept)?;
        Ok(WhiteBalanceTaken {
            set: recorded.set,
            version: recorded.version.version,
            gains: Some(gains),
            report: Some(report),
        })
    }
}

/// Each colour's gain from its light, `rates`: the brightest colour's over its own. Refused,
/// naming it, where a colour has no light, or so little that its gain would be
/// [`MOST_GAIN`] or more.
pub(crate) fn gains(rates: &[f64; 3]) -> Result<[f64; 3]> {
    let most = rates.iter().copied().fold(f64::MIN, f64::max);
    for (c, r) in rates.iter().enumerate() {
        if !(r.is_finite() && *r > 0.0 && most / r < MOST_GAIN) {
            return Err(Error::invalid_argument(format!(
                "the empty view's {} is {:.2} % of its brightest colour's light, and a white \
                 balance gains a colour less than {MOST_GAIN:.0} times: light the view in every \
                 colour, with a whiter light, and run it again",
                NAMES[c],
                100.0 * (r / most).max(0.0)
            )));
        }
    }
    let gains = rates.map(|r| most / r);
    fixed_gains(gains)?;
    Ok(gains)
}

impl Workflow for BalanceWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<WhiteBalanceSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: WhiteBalanceSettings = parse(settings)?;
        settings.check()?;
        ctx.check()?;
        let kept = settings.versions_kept as usize;
        let (taken, summary) = if settings.take_out {
            let camera = ctx.camera()?;
            let now = frames::now(ctx, &**camera)?;
            let sets = self.isp.calibrations();
            let current = sets.take_out(&now.setup, Part::WhiteBalance, kept)?;
            let summary = format!(
                "Took the white balance out of calibration set {}, as its version {}",
                current.set, current.version.version
            );
            let taken = WhiteBalanceTaken {
                set: current.set,
                version: current.version.version,
                gains: None,
                report: None,
            };
            (taken, summary)
        } else {
            let taken = self.take(ctx, &settings)?;
            let [r, g, b] = taken.gains.unwrap_or([1.0; 3]);
            let summary = format!(
                "Took a white balance into calibration set {}, as its version {}: red gained \
                 {r:.3} times, green {g:.3} and blue {b:.3}",
                taken.set, taken.version
            );
            (taken, summary)
        };
        let output = serde_json::to_value(&taken).map_err(internal)?;
        Ok(JobResult::summary(summary).with_output(output))
    }
}

/// The settings' panel: the frames, the versions kept, taking the white balance out, and the
/// button that runs it.
fn panel() -> Panel {
    Panel::new(vec![
        Integer::new("frames", "Frames at each exposure")
            .range(1, i64::from(crate::dark::MOST_FRAMES))
            .into(),
        Integer::new("versions_kept", "Versions kept")
            .range(1, 100)
            .into(),
        Toggle::new("take_out", "Take the white balance out").into(),
        Button::new("run", "Balance the colours").into(),
    ])
}

/// An error that is a bug's, as a value that won't serialise.
fn internal(e: serde_json::Error) -> Error {
    Error::internal(format!("a white balance's report as JSON: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gains_raise_each_colour_to_the_brightest_and_lower_none() {
        let gains = gains(&[300.0, 600.0, 150.0]).unwrap();
        assert_eq!(gains, [2.0, 1.0, 4.0]);
        // Red the brightest, under a warm light: green and blue are raised to it.
        let gains = super::gains(&[800.0, 400.0, 100.0]).unwrap();
        assert_eq!(gains, [1.0, 2.0, 8.0]);
    }

    #[test]
    fn a_colour_with_no_light_or_too_little_is_refused_naming_it() {
        for rates in [
            [500.0, 500.0, 0.0],
            [500.0, 500.0, -3.0],
            [500.0, 500.0, 31.0],
        ] {
            let refused = gains(&rates).unwrap_err();
            assert!(refused.message().contains("view's blue is"), "{refused}");
        }
        let refused = gains(&[f64::NAN, 500.0, 500.0]).unwrap_err();
        assert!(refused.message().contains("view's red"), "{refused}");
        assert!(gains(&[500.0, 500.0, 32.0]).is_ok(), "15.6 times");
    }

    #[test]
    fn settings_out_of_range_are_refused_each_said() {
        let wrong = WhiteBalanceSettings {
            frames: 0,
            versions_kept: 0,
            take_out: false,
        };
        let problems = wrong.problems();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(WhiteBalanceSettings::default().check().is_ok());
    }
}
