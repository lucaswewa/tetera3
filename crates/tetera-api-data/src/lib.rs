//! The gallery and dataset Things: the datasets in the host's store, their records and
//! thumbnails, and their cards.
//!
//! P1.00 made this skeleton, with its entry point, [`things`] (ADR-0015); P1.19 fills it.

use tetera_api_core::{Host, ThingSet};

/// The Things this crate serves for `host`: once P1.19 fills it, the gallery and the
/// datasets. None yet.
pub fn things(host: &Host) -> ThingSet {
    let _ = host;
    ThingSet::new()
}
