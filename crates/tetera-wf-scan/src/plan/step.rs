//! The step between neighbouring fields: the field of view less the overlap, through the
//! camera–stage mapping's matrix, along the image's own axes.

use super::said_at;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::core::{Error, PointUm, Result, VectorUm};

/// The shortest step between fields, µm: a nanometre. A shorter one is a step of zero, which
/// would visit one place for ever.
pub const LEAST_STEP_UM: f64 = 0.001;

/// The sine of the least angle between the steps across and down: a degree. Closer than that,
/// the mapping can't be a camera's, whose axes are square to within its skew.
const LEAST_SINE: f64 = 0.017_452_406_437_283_51;

/// What a frame sees, for the step between fields: the frames' size, and the camera–stage
/// mapping's matrix for frames of that size, as the scan reads them from the mapping (P3.02,
/// ADR-0041).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct View {
    /// The frames' width, pixels.
    pub width: u32,
    /// The frames' height, pixels.
    pub height: u32,
    /// The mapping's matrix for these frames, by rows: the stage's move, µm, that moves the
    /// image's content one pixel right, its first column, and one pixel down, its second, as
    /// `tetera_calibration::mapping::Mapping::image_to_stage_matrix` gives it.
    pub image_to_stage: [[f64; 2]; 2],
}

/// The step between neighbouring fields, on the stage: to the next column, across the image,
/// and to the next row, down it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Step {
    /// The stage's move, µm, from a field to the one beside it on its right in the image.
    pub across: VectorUm,
    /// The stage's move, µm, from a field to the one below it in the image.
    pub down: VectorUm,
}

impl Step {
    /// The step between fields of `view` that overlap by `overlap`, a share of their width
    /// across and of their height down, from 0 to less than 1. The next column is the field
    /// whose middle was (1 − `overlap`) of the width right of this one's: the stage moves so
    /// that the image moves left by that much. So the grid runs right and down in the image,
    /// however the camera is turned or mirrored on its mount, and each step is along the
    /// image's own axes. Refused, saying why: a bad overlap, a step of zero, or steps all but
    /// parallel.
    pub fn new(view: &View, overlap: f64) -> Result<Step> {
        if !(overlap.is_finite() && (0.0..1.0).contains(&overlap)) {
            return Err(Error::invalid_argument(format!(
                "an overlap of {overlap}: it is from 0 to less than 1"
            )));
        }
        if view.width == 0 || view.height == 0 {
            return Err(Error::invalid_argument(format!(
                "frames of {} by {} pixels: the step between them would be zero",
                view.width, view.height
            )));
        }
        let m = view.image_to_stage;
        if !m.iter().flatten().all(|v| v.is_finite()) {
            return Err(Error::invalid_argument(format!(
                "the camera–stage mapping's matrix, {m:?}: its numbers are numbers"
            )));
        }
        let share = 1.0 - overlap;
        let (w, h) = (
            f64::from(view.width) * share,
            f64::from(view.height) * share,
        );
        // The image moves by (−w, 0) for the next column and by (0, −h) for the next row.
        let across = VectorUm::new(-w * m[0][0], -w * m[1][0]);
        let down = VectorUm::new(-h * m[0][1], -h * m[1][1]);
        Step::from_vectors(across, down)
    }

    /// The step `across` and `down`, µm, each checked: at least [`LEAST_STEP_UM`] long, and
    /// not within a degree of parallel.
    pub fn from_vectors(across: VectorUm, down: VectorUm) -> Result<Step> {
        for (name, v) in [("across", across), ("down", down)] {
            let length = v.length();
            if !(length.is_finite() && length >= LEAST_STEP_UM) {
                return Err(Error::invalid_argument(format!(
                    "the step {name}, {}: zero, as it is shorter than {LEAST_STEP_UM} µm",
                    said_at(PointUm::ORIGIN + v)
                )));
            }
        }
        let sine =
            (across.x * down.y - across.y * down.x).abs() / (across.length() * down.length());
        if sine < LEAST_SINE {
            return Err(Error::invalid_argument(format!(
                "the steps across, {}, and down, {}: within a degree of parallel, which no camera's \
                 mapping is",
                said_at(PointUm::ORIGIN + across),
                said_at(PointUm::ORIGIN + down)
            )));
        }
        Ok(Step { across, down })
    }

    /// The same step with both its moves the shorter's length, each in its own direction:
    /// the histo scan's equal steps.
    pub fn equal(self) -> Step {
        let shorter = self.across.length().min(self.down.length());
        Step {
            across: self.across * (shorter / self.across.length()),
            down: self.down * (shorter / self.down.length()),
        }
    }

    /// The stage's move, µm, to the place `across` steps across and `down` steps down.
    pub fn of(&self, across: f64, down: f64) -> VectorUm {
        self.across * across + self.down * down
    }
}
