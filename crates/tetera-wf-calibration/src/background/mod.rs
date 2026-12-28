//! The background, `background_detection` (P3.04): the empty view's colour statistics, kept as
//! the record `calibration.background`, for M4's scans to tell a sample from glass. Empty until P3.04.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers this module's workflows: none until P3.04.
pub fn register(_r: &mut Registrar) -> Result<()> {
    Ok(())
}
