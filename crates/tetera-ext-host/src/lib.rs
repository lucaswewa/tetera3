//! Packages, L3 (plan §4.2, P2.09, ADR-0028): a `.tetx`, a ZIP that a stranger made, read and
//! checked under guards before a byte of it is written; installed in the data root's
//! `extensions` folder, each change done at the next start; and at each start, every package
//! installed loaded into the registrar as an extension, after the extensions built into the
//! server: a Rust library through `tetera-ext-abi`, a Python module through
//! `tetera-ext-python`. One that is refused or fails is kept with why, and the server starts
//! all the same.
//!
//! - [`package`]: a `.tetx` read and checked, every guard Windows' as well as the ZIP's, so
//!   that a hostile one is refused before a byte of it is written anywhere; its SHA-256.
//! - [`manifest`]: `manifest.toml`, its `[extension]` table `tetera-ext-api`'s `Manifest`,
//!   unchanged, and the host's own tables for its code beside it: `[rust]` or `[python]`.
//! - [`installed`]: the packages installed, each change done at the next start, the load
//!   plan each start makes, and what came of each package it loaded.
//! - [`refusal`]: why a package is refused, and by which guard.
//! - [`writer`]: a `.tetx` written, for the tests, the kit and the app's seeding binary.

pub mod installed;
mod loading;
pub mod manifest;
mod names;
pub mod package;
mod platform;
pub mod refusal;
pub mod writer;

pub use installed::{Extensions, Install, Outcome, Pending, Plan, Planned, Side, State};
pub use manifest::{Code, Kind, Manifest};
pub use package::{Entry, Limits, Package};
pub use refusal::{Guard, Refusal};
pub use writer::Writer;

use serde::Deserialize;
use std::path::Path;
use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_ext_python::Python;

/// The server's configuration's `[extensions]` table: empty, as nothing about packages is
/// the operator's to choose yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {}

/// Loads the packages installed in `folder`, the data root's `extensions`, as `settings`
/// say, into `registrar`, after the extensions built into the server and before the
/// pipeline's engine takes the nodes: a Rust library through `tetera_ext_abi::load`, a
/// Python module through `python`. First the start's changes are done ([`Extensions::open`]):
/// the removals asked, what a failure left cleared, and each manifest read again. What came
/// of each package, loaded, refused or failed, is what it returns; a package that can't be
/// loaded never stops the server. An error only if `folder` can't be made or read.
pub fn load(
    settings: &Settings,
    folder: &Path,
    python: &Python,
    registrar: &mut Registrar,
) -> Result<Arc<Extensions>> {
    let Settings {} = settings;
    let mut extensions = Extensions::open(folder)?;
    extensions.load_with(registrar, &loading::Loaders { python });
    Ok(Arc::new(extensions))
}

#[cfg(test)]
mod tests;
