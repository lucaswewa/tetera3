//! A fixture for the loader's tests (P2.10): an extension whose `register` panics as the
//! server asks what its library gives. The registrar in its library catches the panic, and
//! the server refuses the extension, with its message, and goes on.

use tetera_ext_api::prelude::*;

/// Registers nothing: it panics.
pub fn register(_: &mut Registrar) -> Result<()> {
    panic!("a fixture's register panics")
}

tetera_ext_sdk::export!(
    About::new("org.example.panics", "Panics", Version::new(0, 1, 0)),
    register
);
