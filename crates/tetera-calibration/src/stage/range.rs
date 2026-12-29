//! The range of motion, as `range_of_motion` measured it.

use super::framing::{AxisFraming, Framing};
use crate::Setup;
use serde::{Deserialize, Serialize};
use tetera_core::UtcTime;
use tetera_hal::Axis;

/// The stage's range along x and y, from the ends the image found, or the limits it was held
/// to, counted in the frame it was measured in ([`Range::framing`]). [`Range::in_frame`]
/// gives it as another frame counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Range {
    /// What it was measured with: the camera as it was set, and the objective.
    pub setup: Setup,
    /// When it was made.
    pub made: UtcTime,
    /// The frame its positions count in.
    pub framing: Framing,
    /// Along x.
    pub x: AxisRange,
    /// Along y.
    pub y: AxisRange,
    /// When `recentre` last moved the stage to its middle: none since it was measured.
    pub recentred: Option<UtcTime>,
}

impl Range {
    /// Its range along `axis`: none along z, which it doesn't measure.
    pub fn axis(&self, axis: Axis) -> Option<&AxisRange> {
        match axis {
            Axis::X => Some(&self.x),
            Axis::Y => Some(&self.y),
            Axis::Z => None,
        }
    }

    /// The range as `now` counts: each end and the middle in that frame, the two ends
    /// changing places along an axis `now` counts the other way, and the parasitic z turned
    /// if `now` counts z the other way.
    pub fn in_frame(&self, now: &Framing) -> Range {
        let z = (&self.framing.z, &now.z);
        Range {
            framing: *now,
            x: self.x.in_frame(&self.framing.x, &now.x, z),
            y: self.y.in_frame(&self.framing.y, &now.y, z),
            ..self.clone()
        }
    }

    /// The middle of x and of y, as `now` counts them.
    pub fn middle(&self, now: &Framing) -> (f64, f64) {
        let moved = self.in_frame(now);
        (moved.x.middle_um, moved.y.middle_um)
    }
}

/// The range along one axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AxisRange {
    /// The end found moving down the axis.
    pub min: End,
    /// The end found moving up it.
    pub max: End,
    /// From one end to the other, µm.
    pub travel_um: f64,
    /// The same, in the stage's steps.
    pub travel_steps: i64,
    /// Halfway between the ends, µm.
    pub middle_um: f64,
    /// The check step, µm: 15 % of the image's shorter side, and how near the true end an
    /// end the image found lies.
    pub check_um: f64,
    /// How many µm of the stage a pixel of the image was along the axis, as the probe
    /// measured it.
    pub um_per_px: f64,
    /// The parasitic z: how far the focus moved in z at each end, where `autofocus` is
    /// registered; none where it isn't.
    pub focus: Option<Focus>,
}

impl AxisRange {
    /// The range from `min` to `max`, on a stage whose step is `step_um`, found with a check
    /// step of `check_um` at `um_per_px`.
    pub fn new(
        min: End,
        max: End,
        step_um: f64,
        check_um: f64,
        um_per_px: f64,
        focus: Option<Focus>,
    ) -> AxisRange {
        let travel_um = max.at_um - min.at_um;
        AxisRange {
            travel_steps: steps(travel_um, step_um),
            middle_um: (min.at_um + max.at_um) / 2.0,
            travel_um,
            min,
            max,
            check_um,
            um_per_px,
            focus,
        }
    }

    /// This range, counted in `then`, as `now` counts it, z counted in `z.0` and now in
    /// `z.1`.
    fn in_frame(
        &self,
        then: &AxisFraming,
        now: &AxisFraming,
        z: (&AxisFraming, &AxisFraming),
    ) -> AxisRange {
        let end = |end: &End| End {
            at_um: then.to(now, end.at_um),
            ..*end
        };
        let focus = self.focus.map(|f| Focus {
            at_min_um: z.0.by(z.1, f.at_min_um),
            at_max_um: z.0.by(z.1, f.at_max_um),
        });
        let (min, max, focus) = if then.turns(now) {
            (end(&self.max), end(&self.min), focus.map(Focus::swapped))
        } else {
            (end(&self.min), end(&self.max), focus)
        };
        AxisRange {
            min,
            max,
            middle_um: then.to(now, self.middle_um),
            focus,
            ..self.clone()
        }
    }
}

/// `um` in steps of `step_um`, to the nearest: 0 for a step that isn't above 0.
pub(crate) fn steps(um: f64, step_um: f64) -> i64 {
    if step_um > 0.0 && step_um.is_finite() {
        (um / step_um).round() as i64
    } else {
        0
    }
}

/// An end of an axis's range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct End {
    /// Where it is, µm.
    pub at_um: f64,
    /// How it was found.
    pub found: Found,
}

/// How an end was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Found {
    /// The image stopped following the stage there: the stage's own end, within a check
    /// step.
    Image,
    /// The stage's travel, as its capabilities give it, or a move it refused: a limit, not
    /// an end the image found.
    Travel,
    /// The workflow's bound from where it started: a limit, not an end the image found.
    Bound,
}

impl Found {
    /// Whether it is a limit the search was held to, rather than an end the image found.
    pub fn is_limit(self) -> bool {
        self != Found::Image
    }
}

/// The parasitic z along an axis: how far the focus moved in z, from where `autofocus` found
/// it at the start to where it found it a check step inside each end, µm, counted along z
/// as the range's frame counts it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Focus {
    /// At the end found moving down the axis.
    pub at_min_um: f64,
    /// At the end found moving up it.
    pub at_max_um: f64,
}

impl Focus {
    /// The ends' places changed.
    fn swapped(self) -> Focus {
        Focus {
            at_min_um: self.at_max_um,
            at_max_um: self.at_min_um,
        }
    }
}
