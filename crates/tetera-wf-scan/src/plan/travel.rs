//! The stage's travel, which every site of a plan is within.

use super::said;
use tetera_ext_api::core::{Error, PointUm, Result, Um};

/// The stage's travel along one axis, µm, in the stage's frame: from its least to its most,
/// both within.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    /// The least.
    pub min: Um,
    /// The most.
    pub max: Um,
}

impl Bounds {
    /// From `min` to `max`, both numbers, `min` no more than `max`.
    pub fn new(min: Um, max: Um) -> Result<Bounds> {
        if min.0.is_finite() && max.0.is_finite() && min <= max {
            return Ok(Bounds { min, max });
        }
        Err(Error::invalid_argument(format!(
            "a travel from {} to {} µm: from a number to one no less",
            min.0, max.0
        )))
    }

    /// Whether `v` is a number within it, its ends among it, as the stage checks a move.
    pub fn holds(&self, v: Um) -> bool {
        v.0.is_finite() && self.min <= v && v <= self.max
    }

    /// Why `v` is beyond it, naming the axis, if it is.
    fn beyond(&self, axis: &str, v: f64) -> Option<String> {
        (!self.holds(Um(v))).then(|| {
            format!(
                "{axis}, {} µm, is beyond the stage's travel, {} to {} µm",
                said(v),
                said(self.min.0),
                said(self.max.0)
            )
        })
    }
}

/// The stage's travel in its frame (P1.17), as the scan's stage gives it: every site a plan
/// gives is within it in x and y, and a place's own z in z.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Travel {
    /// Along x.
    pub x: Bounds,
    /// Along y.
    pub y: Bounds,
    /// Along z, the focus axis.
    pub z: Bounds,
}

impl Travel {
    /// Whether `at` is within it, in x and in y.
    pub fn holds(&self, at: PointUm) -> bool {
        self.x.holds(Um(at.x)) && self.y.holds(Um(at.y))
    }

    /// Why `at` is beyond it, in x or in y or both, if it is.
    pub fn beyond(&self, at: PointUm) -> Option<String> {
        let why: Vec<String> = [self.x.beyond("x", at.x), self.y.beyond("y", at.y)]
            .into_iter()
            .flatten()
            .collect();
        (!why.is_empty()).then(|| why.join(", and "))
    }

    /// Why `z` is beyond it, if it is.
    pub fn beyond_z(&self, z: Um) -> Option<String> {
        self.z.beyond("z", z.0)
    }
}
