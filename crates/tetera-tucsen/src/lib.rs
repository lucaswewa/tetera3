//! Tucsen's cameras, L2 (plan §4.3, P2.01, P2.02): TUCam's Windows SDK, loaded at run time, the
//! MIChrome 20 first. Both phases wait for the camera and for P0.04's measurements of it (the
//! owner's decision for M2).
//!
//! A skeleton until P2.01 (docs/phases/m2.md): [`register`] registers nothing yet. The server
//! installs it as the extension `tetera.tucsen` (ADR-0015), so the device provider `tucsen` is
//! there once P2.01 fills it in, with no change to the server.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The device kind this crate provides, as a configuration's `[devices]` names it.
pub const KIND: &str = "tucsen";

/// Registers what this crate provides, as the server installs it, as the extension
/// `tetera.tucsen`: nothing until P2.01, then the device provider [`KIND`].
pub fn register(_r: &mut Registrar) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::version;

    #[test]
    fn it_installs_as_an_extension() {
        let mut registrar = Registrar::new();
        let about = About::new("tetera.tucsen", "tetera-tucsen", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert!(tetera_ext_api::devices::check_kind(KIND).is_ok());
    }
}
