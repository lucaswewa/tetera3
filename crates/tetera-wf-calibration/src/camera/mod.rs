//! The camera's calibration, `camera_calibration` (P3.04): on an empty, lit view, its exposure
//! and gain set, then `white_balance`, `flat` and `background_detection` run by their IDs,
//! and the record `calibration.camera` kept. Empty until P3.04.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers this module's workflows: none until P3.04.
pub fn register(_r: &mut Registrar) -> Result<()> {
    Ok(())
}
