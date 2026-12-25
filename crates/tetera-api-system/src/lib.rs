//! The system Things: `system`, the host, its version and its hardware; `status`, each
//! device's health, the jobs running and who holds the lock; `settings`, kept per owner;
//! and `logs`, the server's log, in pages. The `extensions` Thing, P1.18's here in M1, is
//! `tetera-api-ext`'s from M2's kickoff; P2.16 adds `power` ([`PowerSettings`]).
//!
//! The server calls three entry points (ADR-0015):
//!
//! - [`settings`], the settings store, which the server opens before it makes the devices,
//!   as their settings are kept in it: a file for each owner, under the data root
//!   ([`FileSettings`]);
//! - [`Logs`], which the server makes before logging starts, so that its layer sees every
//!   record, and gives the host among its services: the ring of the newest records, and the
//!   file the server writes;
//! - [`things`], the Things, and the route the log's files are downloaded from,
//!   `logs/files/{name}`.
//!
//! Each Thing's module says what it serves, and where it came from: Tetera's `tetera-api`
//! and `tetera-log`, and microscope's `system` Thing and log endpoints.

mod layer;
mod logs;
mod power;
pub mod ring;
mod settings;
mod status;
mod store;
mod system;

pub use layer::{FOLLOW_BUFFER, Logs};
pub use logs::{FILES, LogFile, Run, previous};
pub use power::PowerSettings;
pub use settings::{APP, Changed, Set, Whose, Write, is_apps};
pub use status::{DeviceHealth, JobSummary, Level, Status};
pub use store::FileSettings;
pub use system::{ComputeBackend, Gpu, Listening, Machine, Windows};

use std::path::Path;
use std::sync::Arc;
use tetera_api_core::{Host, ThingSet, names};
use tetera_core::Result;
use tetera_ui_api::SettingsStore;

/// The instrument's settings store, kept per owner in `folder`, the data root's
/// `settings`: a file for each, `<owner>.json`, made if there is none.
/// [`ErrorKind::Internal`](tetera_core::ErrorKind) if the folder can't be made or read.
pub fn settings(folder: &Path) -> Result<Arc<dyn SettingsStore>> {
    Ok(Arc::new(FileSettings::open(folder)?))
}

/// The Things this crate serves for `host`: `system`, `status`, `settings` and `logs`,
/// and the route the log's files are downloaded from.
///
/// The `logs` Thing serves the [`Logs`] among the host's services, and an empty log if
/// there is none; the `system` Thing shows the [`Machine`] among them, if there is one, and
/// reads this one's from Windows if not.
pub fn things(host: &Host) -> ThingSet {
    let logs = (host.services().get::<Logs>()).map_or_else(Logs::default, |logs| (*logs).clone());
    ThingSet::new()
        .thing(names::SYSTEM, system::SystemThing::new(host))
        .thing(names::STATUS, status::StatusThing::new(host))
        .thing(names::SETTINGS, settings::SettingsThing::new(host))
        .thing(names::LOGS, logs::LogsThing::new(logs.clone()))
        .routes(logs::routes(logs))
}

#[cfg(test)]
pub(crate) mod tests {
    //! What the unit tests share: a folder of a test's own.
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A folder of the test's own, under the system's temporary folder, removed when it
    /// drops.
    pub(crate) struct Scratch(PathBuf);

    impl Scratch {
        pub(crate) fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("tetera-api-system-unit-{}-{n}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("a scratch folder");
            Self(dir)
        }

        pub(crate) fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
