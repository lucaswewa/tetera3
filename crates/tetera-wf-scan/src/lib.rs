//! Slide scans (plan §4.2, docs/phases/m4.md): the workflows `snake_workflow`,
//! `raster_workflow`, `positions_workflow` and `histo_scan_workflow`, each served as a Thing of
//! its own, by its ID, in the scans' category, and the plans they follow.
//!
//! | Part | What | Whose |
//! |---|---|---|
//! | [`plan`] | Where a scan goes: a snake, a raster, a list of places, and the histo scan's spiral | P4.01 |
//! | [`settings`] | Each workflow's settings: its plan's, and the scan's own | P4.02 |
//! | The engine | A scan's run: the moves, each site's work, its dataset, its log, its end, its stitching | P4.02 |
//! | [`record`] | What a scan gives back, and its record, `scan.json` | P4.02 |
//! | [`cards`] | How the Gallery shows a scan | P4.02 |
//!
//! Each scan is one dataset, begun with its first frame, its metadata naming the calibration
//! set its frames are taken under, with its log, `scan.log`, and its record, `scan.json`; and
//! it is stitched by the workflow `stitch`, by its ID, once it ends (docs/phases/m4.md, "How
//! M4 keeps a scan"; ADR-0051). P4.02's notes open with the behaviour, OpenFlexure's, in this
//! project's own words.
//!
//! The server installs it as the extension [`EXTENSION`], given the calibration sets
//! (ADR-0015).

// Declared here by M4's kickoff, so that P4.01 owns only its own folder (plan §7.3).
pub mod plan;

pub mod cards;
mod engine;
mod log;
pub mod record;
mod rig;
pub mod settings;
mod site;
mod workflows;
mod written;

pub use cards::STITCH;
pub use log::SCAN_LOG;
pub use record::SCAN_JSON;

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_store::calibration::Calibrations;
use workflows::{ScanWorkflow, Shape};

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.wf-scan";

/// The snake's workflow: a grid, each row the other way from the last.
pub const SNAKE: &str = "snake_workflow";

/// The raster's workflow: a grid, each row the same way.
pub const RASTER: &str = "raster_workflow";

/// The list of places' workflow.
pub const POSITIONS: &str = "positions_workflow";

/// The histo scan's workflow: a spiral over a tissue section, glass passed by.
pub const HISTO: &str = "histo_scan_workflow";

/// What registers this crate's workflows and their scans' card types, as the extension
/// [`EXTENSION`], for [`extension::from_fn`](tetera_ext_api::extension::from_fn): each scan
/// names the set of `calibrations` its frames are taken under.
pub fn register_with(
    calibrations: Arc<Calibrations>,
) -> impl Fn(&mut Registrar) -> Result<()> + Send + Sync {
    move |r: &mut Registrar| scans(r, &calibrations)
}

/// Registers the four scans and their card types.
fn scans(r: &mut Registrar, calibrations: &Arc<Calibrations>) -> Result<()> {
    for shape in Shape::ALL {
        r.workflow(Arc::new(ScanWorkflow::new(shape, calibrations.clone())?))?;
    }
    (cards::card_types().into_iter()).try_for_each(|card_type| r.card_type(card_type))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::{Clock, ManualClock};
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::ui::MemorySettings;
    use tetera_ext_api::version;
    use tetera_ext_api::workflow::Category;

    /// The workflows the crate registers.
    const OURS: [&str; 4] = [SNAKE, RASTER, POSITIONS, HISTO];

    #[test]
    fn it_installs_as_an_extension_registering_the_four_scans_their_cards_and_no_node() {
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
        let mut ids = registrar.workflows().ids();
        ids.sort_unstable();
        let mut ours = OURS.to_vec();
        ours.sort_unstable();
        assert_eq!(ids, ours);
        for (id, registered) in registrar.workflows().iter() {
            assert_eq!(registered.by, EXTENSION, "{id}");
            let descriptor = registered.item.descriptor();
            assert_eq!(descriptor.category, Category::Scan, "{id}");
        }
        let cards: Vec<&str> = (registrar.card_types().iter())
            .map(|(name, _)| name)
            .collect();
        for (_, name, _, _) in cards::CARDS {
            assert!(cards.contains(&name), "{name}: {cards:?}");
        }
        assert!(registrar.nodes().is_empty());
    }
}
