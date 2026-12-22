//! The capture workflow, registered through `tetera-ext-api` (plan §4.2): a full-resolution
//! raw frame into a dataset, with its record, a preview JPEG and a thumbnail, to the Gallery
//! or as a download; a burst of frames; and their card types.
//!
//! P1.00 made this skeleton, with its entry point; P1.24 fills it.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers what this crate provides, as the server installs it: as the extension
/// `tetera.wf-capture` (ADR-0015). Nothing yet; P1.24 registers the workflow `capture` and
/// its card types.
pub fn register(r: &mut Registrar) -> Result<()> {
    let _ = r;
    Ok(())
}
