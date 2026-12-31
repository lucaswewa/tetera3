//! Slide scans (plan §4.2, docs/phases/m4.md): the workflows `snake_workflow`,
//! `raster_workflow`, `positions_workflow` and `histo_scan_workflow`, each served as a Thing of
//! its own, by its ID, in the scans' category, and the plans they follow.
//!
//! | Part | What | Whose |
//! |---|---|---|
//! | [`plan`] | Where a scan goes: a snake, a raster, a list of places, and the histo scan's spiral | P4.01 |
//! | The rest | The engine, the four workflows, each scan's dataset, its log and its card | P4.02 |
//!
//! Each scan is one dataset, named for the calibration set its frames are taken under, and is
//! stitched by the workflow `stitch` once it ends (docs/phases/m4.md, "How M4 keeps a scan").
//!
//! A skeleton until P4.02: [`register_with`] registers nothing yet. The server installs it as
//! the extension [`EXTENSION`], given the calibration sets (ADR-0015), so the workflows are
//! there once P4.02 fills it in, with no change to the server.

// Declared here by M4's kickoff, so that P4.01 owns only its own folder (plan §7.3).
pub mod plan;

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_store::calibration::Calibrations;

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.wf-scan";

/// What registers this crate's workflows, as the extension [`EXTENSION`], for
/// [`extension::from_fn`](tetera_ext_api::extension::from_fn): each scan names the set of
/// `calibrations` its frames are taken under. Nothing until P4.02.
pub fn register_with(
    calibrations: Arc<Calibrations>,
) -> impl Fn(&mut Registrar) -> Result<()> + Send + Sync {
    move |r: &mut Registrar| scans(r, &calibrations)
}

/// Registers the scans: P4.02's.
fn scans(_r: &mut Registrar, _calibrations: &Arc<Calibrations>) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::{Clock, ManualClock};
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::ui::MemorySettings;
    use tetera_ext_api::version;

    /// The workflows the crate may register: P4.02's, which may be there or not yet.
    const OURS: [&str; 4] = [
        "snake_workflow",
        "raster_workflow",
        "positions_workflow",
        "histo_scan_workflow",
    ];

    #[test]
    fn it_installs_as_an_extension_registering_only_the_scans_and_no_node() {
        let folder = std::env::temp_dir().join("tetera-wf-scan-unit-install");
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let sets = tetera_store::calibration::open(&folder, Arc::new(MemorySettings::new()), clock);
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, "tetera-wf-scan", version::version());
        let register = register_with(sets.unwrap());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        let ids = registrar.workflows().ids();
        assert!(ids.iter().all(|id| OURS.contains(id)), "{ids:?}");
        for (id, registered) in registrar.workflows().iter() {
            assert_eq!(registered.by, EXTENSION, "{id}");
        }
        assert!(registrar.nodes().is_empty());
    }
}
