//! The system Things: `system`, the host, its version and its hardware; `status`, each
//! device's health, the jobs running and who holds the lock; `settings`, kept per owner;
//! `logs`, the server's log, in pages; and `extensions`, what each registry holds.
//!
//! P1.00 made this skeleton, with the entry points the server calls (ADR-0015):
//!
//! - [`settings`], the settings store, which the server opens before it makes the devices,
//!   as their settings are kept in it;
//! - [`Logs`], which the server makes before logging starts, so that its layer sees every
//!   record, and gives the host among its services;
//! - [`things`], the Things.
//!
//! P1.18 fills them, and keeps their signatures, as the server calls them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use tetera_api_core::{Host, ThingSet};
use tetera_core::Result;
use tetera_ui_api::{MemorySettings, SettingsStore};
use tracing_subscriber::{Layer, Registry};

/// The instrument's settings store, kept per owner in `folder`, the data root's
/// `settings`. Until P1.18 keeps them in files there, in memory: they are forgotten when
/// the server stops.
pub fn settings(folder: &Path) -> Result<Arc<dyn SettingsStore>> {
    let _ = folder;
    Ok(Arc::new(MemorySettings::new()))
}

/// The server's log, as the `logs` Thing reads it: the file the server writes, and, once
/// P1.18 fills it, a ring of the newest records, which its [`layer`](Logs::layer) fills.
#[derive(Debug, Clone, Default)]
pub struct Logs {
    file: Option<PathBuf>,
}

impl Logs {
    /// The log of a server that writes its records to `file`, if it writes them to one.
    pub fn new(file: Option<PathBuf>) -> Self {
        Self { file }
    }

    /// The file the server writes its records to, if it writes them to one.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// The layer that keeps the records for the `logs` Thing, for the server to add to its
    /// subscriber: none until P1.18 fills it.
    pub fn layer(&self) -> Option<Box<dyn Layer<Registry> + Send + Sync>> {
        None
    }
}

/// The Things this crate serves for `host`: once P1.18 fills it, `system`, `status`,
/// `settings`, `logs` and `extensions`. None yet.
pub fn things(host: &Host) -> ThingSet {
    let _ = host;
    ThingSet::new()
}
