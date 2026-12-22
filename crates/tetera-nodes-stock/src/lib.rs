//! The stock nodes, registered through `tetera-ext-api` (plan §4.2): raw to RGB, binning and
//! resizing to a viewport, the display transform, histograms and statistics, JPEG and crop,
//! on the CPU and the GPU; and the default preview recipe.
//!
//! P1.00 made this skeleton, with its entry point; P1.14 fills it.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers what this crate provides, as the server installs it: as the extension
/// `tetera.nodes-stock` (ADR-0015). Nothing yet; P1.14 registers the stock nodes.
pub fn register(r: &mut Registrar) -> Result<()> {
    let _ = r;
    Ok(())
}
