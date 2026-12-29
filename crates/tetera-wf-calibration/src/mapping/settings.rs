//! The mapping's settings, version 1, the checks the schema can't make, and the panel the app
//! edits them in.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tetera_ext_api::ui::Panel;
use tetera_ext_api::ui::panel::{Button, Element, Group, Number};

/// The settings' version.
pub const VERSION: u32 = 1;

/// The least and the most of [`MappingSettings::move_share`]: at most an eighth, as
/// registration's range is a quarter of its square, which spans half the frames' shorter side
/// at least (ADR-0040).
pub const SHARES: (f64, f64) = (0.02, 0.125);

/// The most of [`MappingSettings::settle_ms`].
pub const MOST_SETTLE_MS: f64 = 10_000.0;

/// How a run of `camera_stage_mapping` moves (ADR-0041, 7 and 8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct MappingSettings {
    /// How far each move is to move the image, as a share of the frames' shorter side: far
    /// enough to measure well, and near enough that the next frame has most of the last in
    /// it.
    #[schemars(range(min = 0.02, max = 0.125))]
    pub move_share: f64,
    /// How long the stage is given to settle after each move before a frame is taken, ms.
    #[schemars(range(min = 0.0, max = 10000.0))]
    pub settle_ms: f64,
}

impl Default for MappingSettings {
    /// Each move a tenth of the shorter side, as OpenFlexure's mapping moves, with 100 ms to
    /// settle.
    fn default() -> Self {
        Self {
            move_share: 0.1,
            settle_ms: 100.0,
        }
    }
}

impl MappingSettings {
    /// Every problem the schema can't see, each as `<setting>: <why>`: a number that isn't
    /// one, or is out of range.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut within = |name: &str, value: f64, least: f64, most: f64| {
            if !(value.is_finite() && (least..=most).contains(&value)) {
                out.push(format!("{name}: {least} to {most}, not {value}"));
            }
        };
        within("move_share", self.move_share, SHARES.0, SHARES.1);
        within("settle_ms", self.settle_ms, 0.0, MOST_SETTLE_MS);
        out
    }

    /// The time to settle, once its problems are none.
    pub fn settle(&self) -> Duration {
        Duration::try_from_secs_f64(self.settle_ms / 1e3).unwrap_or(Duration::ZERO)
    }
}

/// The panel: how each move is sized and how long it settles, and the run.
pub(crate) fn panel() -> Panel {
    let moves: Vec<Element> = vec![
        Number::new("move_share", "Each move, as a share of the field")
            .range(SHARES.0, SHARES.1)
            .step(0.01)
            .into(),
        Number::new("settle_ms", "Time to settle after each move")
            .unit("ms")
            .range(0.0, MOST_SETTLE_MS)
            .step(10.0)
            .into(),
    ];
    Panel::new(vec![
        Group::section("Moves", moves).into(),
        Button::new("run", "Map the camera to the stage").into(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_have_no_problems() {
        let defaults = MappingSettings::default();
        assert_eq!(defaults.problems(), Vec::<String>::new());
        assert_eq!(defaults.settle(), Duration::from_millis(100));
    }

    #[test]
    fn each_problem_is_named() {
        let wrong = MappingSettings {
            move_share: 0.5,
            settle_ms: f64::NAN,
        };
        let problems = wrong.problems();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("move_share:"), "{problems:?}");
        assert!(problems[1].starts_with("settle_ms:"), "{problems:?}");
        let none = MappingSettings {
            move_share: 0.0,
            ..MappingSettings::default()
        };
        assert_eq!(none.problems().len(), 1);
    }
}
