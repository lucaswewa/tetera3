//! The simulated stage (plan §4.3): a [`Stage`](tetera_ext_api::hal::stage::Stage) whose
//! moves run on the clock, with homing, soft limits, backlash, a scale in steps per µm, and
//! faults on demand; and where it really is, beside where it reports.
//!
//! P1.00 made this skeleton, with its entry point; P1.01 fills it, with the device provider
//! `sim-stage`.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers what this crate provides, as the server installs it: as the extension
/// `tetera.sim-stage` (ADR-0015). Nothing yet; P1.01 registers the device `sim-stage`.
pub fn register(r: &mut Registrar) -> Result<()> {
    let _ = r;
    Ok(())
}
