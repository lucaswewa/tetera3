//! The job service (ADR-0012): `tetera-job-api`'s [`JobService`] and its instrument lock,
//! each job on a thread of its own, its history in SQLite under the data root.
//!
//! - **[`Jobs`]** runs each job on a thread of its own. An exclusive job is queued until it
//!   holds the instrument lock, a [`FairLock`](tetera_job_api::FairLock) on the service's
//!   clock, listed among its waiters meanwhile; an opt-out job runs at once. Every change to
//!   a job is told to every subscriber, in the order of its life.
//! - **Cancelling** a queued job ends it at once, never run, even while it waits for the
//!   lock; a running one is asked to stop, and ends when its work next checks.
//! - **The history** keeps each job as it last stood, in `history.db` in the service's
//!   folder, across restarts. A job is written when it is queued, starts, is asked to stop,
//!   makes a dataset or an artifact, and ends.
//!   - When the service opens, a job the last service left queued or running is marked
//!     failed, saying it was interrupted.
//!   - A job that ended longer ago than [`Options::keep`], 30 days unless set, is pruned.
//!   - Its file is opened through `\\?\`, so a folder past 260 characters works whether or
//!     not Windows' long paths are on.
//! - **One service has a folder at a time:** a second is refused as busy, so that it can't
//!   mark the first's running jobs as interrupted.
//!
//! The server opens it with [`open`], in the data root's `jobs` (ADR-0015). Ported from
//! Tetera's `tetera-jobs` at `407aeb6`: its hardware queue and compute pool became the
//! instrument lock (ADR-0012).

mod folder;
mod history;
mod service;

pub use service::{Jobs, KEEP, Options};

use std::path::Path;
use std::sync::Arc;
use tetera_core::{Clock, Result};
use tetera_job_api::JobService;

/// The instrument's job service, its history kept in the folder `root`, its time from
/// `clock`, with the [default options](Options::default): the assembly's entry point
/// (ADR-0015), called once, at start, with the data root's `jobs`.
///
/// Refused as busy while another service has the folder open. A job the last service left
/// queued or running is marked failed, saying it was interrupted.
pub fn open(root: &Path, clock: Arc<dyn Clock>) -> Result<Arc<dyn JobService>> {
    Ok(Arc::new(Jobs::open(root, clock, Options::default())?))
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
            let name = format!("tetera-jobs-unit-{}-{n}", std::process::id());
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
