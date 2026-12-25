//! What a Rust extension built as a library uses, L3 (P2.10, ADR-0029): [`export!`], which
//! makes the library's one symbol from the extension's `register`, so that the same code
//! runs built into the server or loaded from a DLL, and an extension's crate has no unsafe
//! code of its own. The unsafe code on both sides of the C boundary is `tetera-ext-abi`'s,
//! whose macro this is.
//!
//! **An extension's library** is a crate under `extensions/<group>/ext-<name>`, built as a
//! `cdylib`, that depends on `tetera-ext-api` and on this crate alone, and takes the
//! workspace's lints, which forbid unsafe code:
//!
//! ```toml
//! [lib]
//! crate-type = ["cdylib"]
//!
//! [dependencies]
//! tetera-ext-api.workspace = true
//! tetera-ext-sdk.workspace = true
//!
//! [lints]
//! workspace = true
//! ```
//!
//! Its code registers what it provides, as an extension built into the server does, and
//! exports it once, with its ID and version as its package's manifest says them:
//!
//! ```ignore
//! use std::sync::Arc;
//! use tetera_ext_api::prelude::*;
//!
//! pub fn register(r: &mut Registrar) -> Result<()> {
//!     r.node(Arc::new(AddNode))
//! }
//!
//! tetera_ext_sdk::export!(
//!     About::new("org.example.numbers", "Numbers", Version::new(0, 1, 0)),
//!     register
//! );
//! ```
//!
//! Or, with an implementation of `tetera_ext_api::Extension` of its own, `Numbers`:
//! `tetera_ext_sdk::export!(Numbers);`.
//!
//! **What the server takes from a library,** so far: nodes, whose ports carry scalars and
//! tables, run on the CPU. A library that registers anything else is refused, naming it, as
//! is one built for another ABI, or built to abort on a panic. The server loads the library
//! once, and never unloads it. Each node's step is prepared and run across the boundary; a
//! failure keeps its kind, its message and the parameter it is about, and a panic is caught
//! there and said as the step's error.
//!
//! **Building it:** `cargo build -p ext-<name>` puts `ext_<name>.dll` in `target\debug`. The
//! gates build every member that is a `cdylib` before the tests, which load the fixtures'
//! libraries (`extensions/fixtures/`).

pub use tetera_ext_abi::export;

/// ABI 1, the C boundary, as `tetera-ext-abi` defines it: for reading, as an extension's
/// crate calls none of it.
pub use tetera_ext_abi::abi;

/// A table claiming another ABI, for the host's tests (`ext-fixture-abi2`). Not for
/// extensions.
#[doc(hidden)]
pub use tetera_ext_abi::__export_abi;

#[cfg(test)]
mod tests {
    use tetera_ext_api::prelude::*;

    fn register(_: &mut Registrar) -> Result<()> {
        Ok(())
    }

    // As an extension's crate exports itself: under the workspace's lints, which forbid
    // unsafe code, as this crate's are.
    crate::export!(
        About::new("org.example.sdk", "The SDK's test", Version::new(0, 1, 0)),
        register
    );

    #[test]
    fn export_builds_under_lints_that_forbid_unsafe_code_and_gives_a_table() {
        let table = tetera_extension();
        assert!(!table.is_null());
        assert_eq!(tetera_extension(), table, "the same table each time");
    }
}
