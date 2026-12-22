//! A range of values a setting takes, such as a camera's exposures, a stage's travel or a
//! light's levels.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A range of values a setting takes, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Span {
    /// The least.
    pub min: f64,
    /// The most.
    pub max: f64,
}

impl Span {
    /// Whether `v` is finite and within the span.
    pub fn holds(&self, v: f64) -> bool {
        v.is_finite() && self.min <= v && v <= self.max
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_holds_its_ends_and_what_lies_between_and_nothing_else() {
        let span = Span { min: 0.1, max: 5.0 };
        for v in [0.1, 1.0, 5.0] {
            assert!(span.holds(v), "{v}");
        }
        for v in [
            0.0,
            5.000_001,
            -1.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert!(!span.holds(v), "{v}");
        }
    }
}
