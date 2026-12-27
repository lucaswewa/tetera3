//! Basler's cameras through pylon, L2 (plan §4.3, P2.04, ADR-0025): `PylonC_v10.dll`,
//! loaded at run time by `tetera-genicam`'s loader, behind its [`GenicamSdk`], on pylon's
//! camera emulator first (Q11, [docs/hardware/basler.md](../../../docs/hardware/basler.md)).
//!
//! - [`Pylon`]: pylon's C library, found where P0.05 says, loaded once in this process, its
//!   version, and whether its emulator is on: it makes as many cameras as `PYLON_CAMEMU`
//!   says, read as pylon starts, so the variable is set before the process starts.
//! - [`PylonSdk`]: pylon started, as the core's [`GenicamSdk`]: its cameras listed, one
//!   opened by its serial number, each held once in this process, as a second open breaks
//!   the first's grab; pylon's removal callback, said to the core; and the emulator's
//!   faults on request ([`Fault`]).
//! - [`Pylons`]: the device provider [`KIND`], its settings ([`PylonSettings`]: which
//!   camera, by its serial number or the first, of which device class) and their panel.
//!
//! Its unsafe code is the calls to pylon's C API, each with its `// SAFETY:` comment. The
//! core, [`GenicamCamera`](tetera_genicam::GenicamCamera), maps GenICam's features to the
//! HAL, watches the stream, and opens the camera again once it answers.
//!
//! ```no_run
//! use tetera_genicam::GenicamSdk;
//! use tetera_pylon::PylonSdk;
//!
//! // With `PYLON_CAMEMU` set, its emulated cameras alone.
//! let sdk = PylonSdk::emulated().unwrap();
//! for camera in sdk.cameras().unwrap() {
//!     println!("{} {}", camera.serial, camera.maker_and_model());
//! }
//! ```

mod device;
mod grab;
mod load;
mod provider;
mod pylon;
mod sdk;

pub use load::file_version;
pub use provider::{CLASSES, KIND, PylonSettings, PylonSource, Pylons, VERSION};
pub use pylon::{CAMEMU, EMULATOR_CLASS, Pylon};
pub use sdk::{Fault, PylonSdk};

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers what this crate provides, as the server installs it, as the extension
/// `tetera.pylon` (ADR-0015): the device provider [`KIND`]. pylon isn't loaded until a
/// camera is opened, so a server without pylon starts, and says so only if its
/// configuration names a Basler camera.
pub fn register(r: &mut Registrar) -> Result<()> {
    r.device(Arc::new(Pylons::new()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::version;

    #[test]
    fn it_installs_as_an_extension() {
        let mut registrar = Registrar::new();
        let about = About::new("tetera.pylon", "tetera-pylon", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert!(tetera_ext_api::devices::check_kind(KIND).is_ok());
        assert!(registrar.devices().get(KIND).is_some());
    }
}
