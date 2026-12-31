//! The workflow `stitch` (P4.04, ADR-0052, docs/phases/m4.md): a scan stitched into a dataset
//! of its own, whose source is the scan, holding the mosaic's deep-zoom pyramid, an overview, a
//! thumbnail and the tables of tiles and pairs; and the card type that shows it in deep zoom.
//! A scan runs it by its ID once it ends, and its card's **Stitch** action runs it given the
//! dataset.
//!
//! A stub until P4.04: [`register`] registers nothing yet.

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_store::calibration::Calibrations;

/// Registers `stitch` and its card type, developing each tile through the set of
/// `calibrations` its scan names: nothing until P4.04.
pub fn register(_r: &mut Registrar, _calibrations: &Arc<Calibrations>) -> Result<()> {
    Ok(())
}
