//! The calibrations' workflows (plan §4.2, ADR-0039): each served as a Thing of its own, by
//! its ID, and keeping what it finds as its record in the settings store.
//!
//! | Module | Its workflows | Its record | Whose |
//! |---|---|---|---|
//! | [`camera`] | `camera_calibration` | `calibration.camera` | P3.04 |
//! | [`background`] | `background_detection` | `calibration.background` | P3.04 |
//! | [`mapping`] | `camera_stage_mapping` | `calibration.camera_stage_mapping` | P3.02 |
//!
//! [`register`] calls each module's in turn (docs/phases/m3.md): P3.04's two are there, and
//! `camera_stage_mapping` once P3.02 fills its module in. The server installs it as the
//! extension [`EXTENSION`] (ADR-0015), so each workflow is there with no change to the
//! server.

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

    /// The workflows the crate may register, each its module's: P3.04's, and P3.02's
    /// `camera_stage_mapping`, which may be there or not yet.
    const OURS: [&str; 3] = [camera::ID, background::ID, "camera_stage_mapping"];

    #[test]
    fn it_installs_as_an_extension_registering_the_calibrations_and_no_node() {
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, "tetera-wf-calibration", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        let ids = registrar.workflows().ids();
        assert!(ids.iter().all(|id| OURS.contains(id)), "{ids:?}");
        for id in [camera::ID, background::ID] {
            assert!(ids.contains(&id), "`{id}` isn't registered: {ids:?}");
        }
        for (id, registered) in registrar.workflows().iter() {
            assert_eq!(registered.by, EXTENSION, "{id}");
        }
        assert!(registrar.nodes().is_empty());
    }
}
