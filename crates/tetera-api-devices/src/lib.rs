//! The device Things (plan §4.7): `camera`, `stage`, `illumination` and `objective`, each
//! over the device the host has in its role, with the panel its provider describes.
//!
//! P1.00 made this skeleton, with its entry point, [`things`] (ADR-0015); P1.17 fills it.

use tetera_api_core::{Host, ThingSet};

/// The Things this crate serves for `host`: once P1.17 fills it, one for each device the
/// host has, named for its role. None yet.
pub fn things(host: &Host) -> ThingSet {
    let _ = host;
    ThingSet::new()
}
