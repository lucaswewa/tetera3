//! The extensions' developer kit, L6 (P2.13): `tetera-kit new`, an extension in Rust or in
//! Python from a template; `pack`, its folder made into a `.tetx`, checked as the server checks
//! it; and `check`, a `.tetx` read as the server would read it. Its guide is
//! `docs/extensions/README.md`.
//!
//! - [`create`]: a new extension, in a group folder of a Tetera workspace's `extensions`:
//!   a Rust library with a node and a workflow, or a Python module with a node or with a
//!   workflow. Each sample in `extensions/samples` is one of them, as [`create`] makes it.
//! - [`pack`]: an extension's package. A Rust one's library is built first, and a Python
//!   one's lock checked against its `pyproject.toml`; the package is read back as the server
//!   reads one before it is written, so that one which wouldn't install isn't made.
//! - [`check`]: a package read as the server reads one it is given, by every guard of
//!   `tetera-ext-host` (ADR-0028): what it holds, or why the server would refuse it.
//!
//! It is a program of its own, `tetera-kit`, run in the workspace as
//! `cargo run -p tetera-kit -- <command>`:
//!
//! ```text
//! tetera-kit new rust org.example.mine --into extensions/mine
//! tetera-kit pack extensions/mine/ext-mine
//! tetera-kit check extensions/mine/ext-mine/dist/org.example.mine-0.1.0.tetx
//! ```
//!
//! Ported from Tetera's `tetera-kit`, less its install: the server takes a package by its
//! route, `POST /api/v1/extensions/packages`, and from the app's Settings (P2.14, P2.17).

pub mod check;
pub mod create;
pub mod pack;

pub use check::{Checked, check};
pub use create::{Template, create};
pub use pack::{Packed, Tools, pack};

use std::path::Path;

/// `what` failed at `path`: why.
fn at(what: &str, path: &Path, e: impl std::fmt::Display) -> String {
    format!("{what} {}: {e}", path.display())
}
