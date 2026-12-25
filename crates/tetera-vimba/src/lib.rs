//! Allied Vision's cameras through Vimba X, L2 (plan §4.3, P2.05): `VmbC.dll`, loaded at run
//! time, behind `tetera-genicam`'s SDK trait, on Vimba X's camera simulator first (Q11,
//! [docs/hardware/allied-vision.md](../../../docs/hardware/allied-vision.md)).
//!
//! A skeleton until P2.05 (docs/phases/m2.md): [`register`] registers nothing yet. The server
//! installs it as the extension `tetera.vimba` (ADR-0015), so the device provider `vimba` is
//! there once P2.05 fills it in, with no change to the server.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The device kind this crate provides, as a configuration's `[devices]` names it.
pub const KIND: &str = "vimba";

/// Registers what this crate provides, as the server installs it, as the extension
/// `tetera.vimba`: nothing until P2.05, then the device provider [`KIND`].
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
        let about = About::new("tetera.vimba", "tetera-vimba", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert!(tetera_ext_api::devices::check_kind(KIND).is_ok());
    }
}
