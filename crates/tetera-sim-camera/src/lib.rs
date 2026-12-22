//! The simulated camera (plan §4.3): a [`Camera`](tetera_ext_api::hal::camera::Camera) that
//! draws the specimen under the stage, through the objective's optics, the light and a Bayer
//! sensor with its noise, its frames paced on the clock, with faults on demand.
//!
//! P1.00 made this skeleton, with its entry point and the [`gpu`] module; P1.13 fills it on
//! the CPU, with the device provider `sim-camera`, and P1.22 fills [`gpu`].

pub mod gpu;

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers what this crate provides, as the server installs it: as the extension
/// `tetera.sim-camera` (ADR-0015). Nothing yet; P1.13 registers the device `sim-camera`.
pub fn register(r: &mut Registrar) -> Result<()> {
    let _ = r;
    Ok(())
}
