//! The stage measured by the image (plan §4.2, P3.05): the workflows `range_of_motion`,
//! `recentre`, `backlash` and `z_direction`, each served as a Thing of its own, by its ID, and
//! keeping what they find as the record `calibration.stage` (ADR-0039).
//!
//! A skeleton until P3.05 (docs/phases/m3.md): [`register`] registers nothing yet. The server
//! installs it as the extension [`EXTENSION`] (ADR-0015), so the workflows are there once P3.05
//! fills it in, with no change to the server.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.wf-stage";

/// Registers what this crate provides, as the server installs it, as the extension
/// [`EXTENSION`]: nothing until P3.05, then its workflows.
pub fn register(_r: &mut Registrar) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::version;

    #[test]
    fn it_installs_as_an_extension_registering_nothing_yet() {
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, "tetera-wf-stage", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert!(registrar.workflows().is_empty());
        assert!(registrar.nodes().is_empty());
    }
}
