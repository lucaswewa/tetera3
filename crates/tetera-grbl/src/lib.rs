//! The grblHAL stage, L2 (plan §4.3, P2.06, P2.07): a controller over USB serial or TCP, its
//! protocol, and the HAL's `Stage` on it, on grblHAL's own simulator until the stage is
//! connected (Q2, R5).
//!
//! A skeleton until P2.07 (docs/phases/m2.md): [`register`] registers nothing yet. The server
//! installs it as the extension `tetera.grbl` (ADR-0015), so the device provider `grbl` is
//! there once P2.07 fills it in, with no change to the server.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The device kind this crate provides, as a configuration's `[devices]` names it.
pub const KIND: &str = "grbl";

/// Registers what this crate provides, as the server installs it, as the extension
/// `tetera.grbl`: nothing until P2.07, then the device provider [`KIND`].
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
        let about = About::new("tetera.grbl", "tetera-grbl", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert!(tetera_ext_api::devices::check_kind(KIND).is_ok());
    }
}
