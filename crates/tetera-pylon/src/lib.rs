//! Basler's cameras through pylon, L2 (plan §4.3, P2.04): `PylonC_v10.dll`, loaded at run time,
//! behind `tetera-genicam`'s SDK trait, on pylon's camera emulator first (Q11,
//! [docs/hardware/basler.md](../../../docs/hardware/basler.md)).
//!
//! A skeleton until P2.04 (docs/phases/m2.md): [`register`] registers nothing yet. The server
//! installs it as the extension `tetera.pylon` (ADR-0015), so the device provider `pylon` is
//! there once P2.04 fills it in, with no change to the server.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The device kind this crate provides, as a configuration's `[devices]` names it.
pub const KIND: &str = "pylon";

/// Registers what this crate provides, as the server installs it, as the extension
/// `tetera.pylon`: nothing until P2.04, then the device provider [`KIND`].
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
        let about = About::new("tetera.pylon", "tetera-pylon", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert!(tetera_ext_api::devices::check_kind(KIND).is_ok());
    }
}
