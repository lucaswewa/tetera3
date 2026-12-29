//! The stage's record (P3.05, ADR-0044): each axis's ends and travel, the middle, the
//! backlash, the z direction and the parasitic z, kept as `calibration.stage`.
//!
//! **Each of P3.05's workflows keeps its own part,** and keeps the others as they were:
//! `range_of_motion` the range, `recentre` when it recentred, `backlash` the backlash and
//! `z_direction` the z direction. A run that fails keeps nothing.
//!
//! **What it was measured on is the stage,** by its model, its step and each axis's length
//! of travel ([`StageId`]). One measured on another stage is stale, and
//! [`StageCalibration::load`] takes it as missing. Another camera setup leaves it as it is,
//! as what it measures is the stage's: the range and the backlash each say what they were
//! measured with, their [`Setup`](crate::Setup), and the check step the range's ends are
//! found to, which the camera's field sets.
//!
//! **Its positions count in the frame they were measured in,** which the record keeps
//! ([`Framing`]): the frame's origin moves once the app recentres, and goes back to the
//! stage's own at each start (P1.17). [`Range::in_frame`] gives them as the frame counts now,
//! [`Framing::now`]. The backlash is the drive's and the z direction the stage's, so neither
//! depends on the frame.
//!
//! Its JSON, as the app reads it through the `settings` Thing:
//!
//! ```json
//! {
//!   "stage": {"model": "…", "step_um": 0.3125, "travel_um": {"x": 100000.0, "y": 75000.0, "z": 10000.0}},
//!   "range": {
//!     "setup": {"camera": "…", "mode": 0, "format": {"kind": "bayer16", …}, …},
//!     "made": "2026-12-28T21:04:05.5Z",
//!     "framing": {
//!       "x": {"travel": {"min": -50000.0, "max": 50000.0}, "inverted": false},
//!       "y": {"travel": {"min": -37500.0, "max": 37500.0}, "inverted": false},
//!       "z": {"travel": {"min": -5000.0, "max": 5000.0}, "inverted": false}
//!     },
//!     "x": {
//!       "min": {"at_um": -1000.2, "found": "image"},
//!       "max": {"at_um": 1000.1, "found": "image"},
//!       "travel_um": 2000.3, "travel_steps": 6401, "middle_um": -0.05,
//!       "check_um": 43.2, "um_per_px": 0.24,
//!       "focus": {"at_min_um": -3.1, "at_max_um": 2.9}
//!     },
//!     "y": {"min": {"at_um": -25000.0, "found": "bound"}, …},
//!     "recentred": "2026-12-28T21:09:12Z"
//!   },
//!   "backlash": {
//!     "setup": {…}, "made": "…",
//!     "x": {"um": 5.0, "steps": 16, "turns_um": [5.1, 4.9, 5.0, 5.2], "move_um": 28.8},
//!     "y": {…}
//!   },
//!   "z_direction": {"made": "…", "seen": "down", "was_inverted": false, "inverted": true}
//! }
//! ```
//!
//! ```
//! use tetera_calibration::stage::{
//!     AxisFraming, Framing, Lengths, StageCalibration, StageId, ZDirection, Seen,
//! };
//! use tetera_core::UtcTime;
//! use tetera_hal::Span;
//! use tetera_ui_api::MemorySettings;
//!
//! let stage = StageId {
//!     model: "Example stage".into(),
//!     step_um: 0.3125,
//!     travel_um: Lengths { x: 100_000.0, y: 75_000.0, z: 10_000.0 },
//! };
//! let store = MemorySettings::new();
//! assert_eq!(StageCalibration::load(&store, &stage)?, None);
//! let mut record = StageCalibration::load_or_new(&store, &stage)?;
//! record.z_direction = Some(ZDirection::new(UtcTime::UNIX_EPOCH, Seen::Down, false));
//! record.save(&store)?;
//! let kept = StageCalibration::load(&store, &stage)?.expect("kept");
//! assert!(kept.z_direction.unwrap().inverted);
//!
//! // Another stage's is stale.
//! let other = StageId { model: "Another".into(), ..stage.clone() };
//! assert_eq!(StageCalibration::load(&store, &other)?, None);
//!
//! // 1,000 µm, counted from the travel's middle, is 51,000 µm counted from its low end.
//! let then = AxisFraming { travel: Span { min: -50_000.0, max: 50_000.0 }, inverted: false };
//! let now = AxisFraming { travel: Span { min: 0.0, max: 100_000.0 }, inverted: false };
//! assert_eq!(then.to(&now, 1_000.0), 51_000.0);
//! # let _ = Framing { x: then, y: then, z: then };
//! # Ok::<(), tetera_core::Error>(())
//! ```

mod backlash;
mod framing;
mod range;
mod z;

#[cfg(test)]
mod tests;

pub use backlash::{AxisBacklash, MeasuredBacklash};
pub use framing::{AxisFraming, Framing, Inverted, STAGE_OWNER, inverted};
pub use range::{AxisRange, End, Focus, Found, Range};
pub use z::{Seen, ZDirection};

use crate::Record;
use serde::{Deserialize, Serialize};
use tetera_core::Result;
use tetera_hal::{Axis, StageCapabilities};
use tetera_ui_api::SettingsStore;

/// The stage's calibration, each part as its workflow's last run that succeeded left it.
/// Kept as `calibration.stage`, version 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StageCalibration {
    /// The stage it was measured on.
    pub stage: StageId,
    /// Its range of motion along x and y, by `range_of_motion`, and when `recentre` moved
    /// the stage to its middle.
    pub range: Option<Range>,
    /// Its backlash along x and y, by `backlash`.
    pub backlash: Option<MeasuredBacklash>,
    /// Its z direction, as the user saw it, by `z_direction`.
    pub z_direction: Option<ZDirection>,
}

impl Record for StageCalibration {
    const OWNER: &'static str = "calibration.stage";
    const VERSION: u32 = 1;
}

impl StageCalibration {
    /// A record of `stage` with nothing measured yet.
    pub fn new(stage: StageId) -> StageCalibration {
        StageCalibration {
            stage,
            range: None,
            backlash: None,
            z_direction: None,
        }
    }

    /// The record kept in `store`, if it was measured on `stage`: none if none is kept, if
    /// the one kept doesn't read, or if it was measured on another stage, which the log says.
    pub fn load(store: &dyn SettingsStore, stage: &StageId) -> Result<Option<StageCalibration>> {
        let Some(kept) = crate::load::<StageCalibration>(store)? else {
            return Ok(None);
        };
        if !kept.stage.is_same(stage) {
            tracing::warn!(
                kept = ?kept.stage,
                now = ?stage,
                "the stage's calibration is taken as missing: it was measured on another stage"
            );
            return Ok(None);
        }
        Ok(Some(kept))
    }

    /// The record kept in `store` for `stage`, or one with nothing measured yet: what a
    /// workflow replaces its own part of.
    pub fn load_or_new(store: &dyn SettingsStore, stage: &StageId) -> Result<StageCalibration> {
        Ok(Self::load(store, stage)?.unwrap_or_else(|| StageCalibration::new(stage.clone())))
    }

    /// Keeps it in `store`, whole, in place of what was.
    pub fn save(&self, store: &dyn SettingsStore) -> Result<()> {
        crate::save(store, self)
    }
}

/// The stage a record was measured on: one measured on another is stale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StageId {
    /// Its maker and model, as its capabilities give them.
    pub model: String,
    /// Its step, µm: its capabilities' resolution.
    pub step_um: f64,
    /// Each axis's length of travel, µm, which doesn't change with the frame.
    pub travel_um: Lengths,
}

impl StageId {
    /// The stage whose capabilities are `caps`: its model, its step and each axis's length of
    /// travel, 0 along an axis it doesn't have.
    pub fn of(caps: &StageCapabilities) -> StageId {
        let length = |axis: Axis| caps.axis(axis).map_or(0.0, |a| a.travel.max - a.travel.min);
        StageId {
            model: caps.model.clone(),
            step_um: caps.resolution.0,
            travel_um: Lengths {
                x: length(Axis::X),
                y: length(Axis::Y),
                z: length(Axis::Z),
            },
        }
    }

    /// Whether `now` is the same stage: of the same model, its step the same, and each axis
    /// travelling as far, to within half a step, as a travel moved into a frame is rounded.
    pub fn is_same(&self, now: &StageId) -> bool {
        let step = self.step_um.abs().max(now.step_um.abs());
        let near = (step / 2.0).max(1e-9);
        let lengths = [
            (self.travel_um.x, now.travel_um.x),
            (self.travel_um.y, now.travel_um.y),
            (self.travel_um.z, now.travel_um.z),
        ];
        self.model == now.model
            && (self.step_um - now.step_um).abs() <= 1e-9 * step
            && lengths.iter().all(|(a, b)| (a - b).abs() <= near)
    }
}

/// A length along each axis, µm.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Lengths {
    /// Along x.
    pub x: f64,
    /// Along y.
    pub y: f64,
    /// Along z.
    pub z: f64,
}
