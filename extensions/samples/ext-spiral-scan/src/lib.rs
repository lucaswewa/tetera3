//! A sample extension: a workflow that moves the stage along a spiral and captures at each
//! point, written against `tetera-ext-api` alone, as anyone's extension would be (plan
//! §4.2). The server installs it with its `samples` feature on.
//!
//! P1.00 made this skeleton, with its entry point; P1.29 fills it. The layer check refuses
//! any dependency of a crate under `extensions/` but `tetera-ext-api` (ADR-0015).

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers what this extension provides, as the server installs it: as the extension
/// `org.tetera.samples.spiral-scan` (ADR-0015). Nothing yet; P1.29 registers the workflow.
pub fn register(r: &mut Registrar) -> Result<()> {
    let _ = r;
    Ok(())
}
