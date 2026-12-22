//! The job service (ADR-0012): [`JobService`] submits, lists, gets, cancels and follows jobs,
//! and holds the instrument lock for the exclusive ones. A job's [`Work`] runs with a
//! [`JobContext`]: its progress, its cancel token, the clock, and the lock as itself.

use crate::cancel::{CancelReason, CancelToken};
use crate::job::{Job, JobEvent, JobId, JobResult, JobSpec, JobState, Output, Progress};
use crate::lock::{Claim, InstrumentLock, LockGuard, WorkId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Result};

/// A job's work: it reports through its context, `?`s its cancel between steps, and returns
/// what it left.
pub type Work = Box<dyn FnOnce(&JobContext) -> Result<JobResult> + Send + 'static>;

/// What work tells its service as it runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    /// How far it has got.
    Progress(Progress),
    /// Something it made.
    Output(Output),
}

/// Which jobs [`JobService::list`] gives, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct JobQuery {
    /// Only jobs in these states; any, if it is empty.
    #[serde(default)]
    pub states: Vec<JobState>,
    /// Only jobs of this kind.
    #[serde(default)]
    pub kind: Option<String>,
    /// At most this many; all, if none.
    #[serde(default)]
    pub limit: Option<usize>,
}

impl JobQuery {
    /// Every job.
    pub fn all() -> Self {
        Self::default()
    }

    /// The jobs queued and running.
    pub fn active() -> Self {
        Self {
            states: vec![JobState::Queued, JobState::Running],
            ..Self::default()
        }
    }

    /// The same, of `kind` only.
    pub fn of_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    /// The same, `limit` at most.
    pub fn at_most(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Whether `job` is one it gives.
    pub fn matches(&self, job: &Job) -> bool {
        (self.states.is_empty() || self.states.contains(&job.state))
            && self.kind.as_ref().is_none_or(|k| *k == job.spec.kind)
    }
}

/// Runs jobs, and keeps them from colliding through the instrument lock. Every
/// implementation passes [`contract::all`](crate::contract::all).
///
/// What it promises:
/// - **an exclusive job is queued until it holds the lock,** and is listed among the lock's
///   waiters meanwhile; it holds the lock while its work runs. An opt-out job takes no lock;
/// - **a job's events come in the order of its life** ([`JobEvent`]), to every subscriber;
/// - **once a job is seen ended,** by [`JobService::wait`], [`JobService::get`] or its
///   `Ended` event, it holds the lock no more, and its `Ended` event has been sent;
/// - **cancelling** a queued job ends it at once, never run, even while it waits for the
///   lock; a running one is asked to stop, and ends when its work next checks.
pub trait JobService: Send + Sync + fmt::Debug {
    /// Queues `work` as `spec` asks: the job as it was queued. A spec with problems is
    /// refused as `InvalidArgument`, naming them all, and nothing is queued.
    fn submit(&self, spec: JobSpec, work: Work) -> Result<Job>;

    /// The job `id` as it stands, or `NotFound`.
    fn get(&self, id: JobId) -> Result<Job>;

    /// The jobs `query` gives, newest first.
    fn list(&self, query: &JobQuery) -> Result<Vec<Job>>;

    /// Cancels the job `id` for `reason`: the job as it stands once the cancel is recorded.
    /// A job that has ended is refused as `InvalidArgument`; one asked already keeps its
    /// first reason.
    fn cancel(&self, id: JobId, reason: CancelReason) -> Result<Job>;

    /// Waits until the job `id` has ended: the job as it ended. `timeout` is measured on the
    /// service's clock; past it, `Timeout`. `cancel` ends the wait early, as `Cancelled`.
    fn wait(&self, id: JobId, timeout: Duration, cancel: &Cancel) -> Result<Job>;

    /// Every job's events from now.
    fn subscribe(&self) -> Receiver<JobEvent>;

    /// The instrument lock its exclusive jobs hold, for the work that runs outside a job.
    fn lock(&self) -> Arc<dyn InstrumentLock>;
}

/// What a running job's work runs with: its ID and cancel token, the clock, its progress,
/// and the instrument lock as itself.
pub struct JobContext {
    id: JobId,
    claim: Claim,
    cancel: CancelToken,
    clock: Arc<dyn Clock>,
    lock: Arc<dyn InstrumentLock>,
    update: Arc<dyn Fn(Update) + Send + Sync>,
}

impl JobContext {
    /// The context of the job `id`, which claims the lock as `claim`, for an implementation
    /// of [`JobService`]: `update` takes what its work reports.
    pub fn new(
        id: JobId,
        claim: Claim,
        cancel: CancelToken,
        clock: Arc<dyn Clock>,
        lock: Arc<dyn InstrumentLock>,
        update: Arc<dyn Fn(Update) + Send + Sync>,
    ) -> Self {
        Self {
            id,
            claim,
            cancel,
            clock,
            lock,
            update,
        }
    }

    /// The job's ID.
    pub fn id(&self) -> JobId {
        self.id
    }

    /// How the job claims the lock: as [`WorkId::Job`], with its kind, title and owner.
    pub fn claim(&self) -> &Claim {
        &self.claim
    }

    /// The clock all its time comes from.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// Its cancel token, for the waits that take one: `cancel().as_cancel()`.
    pub fn cancel(&self) -> &CancelToken {
        &self.cancel
    }

    /// Whether it has been asked to stop.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// An error of kind `Cancelled`, saying why, once it has been asked to stop: `?` it
    /// between steps.
    pub fn check(&self) -> Result<()> {
        self.cancel.check()
    }

    /// Waits `d` on the clock, unless it is asked to stop first: then the cancel's error.
    pub fn sleep(&self, d: Duration) -> Result<()> {
        match self.clock.wait_for(d, self.cancel.as_cancel()) {
            Ok(_) => Ok(()),
            Err(_) => Err(self.cancel.error()),
        }
    }

    /// Says how far it has got.
    pub fn progress(&self, progress: Progress) {
        (self.update)(Update::Progress(progress));
    }

    /// Records a dataset it made, by its ID's UUID, as soon as it is made.
    pub fn dataset(&self, id: uuid::Uuid) {
        (self.update)(Update::Output(Output::Dataset { id }));
    }

    /// Records an artifact it attached, by its ID's UUID.
    pub fn artifact(&self, id: uuid::Uuid) {
        (self.update)(Update::Output(Output::Artifact { id }));
    }

    /// Takes the instrument lock as this job, waiting up to `timeout`, unless the job is
    /// asked to stop: at once, if the job holds it already. For work that holds the lock
    /// for a part of its run, as an opt-out job that must move.
    pub fn hold(&self, timeout: Duration) -> Result<LockGuard> {
        self.lock
            .acquire(&self.claim, timeout, self.cancel.as_cancel())
    }

    /// The work this job is, for the lock.
    pub fn work(&self) -> WorkId {
        self.claim.work
    }
}

impl fmt::Debug for JobContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobContext")
            .field("id", &self.id)
            .field("claim", &self.claim)
            .field("cancel", &self.cancel)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::JobSpec;
    use crate::lock::{FairLock, LockUse};
    use std::sync::Mutex;
    use tetera_core::{ErrorKind, ManualClock, UtcTime};

    #[test]
    fn a_query_matches_by_state_and_kind() {
        let spec = JobSpec::new("capture", "One frame", "app", LockUse::Exclusive);
        let job = Job::queued(JobId::new(), spec, UtcTime::UNIX_EPOCH);
        assert!(JobQuery::all().matches(&job));
        assert!(JobQuery::active().of_kind("capture").matches(&job));
        assert!(!JobQuery::active().of_kind("scan").matches(&job));
        let ended = JobQuery {
            states: vec![JobState::Succeeded],
            ..JobQuery::all()
        };
        assert!(!ended.matches(&job));
        assert_eq!(JobQuery::all().at_most(3).limit, Some(3));
    }

    #[test]
    fn a_context_sleeps_on_its_clock_reports_and_holds_the_lock_as_its_job() {
        let clock = ManualClock::default();
        let lock: Arc<dyn InstrumentLock> = Arc::new(FairLock::new(Arc::new(clock.clone())));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let id = JobId::new();
        let claim = Claim::new(WorkId::Job { id }, "scan", "A", "app");
        let cancel = CancelToken::new();
        let ctx = JobContext::new(
            id,
            claim.clone(),
            cancel.clone(),
            Arc::new(clock.clone()),
            lock.clone(),
            {
                let seen = seen.clone();
                Arc::new(move |u| seen.lock().unwrap().push(u))
            },
        );
        std::thread::scope(|s| {
            let sleeper = s.spawn(|| ctx.sleep(Duration::from_secs(3)));
            assert!(clock.wait_for_waiters(1, Duration::from_secs(30)));
            clock.advance(Duration::from_secs(3));
            assert!(sleeper.join().unwrap().is_ok());
        });
        ctx.progress(Progress::new("half"));
        ctx.dataset(uuid::Uuid::nil());
        ctx.artifact(uuid::Uuid::max());
        assert_eq!(seen.lock().unwrap().len(), 3);
        let held = lock
            .acquire(&claim, Duration::ZERO, &Cancel::new())
            .unwrap();
        let again = ctx.hold(Duration::ZERO).unwrap();
        assert_eq!(
            lock.status().holder.unwrap().depth,
            2,
            "as its job, at once"
        );
        drop((held, again));
        assert_eq!(
            (ctx.id(), ctx.work(), ctx.claim()),
            (id, WorkId::Job { id }, &claim)
        );
        assert!(ctx.check().is_ok() && !ctx.is_cancelled());
        cancel.cancel(CancelReason::requested("app"));
        let err = ctx.sleep(Duration::from_secs(1)).unwrap_err();
        assert_eq!(
            (err.kind(), err.message()),
            (ErrorKind::Cancelled, "cancelled by app")
        );
        assert!(
            ctx.hold(Duration::ZERO).is_err(),
            "a cancelled job takes no lock"
        );
        assert!(format!("{ctx:?}").contains("JobContext"));
        assert_eq!(ctx.clock().now().as_duration(), Duration::from_secs(3));
        assert!(ctx.cancel().is_cancelled());
    }
}
