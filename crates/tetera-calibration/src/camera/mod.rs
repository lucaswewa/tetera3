//! The camera calibration's record (P3.04, ADR-0043, 13): the exposure and gain it settled
//! on, and what each step it ran gave, kept as `calibration.camera`.
//!
//! The workflow `camera_calibration` keeps it once a run succeeds, and a run that fails
//! keeps none. Its JSON, as the app reads it through the `settings` Thing:
//!
//! ```json
//! {
//!   "setup": {"camera": "…", "mode": 0, "format": {"kind": "bayer16", …}, …},
//!   "made": "2026-12-28T21:04:05.5Z",
//!   "exposure": {
//!     "exposure": 12.5, "gain": 1.0, "level": 0.69, "target": 0.7, "tolerance": 0.05,
//!     "percentile": 99.9, "camera_auto": false, "frames": 3
//!   },
//!   "steps": [
//!     {"workflow": "white_balance", "outcome": "skipped", "reason": "not_registered"},
//!     {"workflow": "flat", "outcome": "ran", "summary": "…", "output": {…}},
//!     {"workflow": "background_detection", "outcome": "ran", "summary": "…", "output": {…}}
//!   ]
//! }
//! ```

use crate::{Record, Setup};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::time::Duration;
use tetera_core::{Result, UtcTime};
use tetera_ui_api::SettingsStore;

/// The camera's calibration, as its last run that succeeded left it. Kept as
/// `calibration.camera`, version 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraCalibration {
    /// What it was measured with: the camera as it was set, and the objective.
    pub setup: Setup,
    /// When it was made.
    pub made: UtcTime,
    /// The exposure and gain it settled on.
    pub exposure: Exposure,
    /// Each step after the exposure, in the order it came, and how it went.
    pub steps: Vec<Step>,
}

impl Record for CameraCalibration {
    const OWNER: &'static str = "calibration.camera";
    const VERSION: u32 = 1;
}

impl CameraCalibration {
    /// The step that ran or was skipped as the workflow `id`, if it came.
    pub fn step(&self, id: &str) -> Option<&Step> {
        self.steps.iter().find(|step| step.workflow == id)
    }
}

/// The exposure and gain the calibration settled on, and where the bright end of a raw
/// frame sat at them (ADR-0043, 4 to 7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exposure {
    /// The exposure, in ms.
    #[serde(with = "tetera_core::units::ms")]
    pub exposure: Duration,
    /// The gain, as a factor, 1 none; `None` for a camera without one.
    pub gain: Option<f64>,
    /// The bright end at them: the `percentile` of the brightest colour's sites, as a share
    /// of full scale.
    pub level: f64,
    /// The level it aimed at.
    pub target: f64,
    /// How far from the target it was content to settle.
    pub tolerance: f64,
    /// The percentile of the brightest colour's sites that the bright end is.
    pub percentile: f64,
    /// Whether the camera's own automatic exposure ran first.
    pub camera_auto: bool,
    /// How many frames it measured.
    pub frames: u32,
}

/// A step the calibration came to, after the exposure, and how it went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// The workflow, by its ID: `white_balance`, `flat` or `background_detection`.
    pub workflow: String,
    /// How it went: in the JSON, `outcome` and what goes with it.
    #[serde(flatten)]
    pub outcome: Outcome,
}

impl Step {
    /// The workflow `workflow`, which ran and gave `summary` and `output`.
    pub fn ran(workflow: &str, summary: impl Into<String>, output: Value) -> Self {
        Self {
            workflow: workflow.to_owned(),
            outcome: Outcome::Ran {
                summary: summary.into(),
                output,
            },
        }
    }

    /// The workflow `workflow`, skipped as `reason` says.
    pub fn skipped(workflow: &str, reason: Skip) -> Self {
        Self {
            workflow: workflow.to_owned(),
            outcome: Outcome::Skipped { reason },
        }
    }

    /// Whether it ran.
    pub fn has_run(&self) -> bool {
        matches!(self.outcome, Outcome::Ran { .. })
    }
}

impl fmt::Display for Step {
    /// `` `flat` ran: <its summary> ``, or `` `white_balance` skipped: <why> ``.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.outcome {
            Outcome::Ran { summary, .. } if summary.is_empty() => {
                write!(f, "`{}` ran", self.workflow)
            }
            Outcome::Ran { summary, .. } => write!(f, "`{}` ran: {summary}", self.workflow),
            Outcome::Skipped { reason } => write!(f, "`{}` skipped: {reason}", self.workflow),
        }
    }
}

/// How a step went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// It ran, and gave its summary and its output.
    Ran {
        /// What it did, in a sentence.
        summary: String,
        /// What it gave back: null if nothing.
        output: Value,
    },
    /// It was skipped.
    Skipped {
        /// Why.
        reason: Skip,
    },
}

/// Why a step was skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skip {
    /// No workflow of its ID is registered: the instrument has none, as before the phase
    /// that writes it lands.
    NotRegistered,
    /// The camera is monochrome, and a white balance is a colour camera's.
    Monochrome,
}

impl fmt::Display for Skip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotRegistered => "no workflow of its ID is registered",
            Self::Monochrome => "the camera is monochrome",
        })
    }
}

/// The camera's calibration kept in `store`, measured with the instrument set up as
/// `now`: `None` if none is kept, or the one kept is stale ([`Setup::is_stale`]), of
/// another version, or doesn't read.
pub fn current(store: &dyn SettingsStore, now: &Setup) -> Result<Option<CameraCalibration>> {
    Ok(crate::load::<CameraCalibration>(store)?.filter(|kept| !kept.setup.is_stale(now)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use tetera_core::ManualClock;
    use tetera_hal::fake::FakeCamera;
    use tetera_ui_api::MemorySettings;

    fn calibration() -> CameraCalibration {
        let camera = FakeCamera::new(Arc::new(ManualClock::default()), 30.0);
        CameraCalibration {
            setup: Setup::of(&camera, Some("10x")).unwrap(),
            made: UtcTime::from_unix_nanos(1_798_493_045_500_000_000),
            exposure: Exposure {
                exposure: Duration::from_micros(12_500),
                gain: Some(1.0),
                level: 0.69,
                target: 0.7,
                tolerance: 0.05,
                percentile: 99.9,
                camera_auto: false,
                frames: 3,
            },
            steps: vec![
                Step::skipped("white_balance", Skip::NotRegistered),
                Step::ran("flat", "Measured the flat", json!({"set": 4})),
                Step::ran("background_detection", "", Value::Null),
            ],
        }
    }

    #[test]
    fn the_record_reads_back_as_the_app_reads_it() {
        let record = calibration();
        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(json["exposure"]["exposure"], json!(12.5), "in ms");
        assert_eq!(json["made"], json!("2026-12-28T21:24:05.5Z"));
        assert_eq!(
            json["steps"],
            json!([
                {"workflow": "white_balance", "outcome": "skipped", "reason": "not_registered"},
                {"workflow": "flat", "outcome": "ran", "summary": "Measured the flat",
                 "output": {"set": 4}},
                {"workflow": "background_detection", "outcome": "ran", "summary": "",
                 "output": null},
            ])
        );
        assert_eq!(
            serde_json::from_value::<CameraCalibration>(json).unwrap(),
            record
        );
    }

    #[test]
    fn a_step_says_how_it_went() {
        let record = calibration();
        let lines: Vec<String> = record.steps.iter().map(Step::to_string).collect();
        assert_eq!(
            lines,
            [
                "`white_balance` skipped: no workflow of its ID is registered",
                "`flat` ran: Measured the flat",
                "`background_detection` ran",
            ]
        );
        assert!(record.step("flat").unwrap().has_run());
        assert!(!record.step("white_balance").unwrap().has_run());
        assert_eq!(record.step("autofocus"), None);
        let grey = Step::skipped("white_balance", Skip::Monochrome);
        assert_eq!(
            grey.to_string(),
            "`white_balance` skipped: the camera is monochrome"
        );
    }

    #[test]
    fn the_current_calibration_is_the_one_of_the_setup_now() {
        let store = MemorySettings::new();
        let record = calibration();
        let now = record.setup.clone();
        assert_eq!(current(&store, &now).unwrap(), None);
        crate::save(&store, &record).unwrap();
        assert_eq!(current(&store, &now).unwrap(), Some(record));
        let other = Setup {
            objective: None,
            ..now
        };
        assert_eq!(current(&store, &other).unwrap(), None, "stale");
    }
}
