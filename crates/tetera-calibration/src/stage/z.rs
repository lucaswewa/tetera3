//! The z direction, as the user saw it.

use serde::{Deserialize, Serialize};
use tetera_core::UtcTime;

/// Which way the stage went along z when it was asked to move up, as the user saw it in the
/// wizard (P3.09), and what the `stage` owner's `axis_inverted.z` must be for a move up to go
/// up: for the app to set, with the user's word (ADR-0039, 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZDirection {
    /// When it was seen.
    pub made: UtcTime,
    /// Which way the stage went for a move up.
    pub seen: Seen,
    /// What `axis_inverted.z` was as the stage moved.
    pub was_inverted: bool,
    /// What it must be for a move up to go up.
    pub inverted: bool,
}

impl ZDirection {
    /// The stage seen going `seen` for a move up at `made`, while `axis_inverted.z` was
    /// `was_inverted`: a move up that went down turns z.
    pub fn new(made: UtcTime, seen: Seen, was_inverted: bool) -> ZDirection {
        ZDirection {
            made,
            seen,
            was_inverted,
            inverted: was_inverted != (seen == Seen::Down),
        }
    }

    /// Whether `axis_inverted.z` must change from what it was.
    pub fn must_change(&self) -> bool {
        self.inverted != self.was_inverted
    }
}

/// Which way the stage went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Seen {
    /// Up.
    Up,
    /// Down.
    Down,
}
