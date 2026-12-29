//! The backlash, as `backlash` measured it.

use super::range::steps;
use crate::Setup;
use serde::{Deserialize, Serialize};
use tetera_core::UtcTime;
use tetera_hal::Axis;

/// The motion the stage loses turning back, along x and y, measured by the image with the
/// stage's compensation off: for the app to set as the `stage` owner's `backlash_steps`,
/// with the user's word (ADR-0039, 10). It is the drive's, so it doesn't depend on the frame
/// the stage counts in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeasuredBacklash {
    /// What it was measured with: the camera as it was set, and the objective.
    pub setup: Setup,
    /// When it was made.
    pub made: UtcTime,
    /// Along x.
    pub x: AxisBacklash,
    /// Along y.
    pub y: AxisBacklash,
}

impl MeasuredBacklash {
    /// Its backlash along `axis`: none along z, which it doesn't measure.
    pub fn axis(&self, axis: Axis) -> Option<&AxisBacklash> {
        match axis {
            Axis::X => Some(&self.x),
            Axis::Y => Some(&self.y),
            Axis::Z => None,
        }
    }
}

/// The backlash along one axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AxisBacklash {
    /// The motion lost turning back, µm: its turns' median.
    pub um: f64,
    /// The same, in the stage's steps, to the nearest: what `backlash_steps` takes.
    pub steps: i64,
    /// The motion lost on each turn, µm, in the order they were made, down the axis and up
    /// it in turn.
    pub turns_um: Vec<f64>,
    /// How far each of its moves went, µm: 10 % of the image's shorter side.
    pub move_um: f64,
}

impl AxisBacklash {
    /// The backlash of `turns_um`, each turn's motion lost, on a stage whose step is
    /// `step_um`, measured by moves of `move_um`: their median, none lost if there are none.
    pub fn new(turns_um: Vec<f64>, step_um: f64, move_um: f64) -> AxisBacklash {
        let um = median(&turns_um).unwrap_or(0.0);
        AxisBacklash {
            um,
            steps: steps(um, step_um),
            turns_um,
            move_um,
        }
    }
}

/// The median of `values`, the mean of the two in the middle where they are even: none of
/// none. Values that aren't numbers sort last.
pub(crate) fn median(values: &[f64]) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(sorted[n / 2]),
        _ => Some((sorted[n / 2 - 1] + sorted[n / 2]) / 2.0),
    }
}
