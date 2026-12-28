//! The calibrations' workflows (plan §4.2, ADR-0039): each served as a Thing of its own, by
//! its ID, and keeping what it finds as its record in the settings store.
//!
//! | Module | Its workflows | Its record | Whose |
//! |---|---|---|---|
//! | [`camera`] | `camera_calibration` | `calibration.camera` | P3.04 |
//! | [`background`] | `background_detection` | `calibration.background` | P3.04 |
//! | [`mapping`] | `camera_stage_mapping` | `calibration.camera_stage_mapping` | P3.02 |
//!
//! A skeleton until P3.04 and P3.02 (docs/phases/m3.md): [`register`] calls each module's,
//! which registers nothing yet. The server installs it as the extension [`EXTENSION`]
//! (ADR-0015), so each workflow is there once its phase fills its module in, with no change
//! to the server or to this file.

// Declared here by M3's kickoff, so that each phase owns only its own folder (plan §7.3).
pub mod background;
pub mod camera;
pub mod mapping;

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.wf-calibration";

/// Registers what this crate provides, as the server installs it, as the extension
/// [`EXTENSION`]: each module's workflows, in turn.
pub fn register(r: &mut Registrar) -> Result<()> {
    camera::register(r)?;
    background::register(r)?;
    mapping::register(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::version;

    #[test]
    fn it_installs_as_an_extension_registering_nothing_yet() {
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, "tetera-wf-calibration", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert!(registrar.workflows().is_empty());
        assert!(registrar.nodes().is_empty());
    }
}
