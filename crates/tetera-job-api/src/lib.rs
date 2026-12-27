//! How long-running work is started, followed and cancelled, and kept from colliding: jobs,
//! their progress, cancellation, and the instrument lock (ADR-0012).
//!
//! **Frozen** at the extension API's `1.0.0-alpha.1`, by P0.14 on 2026-12-22, and at its
//! `1.0.0`, for every 1.x, by P2.23 on 2026-12-27 (ADR-0035): a 1.x may add to what this
//! crate makes public, as a job's or the lock's event, and keeps what it has. Each change
//! is a phase of its own, run while no phase that uses it is in progress: it bumps that
//! version, and updates every implementation and caller with it (plan §7.5).
//!
//! - [`job`]: a job, its kind, title and owner, its states, its progress and its result;
//! - [`cancel`]: the token a job's work checks, with the reason it was cancelled;
//! - [`lock`]: the instrument lock, exclusive for moves, calibrations and scans, which
//!   jogging, downloads and stitching opt out of, as OpenFlexure's do; and [`FairLock`],
//!   which serves its waiters in order;
//! - [`service`]: the [`JobService`] that submits, lists, gets, cancels and follows jobs,
//!   and the [`JobContext`] their work runs with;
//! - [`fake`]: [`FakeJobService`], every job on a thread of its own, its history in memory;
//! - [`contract`]: the suite every lock and job service must pass, each check with an
//!   implementation flawed on purpose that fails it.
//!
//! ```
//! use std::sync::Arc;
//! use std::time::Duration;
//! use tetera_core::{Cancel, SystemClock};
//! use tetera_job_api::{FakeJobService, JobResult, JobService, JobSpec, JobState, LockUse};
//!
//! let jobs = FakeJobService::new(Arc::new(SystemClock::new()));
//! let spec = JobSpec::new("smart_scan", "Scan of slide 3", "app", LockUse::Exclusive);
//! let job = jobs.submit(spec, Box::new(|ctx| {
//!     ctx.check()?;
//!     Ok(JobResult::summary("Scanned 12 sites"))
//! }))?;
//! let done = jobs.wait(job.id, Duration::from_secs(10), &Cancel::new())?;
//! assert_eq!(done.state, JobState::Succeeded);
//! # Ok::<(), tetera_core::Error>(())
//! ```

pub mod cancel;
pub mod contract;
pub mod fake;
pub mod job;
pub mod lock;
pub mod service;

pub use cancel::{CancelReason, CancelToken};
pub use fake::FakeJobService;
pub use job::{
    Ending, Items, Job, JobError, JobEvent, JobId, JobResult, JobSpec, JobState, Output, Progress,
};
pub use lock::{
    Claim, FairLock, Held, InstrumentLock, LockEvent, LockGuard, LockStatus, LockUse, WorkId,
};
pub use service::{JobContext, JobQuery, JobService, Update, Work};

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The value behind `mutex`, even if a thread panicked while holding it: every state this
/// crate guards stays whole between its statements.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The subscribers to a kind of event, each on a channel of its own. One that has gone is
/// let go at the next event.
#[derive(Debug)]
struct Listeners<E> {
    senders: Vec<Sender<E>>,
}

impl<E> Default for Listeners<E> {
    fn default() -> Self {
        Self {
            senders: Vec::new(),
        }
    }
}

impl<E: Clone> Listeners<E> {
    fn subscribe(&mut self) -> Receiver<E> {
        let (tx, rx) = channel();
        self.senders.push(tx);
        rx
    }

    fn send(&mut self, event: &E) {
        self.senders.retain(|tx| tx.send(event.clone()).is_ok());
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.senders.len()
    }
}
