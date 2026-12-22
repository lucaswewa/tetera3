//! The media Things: the preview's MJPEG stream, and its frames as JPEG, from the
//! acquisition the host holds among its services.
//!
//! P1.00 made this skeleton, with its entry point, [`things`] (ADR-0015); P1.23 fills it.

use tetera_api_core::{Host, ThingSet};

/// The Things this crate serves for `host`: once P1.23 fills it, the stream and the
/// frames, if the host has a camera. None yet.
pub fn things(host: &Host) -> ThingSet {
    let _ = host;
    ThingSet::new()
}
