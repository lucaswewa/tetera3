//! The camera calibration's settings, version 1, the checks the schema can't make, and the
//! panel the app edits them in.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::ui::panel::{Button, Element, Group, Integer, Number, Toggle};
use tetera_ext_api::ui::{Panel, Values};

/// The settings' version.
pub const VERSION: u32 = 1;

/// The most frames the loop may be given to settle in.
pub const MOST_TRIES: u32 = 100;

/// How a run of `camera_calibration` sets the exposure and gain, and the settings it gives
/// each step after it (ADR-0043, 4 to 8).
///
/// The bright end of a raw frame is the `percentile` of its brightest colour's sites, as a
/// share of the format's full scale. The run sets it to `level`, within `tolerance`, by the
/// exposure first and then the gain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CameraCalibrationSettings {
    /// Where the bright end is set, as a share of full scale: below 1, so that nothing in
    /// the view clips.
    #[schemars(range(min = 0.05, max = 0.95))]
    pub level: f64,
    /// How far from `level` the bright end may settle, as a share of full scale.
    #[schemars(range(min = 0.005, max = 0.25))]
    pub tolerance: f64,
    /// The percentile of the brightest colour's sites that is the bright end: below 100,
    /// so that a few hot pixels don't count.
    #[schemars(range(min = 50.0, max = 100.0))]
    pub percentile: f64,
    /// The longest exposure, in ms, before the gain rises instead: the camera's longest, if
    /// that is shorter.
    #[schemars(range(min = 0.001, max = 100000.0))]
    pub longest_ms: f64,
    /// Whether the camera's own automatic exposure runs once first, where it has one: a
    /// first guess, which the run finishes.
    pub camera_auto: bool,
    /// The most frames the run measures before it says the exposure hasn't settled.
    #[schemars(range(min = 1, max = 100))]
    pub tries: u32,
    /// The settings `white_balance` runs with, over those kept for it.
    pub white_balance: Values,
    /// The settings `flat` runs with, over those kept for it.
    pub flat: Values,
    /// The settings `background_detection` runs with, over those kept for it.
    pub background: Values,
}

impl Default for CameraCalibrationSettings {
    /// The bright end at 0.7 of full scale, within 0.05, at the 99.9th percentile; exposures
    /// up to 100 ms; the camera's own automatic exposure first; 16 frames to settle in; and
    /// each step with the settings kept for it.
    fn default() -> Self {
        Self {
            level: 0.7,
            tolerance: 0.05,
            percentile: 99.9,
            longest_ms: 100.0,
            camera_auto: true,
            tries: 16,
            white_balance: Values::new(),
            flat: Values::new(),
            background: Values::new(),
        }
    }
}

impl CameraCalibrationSettings {
    /// Every problem the schema can't see, each as `<setting>: <why>`: a number that isn't
    /// one, or is out of range, and a band, `level` either side of `tolerance`, that
    /// doesn't lie within 0 and full scale.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut within = |name: &str, value: f64, least: f64, most: f64| {
            if !(value.is_finite() && (least..=most).contains(&value)) {
                out.push(format!("{name}: {least} to {most}, not {value}"));
                false
            } else {
                true
            }
        };
        let level = within("level", self.level, 0.05, 0.95);
        let tolerance = within("tolerance", self.tolerance, 0.005, 0.25);
        within("percentile", self.percentile, 50.0, 100.0);
        within("longest_ms", self.longest_ms, 0.001, 100_000.0);
        if !(1..=MOST_TRIES).contains(&self.tries) {
            out.push(format!("tries: 1 to {MOST_TRIES}, not {}", self.tries));
        }
        if level && tolerance && self.level - self.tolerance <= 0.0 {
            out.push(format!(
                "tolerance: {} either side of a level of {} reaches 0",
                self.tolerance, self.level
            ));
        }
        if level && tolerance && self.level + self.tolerance >= 1.0 {
            out.push(format!(
                "tolerance: {} either side of a level of {} reaches full scale, where the \
                 view clips",
                self.tolerance, self.level
            ));
        }
        out
    }
}

/// The panel: the exposure's settings, the steps' left to the settings kept for them.
pub(crate) fn panel() -> Panel {
    let exposure: Vec<Element> = vec![
        Number::new("level", "Bright end")
            .range(0.05, 0.95)
            .step(0.01)
            .into(),
        Number::new("tolerance", "Tolerance")
            .range(0.005, 0.25)
            .step(0.005)
            .into(),
        Number::new("percentile", "Percentile")
            .range(50.0, 100.0)
            .step(0.1)
            .into(),
        Number::new("longest_ms", "Longest exposure")
            .unit("ms")
            .range(0.001, 100_000.0)
            .into(),
        Toggle::new("camera_auto", "The camera's own automatic exposure first").into(),
        Integer::new("tries", "Frames to settle in")
            .range(1, i64::from(MOST_TRIES))
            .into(),
    ];
    Panel::new(vec![
        Group::section("Exposure", exposure).into(),
        Button::new("run", "Calibrate the camera").into(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_have_no_problems() {
        assert_eq!(
            CameraCalibrationSettings::default().problems(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn each_problem_is_named() {
        let wrong = CameraCalibrationSettings {
            level: f64::NAN,
            percentile: 101.0,
            tries: 0,
            ..CameraCalibrationSettings::default()
        };
        let problems = wrong.problems();
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems[0].starts_with("level:"), "{problems:?}");
        assert!(problems[1].starts_with("percentile:"), "{problems:?}");
        assert!(problems[2].starts_with("tries:"), "{problems:?}");
        let clipping = CameraCalibrationSettings {
            level: 0.9,
            tolerance: 0.1,
            ..CameraCalibrationSettings::default()
        };
        assert!(
            clipping.problems()[0].contains("full scale"),
            "{:?}",
            clipping.problems()
        );
        let dark = CameraCalibrationSettings {
            level: 0.05,
            tolerance: 0.05,
            ..CameraCalibrationSettings::default()
        };
        assert!(
            dark.problems()[0].contains("reaches 0"),
            "{:?}",
            dark.problems()
        );
    }
}
