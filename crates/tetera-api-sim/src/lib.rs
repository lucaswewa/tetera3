//! The simulation Thing: what the simulated camera shows, and how the simulated stage
//! behaves, changed as the instrument runs.
//!
//! P1.00 made this skeleton, with its entry point, [`things`] (ADR-0015); P1.25 fills it.

use tetera_api_core::{Host, ThingSet};

/// The Things this crate serves for `host`: once P1.25 fills it, `simulation`, if the
/// host's devices are simulated. None yet.
pub fn things(host: &Host) -> ThingSet {
    let _ = host;
    ThingSet::new()
}
