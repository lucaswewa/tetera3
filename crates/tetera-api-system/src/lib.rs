//! The system Things: `system`, the host, its version and its hardware; `status`, each
//! device's health, the host's and the extensions', the jobs running and who holds the lock;
//! `settings`, kept per owner; `logs`, the server's log, in pages; and `power`, restarting
//! the service and rebooting or shutting down the PC (P2.16, ADR-0032). The `extensions`
//! Thing, P1.18's here in M1, is `tetera-api-ext`'s from M2's kickoff.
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
//! Windows is asked what Rust can't read without unsafe code through its own programs: `reg`,
//! by the `system` Thing; and `fsutil`, PowerShell, `nvidia-smi` and `sc`, through
//! [`Programs`], which the power actions act through too, with `shutdown` and PowerShell. A
//! test gives the host a [`FakePrograms`] in their place, which records each command and runs
//! none.
//!
//! Each Thing's module says what it serves, and where it came from: Tetera's `tetera-api`
//! and `tetera-log`, and microscope's `system` Thing and log endpoints.

pub mod health;
mod layer;
mod logs;
mod power;
mod programs;
pub mod ring;
mod settings;
mod status;
mod store;
mod system;

pub use layer::{FOLLOW_BUFFER, Logs};
pub use logs::{FILES, LogFile, Run, previous};
pub use power::{
    ActionInfo, Actions, Ask, CONFIRM_WITHIN, Confirm, Outcome, PENDING_AT_MOST, Power,
    PowerAction, PowerSettings, Request, SERVICE,
};
pub use programs::{
    Command, FakePrograms, Printed, Programs, Runner, WindowsPrograms, system_folder,
};
pub use settings::{APP, Changed, Set, Whose, Write, is_apps};
pub use status::{
    DeviceHealth, ExtensionsHealth, HostCheck, HostHealth, JobSummary, Level, Status,
};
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

/// The Things this crate serves for `host`: `system`, `status`, `settings`, `logs` and
/// `power`, and the route the log's files are downloaded from.
///
/// The `logs` Thing serves the [`Logs`] among the host's services, and an empty log if
/// there is none; the `system` Thing shows the [`Machine`] among them, if there is one, and
/// reads this one's from Windows if not. The `status` and `power` Things run the
/// [`Programs`] among them, a test's, and Windows' own if there are none; `power` takes the
/// [`PowerSettings`] among them, or their defaults, acting after 5 s. The `status` Thing
/// reads the host unless [`health::HOST_HEALTH`] is `0`, and says the extensions if P2.09's
/// `Extensions` is among them.
pub fn things(host: &Host) -> ThingSet {
    let logs = (host.services().get::<Logs>()).map_or_else(Logs::default, |logs| (*logs).clone());
    let programs =
        (host.services().get::<Programs>()).map_or_else(Programs::windows, |p| (*p).clone());
    let status = status::StatusThing::new(host, programs.clone(), health::reads_the_host());
    ThingSet::new()
        .thing(names::SYSTEM, system::SystemThing::new(host))
        .thing(names::STATUS, status)
        .thing(names::SETTINGS, settings::SettingsThing::new(host))
        .thing(names::LOGS, logs::LogsThing::new(logs.clone()))
        .thing(names::POWER, power::PowerThing::new(host, programs))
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
