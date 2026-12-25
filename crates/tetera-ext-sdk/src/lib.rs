//! What a Rust extension built as a library uses, L3 (P2.10, ADR-0029): `export!`, which
//! makes the library's one symbol from the extension's `register`, so that the same code
//! runs built into the server or loaded from a DLL, and an extension's crate has no unsafe
//! code of its own. The unsafe code on both sides of the C boundary is `tetera-ext-abi`'s.
//!
//! A skeleton until P2.10 (docs/phases/m2.md). An extension depends on `tetera-ext-api`, and
//! on this crate too if it is built as a library the server loads (`xtask`'s layer check).
