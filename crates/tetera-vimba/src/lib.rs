//! Allied Vision's cameras through Vimba X, L2 (plan §4.3, P2.05): `VmbC.dll`, loaded at run
//! time, behind `tetera-genicam`'s SDK trait (ADR-0025), on Vimba X's camera simulator first
//! (Q11, [docs/hardware/allied-vision.md](../../../docs/hardware/allied-vision.md)).
//!
//! - [`VimbaX`] finds and loads VmbC, and [`VimbaX::start`] starts it: one [`Session`] a
//!   process, shared by everything that uses it.
//! - [`Vimba`] is a session as the core's [`GenicamSdk`](tetera_genicam::GenicamSdk): its
//!   cameras listed, and each opened for full access, its features read and written by
//!   their GenICam names and its frames grabbed into buffers of its own ([`VimbaDevice`]),
//!   and its going, as VmbC's camera discovery event says it, told to the core.
//! - [`VimbaCameras`] is the device provider `vimba` ([`KIND`]): its settings, its panel,
//!   and its camera, a [`GenicamCamera`](tetera_genicam::GenicamCamera).
//! - [`simulator`] is Vimba X's Camera Simulator TL: whether VmbC loaded it, and a copy of
//!   it with cameras of one's own.
//!
//! Its unit tests run on a fake of VmbC over `tetera-genicam`'s fake camera, and never
//! load VmbC. Those on Vimba X's simulator run only with `TETERA_VIMBA=1`, and open only the
//! simulator's cameras.

mod api;
mod device;
#[cfg(test)]
mod fake;
mod grab;
mod load;
mod provider;
mod sdk;
pub mod simulator;
#[cfg(test)]
mod tests;
mod vimba;

pub use device::{NANOSECONDS, VimbaDevice};
pub use load::file_version;
pub use provider::{KIND, MAX_TEXT, VERSION, VimbaCameras, VimbaSettings};
pub use sdk::Vimba;
pub use vimba::{LibraryVersion, Session, Transport, VimbaX};

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers what this crate provides, as the server installs it, as the extension
/// `tetera.vimba`: the device provider [`KIND`], which loads Vimba X only as it makes a
/// camera.
pub fn register(r: &mut Registrar) -> Result<()> {
    r.device(Arc::new(VimbaCameras::new()?))
}
