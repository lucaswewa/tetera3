//! The camera–stage mapping, `camera_stage_mapping` (P3.02): the stage moved along x and y,
//! each frame registered against the one before, the image-to-stage matrix fitted, and the
//! record `calibration.camera_stage_mapping` kept. Empty until P3.02.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers this module's workflows: none until P3.02.
pub fn register(_r: &mut Registrar) -> Result<()> {
    Ok(())
}
