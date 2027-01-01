//! The job service (ADR-0012): `tetera-job-api`'s [`JobService`], each job on a thread of its
//! own, an exclusive one once it holds the instrument lock, every change to a job told to
//! every subscriber and written to the history.
//!
//! Everything the service holds goes through one lock, its `State`: the jobs not yet in the
//! history as they ended, the history, and who is told. A change is made in memory, written
//! to the history, and told, all under it, so that whoever sees a change sees it whole: a job
//! seen ended has been written, unless the history refused it, and its `Ended` has been told.

use crate::folder::Folder;
use crate::history::History;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, Result, UtcTime};
use tetera_job_api::{
    CancelReason, CancelToken, Claim, Ending, FairLock, InstrumentLock, Job, JobContext, JobEvent,
    JobId, JobQuery, JobService, JobSpec, LockUse, Update, Work, WorkId,
};

/// How long the history keeps a job after it ended, unless [`Options::keep`] says otherwise:
/// 30 days.
pub const KEEP: Duration = Duration::from_secs(30 * 24 * 3_600);

/// How a service keeps its history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// How long a job is kept after it ended, by the clock's UTC: [`KEEP`] unless set. Those
    /// kept longer are pruned when the service opens, and as each job ends.
    pub keep: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self { keep: KEEP }
    }
}

/// The instrument's job service: each job runs on a thread of its own, an exclusive one once
/// it holds the instrument lock, and every job is kept in the history in its folder, across
/// restarts. Dropping it stops it.
///
/// A job's thread runs in the `tracing` span it was submitted in, so that what it logs goes
/// where its submitter's would: one an action submits logs into the action's invocation.
///
/// ```
/// use std::sync::Arc;
/// use std::time::Duration;
/// use tetera_core::{Cancel, SystemClock};
/// use tetera_job_api::{JobResult, JobService, JobSpec, JobState, LockUse};
/// use tetera_jobs::{Jobs, Options};
///
/// let folder = std::env::temp_dir().join(format!("tetera-jobs-doc-{}", std::process::id()));
/// let clock = Arc::new(SystemClock::new());
/// let spec = JobSpec::new("capture", "One frame", "app", LockUse::Exclusive);
/// let id = {
///     let jobs = Jobs::open(&folder, clock.clone(), Options::default())?;
///     let job = jobs.submit(spec, Box::new(|ctx| {
///         ctx.check()?;
///         Ok(JobResult::summary("Captured"))
///     }))?;
///     jobs.wait(job.id, Duration::from_secs(10), &Cancel::new())?;
///     job.id
/// };
/// // Opened again, as after a restart: the job is in the history.
/// let jobs = Jobs::open(&folder, clock, Options::default())?;
/// assert_eq!(jobs.get(id)?.state, JobState::Succeeded);
/// drop(jobs);
/// # std::fs::remove_dir_all(&folder).ok();
/// # Ok::<(), tetera_core::Error>(())
/// ```
pub struct Jobs {
    shared: Arc<Shared>,
}

/// What the service and its jobs' threads share.
struct Shared {
    clock: Arc<dyn Clock>,
    lock: Arc<dyn InstrumentLock>,
    keep: Duration,
    state: Mutex<State>,
    /// Locked until the service has gone: after the history, which `state` holds, closes.
    folder: Folder,
    /// Held by a test to keep the jobs' threads from going on, as a busy system might: before
    /// a job runs, and once its end is seen.
    #[cfg(test)]
    held: Mutex<()>,
}

/// What is changed under the service's lock.
struct State {
    history: History,
    /// The jobs not yet in the history as they ended: those queued and running, and any
    /// that ended while the history refused them.
    jobs: BTreeMap<JobId, Entry>,
    /// The jobs whose last write the history refused, to be written with the next it takes.
    unsaved: BTreeSet<JobId>,
    listeners: Vec<Sender<JobEvent>>,
    threads: Vec<JoinHandle<()>>,
    stopping: bool,
    /// Whether a job's thread is refused, as the system would refuse one, for a test.
    #[cfg(test)]
    refuse_threads: bool,
}

/// A job in memory.
struct Entry {
    job: Job,
    cancel: CancelToken,
    /// Cancelled once the job has ended, to wake the waits for it.
    ended: Cancel,
}

fn no_job(id: JobId) -> Error {
    Error::not_found(format!("no job {id}"))
}

/// The error for a record the history holds as not ended, though no thread of this service
/// runs it: written by something else.
fn not_run_here(job: &Job) -> Error {
    Error::internal(format!(
        "job {} is {} in the history, but this service doesn't run it",
        job.id,
        job.state.name()
    ))
}

/// The UTC time `d` before `at`.
fn before(at: UtcTime, d: Duration) -> UtcTime {
    let nanos = i64::try_from(d.as_nanos()).unwrap_or(i64::MAX);
    UtcTime::from_unix_nanos(at.unix_nanos().saturating_sub(nanos))
}

impl State {
    fn tell(&mut self, event: &JobEvent) {
        self.listeners.retain(|l| l.send(event.clone()).is_ok());
    }

    /// The job `id`, from memory, else from the history; none if neither has it.
    fn find(&self, id: JobId) -> Result<Option<Job>> {
        match self.jobs.get(&id) {
            Some(entry) => Ok(Some(entry.job.clone())),
            None => self.history.get(id),
        }
    }

    /// Writes the job `id` as it stands to the history; one that has ended then leaves
    /// memory. A write the history refuses leaves the job in memory, written again with the
    /// next write it takes: so the service never loses a job it couldn't write, while it runs.
    fn save(&mut self, id: JobId) {
        if self.write(id) {
            self.save_unsaved();
        }
    }

    /// Writes again the jobs whose writes were refused, until one is refused again.
    fn save_unsaved(&mut self) {
        let unsaved: Vec<JobId> = self.unsaved.iter().copied().collect();
        for id in unsaved {
            if !self.write(id) {
                return;
            }
        }
    }

    /// Writes the job `id`, keeping count of those refused: whether the history took it.
    fn write(&mut self, id: JobId) -> bool {
        let Some(entry) = self.jobs.get(&id) else {
            self.unsaved.remove(&id);
            return true;
        };
        match self.history.save(&entry.job) {
            Ok(()) => {
                self.unsaved.remove(&id);
                if entry.job.state.is_ended() {
                    self.jobs.remove(&id);
                }
                true
            }
            Err(e) => {
                tracing::warn!(job = %id, "the jobs' history refused a write, kept in memory: {e}");
                self.unsaved.insert(id);
                false
            }
        }
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records that the job `id` is asked to stop, for `reason`, writes and tells it, if it
    /// is the first time: its token, and the reason to cancel it for, the first it was asked
    /// for. None if the job isn't in memory, or has ended.
    fn ask_to_cancel(
        &self,
        state: &mut State,
        id: JobId,
        reason: CancelReason,
    ) -> Option<(CancelToken, CancelReason)> {
        let entry = state.jobs.get_mut(&id)?;
        if entry.job.state.is_ended() {
            return None;
        }
        let first = entry.job.ask_to_cancel(reason.clone());
        let asked = entry.job.cancel.clone().unwrap_or(reason);
        let token = entry.cancel.clone();
        if first {
            let at = self.clock.stamp();
            state.save(id);
            let reason = asked.clone();
            state.tell(&JobEvent::Cancelling { id, reason, at });
        }
        Some((token, asked))
    }

    /// Starts the job `id`, unless it was asked to stop first: then it doesn't start, and the
    /// reason it was asked for is given back. `stop` and `cancel` record that a job is asked
    /// to stop before they cancel its token, outside the service's lock: a job that takes the
    /// instrument lock between the two, as the job ahead of it lets go, still never starts.
    fn start(&self, id: JobId) -> Option<CancelReason> {
        let mut state = self.state();
        let at = self.clock.stamp();
        let entry = state.jobs.get_mut(&id)?;
        if let Some(reason) = &entry.job.cancel {
            return Some(reason.clone());
        }
        entry.job.start(at.utc);
        state.save(id);
        state.tell(&JobEvent::Started { id, at });
        None
    }

    /// Takes in what the job `id`'s work reports: progress is kept in memory and told; an
    /// output is written too, as soon as it is made.
    fn apply(&self, id: JobId, update: Update) {
        let mut state = self.state();
        let Some(entry) = state.jobs.get_mut(&id).filter(|e| !e.job.state.is_ended()) else {
            return;
        };
        entry.job.apply(&update);
        let event = match update {
            Update::Progress(_) => JobEvent::Progress {
                id,
                progress: entry.job.progress.clone(),
            },
            Update::Output(output) => {
                state.save(id);
                JobEvent::Output { id, output }
            }
        };
        state.tell(&event);
    }

    /// Ends the job `id` as `ending` says: writes it, prunes the history, tells, then wakes
    /// the waits for it. So whoever sees it ended has had its `Ended` event.
    fn end(&self, id: JobId, ending: Ending) {
        let ended = {
            let mut state = self.state();
            let at = self.clock.utc();
            let Some(entry) = state.jobs.get_mut(&id) else {
                return;
            };
            entry.job.end(ending, at);
            let job = Box::new(entry.job.clone());
            let ended = entry.ended.clone();
            state.save(id);
            // Its own end is never before the cutoff, however short the keep.
            if let Err(e) = state.history.prune(before(at, self.keep)) {
                tracing::warn!("the jobs' history wasn't pruned: {e}");
            }
            state.tell(&JobEvent::Ended { job });
            ended
        };
        ended.cancel();
        #[cfg(test)]
        drop(self.held.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// A job's thread: the lock for an exclusive job, then its work, then its end. The lock
    /// is let go before the job ends, so a job seen ended holds it no more.
    fn run(self: &Arc<Self>, job: &Job, cancel: CancelToken, work: Work) {
        #[cfg(test)]
        drop(self.held.lock().unwrap_or_else(PoisonError::into_inner));
        let id = job.id;
        let spec = &job.spec;
        let claim = Claim::new(WorkId::Job { id }, &spec.kind, &spec.title, &spec.owner);
        let guard = match spec.lock {
            LockUse::OptOut => None,
            LockUse::Exclusive => {
                match self.lock.acquire(&claim, Duration::MAX, cancel.as_cancel()) {
                    Ok(guard) => Some(guard),
                    Err(e) => {
                        let e = if cancel.is_cancelled() {
                            cancel.error().context("waiting for the instrument lock")
                        } else {
                            e
                        };
                        return self.end(id, Ending::NotRun(e));
                    }
                }
            }
        };
        if cancel.is_cancelled() {
            drop(guard);
            return self.end(id, Ending::NotRun(cancel.error().context("before it ran")));
        }
        if let Some(reason) = self.start(id) {
            // As its token will say once cancelled.
            drop(guard);
            let error = Error::cancelled(reason.to_string()).context("before it ran");
            return self.end(id, Ending::NotRun(error));
        }
        let update = {
            let shared = Arc::clone(self);
            Arc::new(move |u| shared.apply(id, u))
        };
        let ctx = JobContext::new(
            id,
            claim,
            cancel,
            self.clock.clone(),
            self.lock.clone(),
            update,
        );
        let ending = match catch_unwind(AssertUnwindSafe(|| work(&ctx))) {
            Ok(returned) => Ending::Returned(returned),
            Err(panic) => Ending::Panicked(
                panic
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_default(),
            ),
        };
        drop(ctx);
        drop(guard);
        self.end(id, ending);
    }
}

impl Jobs {
    /// The service whose history is in the folder `root`, made if it isn't there, whose
    /// times come from `clock`. Refused as busy while another service has the folder open.
    ///
    /// A job the history holds as queued or running, left so by the last service when it
    /// stopped, is marked failed, saying why; jobs that ended longer ago than
    /// `options.keep` are pruned.
    pub fn open(root: &Path, clock: Arc<dyn Clock>, options: Options) -> Result<Self> {
        let folder = Folder::open(root)?;
        let mut history = History::open(&folder.history())?;
        let at = clock.utc();
        let interrupted = history.interrupt(at)?;
        let pruned = history.prune(before(at, options.keep))?;
        tracing::info!(
            folder = %folder.root().display(),
            interrupted,
            pruned,
            "the jobs' history is open"
        );
        let lock: Arc<dyn InstrumentLock> = Arc::new(FairLock::new(clock.clone()));
        let state = State {
            history,
            jobs: BTreeMap::new(),
            unsaved: BTreeSet::new(),
            listeners: Vec::new(),
            threads: Vec::new(),
            stopping: false,
            #[cfg(test)]
            refuse_threads: false,
        };
        Ok(Self {
            shared: Arc::new(Shared {
                clock,
                lock,
                keep: options.keep,
                state: Mutex::new(state),
                folder,
                #[cfg(test)]
                held: Mutex::new(()),
            }),
        })
    }

    /// Stops: every job not yet ended is cancelled, for [`CancelReason::Shutdown`], and its
    /// thread waited for, so that the history has each as it ended; a job submitted from now
    /// is refused as `Busy`. From a job's own work, it waits for every thread but its own.
    pub fn stop(&self) {
        let shared = &self.shared;
        let (tokens, threads) = {
            let mut state = shared.state();
            state.stopping = true;
            let active: Vec<JobId> = state.jobs.keys().copied().collect();
            let tokens: Vec<_> = active
                .into_iter()
                .filter_map(|id| shared.ask_to_cancel(&mut state, id, CancelReason::Shutdown))
                .collect();
            (tokens, std::mem::take(&mut state.threads))
        };
        for (token, reason) in tokens {
            token.cancel(reason);
        }
        let me = std::thread::current().id();
        for thread in threads {
            if thread.thread().id() != me {
                let _ = thread.join();
            }
        }
        let mut state = shared.state();
        state.save_unsaved();
        for id in &state.unsaved {
            tracing::error!(job = %id, "the jobs' history doesn't have the job as it ended");
        }
    }

    /// The folder its history is in, absolute.
    pub fn folder(&self) -> &Path {
        self.shared.folder.root()
    }

    /// Makes its history refuse every write, or take them again, as a disk that fails would.
    #[cfg(test)]
    pub(crate) fn refuse_writes(&self, refuse: bool) {
        self.shared.state().history.refuse_writes(refuse);
    }

    /// Makes the system refuse its jobs' threads, or give them again.
    #[cfg(test)]
    pub(crate) fn refuse_threads(&self, refuse: bool) {
        self.shared.state().refuse_threads = refuse;
    }
}

impl JobService for Jobs {
    fn submit(&self, spec: JobSpec, work: Work) -> Result<Job> {
        spec.check()?;
        let shared = &self.shared;
        let mut state = shared.state();
        if state.stopping {
            return Err(Error::busy("the job service is stopping"));
        }
        let job = Job::queued(JobId::new(), spec, shared.clock.utc());
        let cancel = CancelToken::new();
        let entry = Entry {
            job: job.clone(),
            cancel: cancel.clone(),
            ended: Cancel::new(),
        };
        state.jobs.insert(job.id, entry);
        state.save(job.id);
        state.tell(&JobEvent::Queued {
            job: Box::new(job.clone()),
        });
        state.threads.retain(|t| !t.is_finished());
        // The span it is submitted in, which its thread enters: what the job logs goes where
        // its submitter's would, as an action's invocation has what its job logs (ADR-0015).
        let span = tracing::Span::current();
        let spawn = || {
            std::thread::Builder::new()
                .name(format!("job {}", job.id))
                .spawn({
                    let (shared, job) = (Arc::clone(shared), job.clone());
                    move || span.in_scope(|| shared.run(&job, cancel, work))
                })
        };
        #[cfg(test)]
        let thread = if state.refuse_threads {
            Err(std::io::Error::other("refused for the test"))
        } else {
            spawn()
        };
        #[cfg(not(test))]
        let thread = spawn();
        match thread {
            Ok(thread) => state.threads.push(thread),
            Err(e) => {
                drop(state);
                let e = Error::internal(format!("a job's thread won't start: {e}"));
                shared.end(job.id, Ending::NotRun(e));
                return self.get(job.id);
            }
        }
        Ok(job)
    }

    fn get(&self, id: JobId) -> Result<Job> {
        self.shared.state().find(id)?.ok_or_else(|| no_job(id))
    }

    fn list(&self, query: &JobQuery) -> Result<Vec<Job>> {
        let state = self.shared.state();
        let mut jobs: Vec<Job> = (state.jobs.values().map(|e| &e.job))
            .filter(|job| query.matches(job))
            .cloned()
            .collect();
        // The history's record of a job in memory is behind it: enough more are read to
        // leave out each of those.
        let enough = query.limit.map(|n| n.saturating_add(state.jobs.len()));
        let kept = state.history.list(query, enough)?;
        jobs.extend(kept.into_iter().filter(|j| !state.jobs.contains_key(&j.id)));
        jobs.sort_by_key(|job| std::cmp::Reverse(job.id));
        jobs.truncate(query.limit.unwrap_or(usize::MAX));
        Ok(jobs)
    }

    fn cancel(&self, id: JobId, reason: CancelReason) -> Result<Job> {
        let shared = &self.shared;
        let (token, reason) = {
            let mut state = shared.state();
            match shared.ask_to_cancel(&mut state, id, reason) {
                Some(asked) => asked,
                None => {
                    let job = state.find(id)?.ok_or_else(|| no_job(id))?;
                    if !job.state.is_ended() {
                        return Err(not_run_here(&job));
                    }
                    return Err(Error::invalid_argument(format!(
                        "job {id} has ended: {}",
                        job.state.name()
                    )));
                }
            }
        };
        // Recorded, written and told before the token wakes the work, so `Cancelling` comes
        // before `Ended`, and the job ends with its reason. Outside the service's lock, as
        // what wakes may take it.
        token.cancel(reason);
        self.get(id)
    }

    fn wait(&self, id: JobId, timeout: Duration, cancel: &Cancel) -> Result<Job> {
        let clock = &self.shared.clock;
        let deadline = clock.now().saturating_add(timeout);
        loop {
            let ended = {
                let state = self.shared.state();
                match state.jobs.get(&id) {
                    Some(entry) if entry.job.state.is_ended() => return Ok(entry.job.clone()),
                    Some(entry) => entry.ended.clone(),
                    None => {
                        let job = state.history.get(id)?.ok_or_else(|| no_job(id))?;
                        if job.state.is_ended() {
                            return Ok(job);
                        }
                        return Err(not_run_here(&job));
                    }
                }
            };
            if cancel.is_cancelled() {
                return Err(Error::cancelled(format!(
                    "the wait for job {id} was cancelled"
                )));
            }
            if clock.now() >= deadline {
                let state = self.get(id)?.state;
                return Err(Error::timeout(format!(
                    "job {id} was still {} after {timeout:?}",
                    state.name()
                )));
            }
            let wake = Cancel::new();
            let _by_cancel = cancel.on_cancel({
                let wake = wake.clone();
                move || wake.cancel()
            });
            let _by_end = ended.on_cancel({
                let wake = wake.clone();
                move || wake.cancel()
            });
            // Woken by the end, the cancel or the deadline: it looks again.
            let _ = clock.wait_until(deadline, &wake);
        }
    }

    fn subscribe(&self) -> Receiver<JobEvent> {
        let (tx, rx) = channel();
        self.shared.state().listeners.push(tx);
        rx
    }

    fn lock(&self) -> Arc<dyn InstrumentLock> {
        self.shared.lock.clone()
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.stop();
    }
}

impl fmt::Debug for Jobs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lock = self.shared.lock.status();
        let state = self.shared.state();
        f.debug_struct("Jobs")
            .field("folder", &self.shared.folder.root())
            .field("in_memory", &state.jobs.len())
            .field("unsaved", &state.unsaved.len())
            .field("stopping", &state.stopping)
            .field("lock", &lock)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::HISTORY;
    use crate::tests::Scratch;
    use tetera_core::{ErrorKind, ManualClock, SystemClock};
    use tetera_job_api::{JobResult, JobState, LockStatus, Output, Progress};
    use uuid::Uuid;

    const SAFETY: Duration = Duration::from_secs(30);
    const NEVER: Duration = Duration::from_secs(3_600);
    /// When the tests' manual clocks start, in UTC: 2026-12-22T00:00:00Z.
    const ORIGIN: UtcTime = UtcTime::from_unix_nanos(1_798_502_400_000_000_000);

    fn at(s: u64) -> UtcTime {
        ORIGIN.saturating_add(Duration::from_secs(s))
    }

    /// A service in a folder of its own, on a manual clock, keeping its jobs `keep`.
    fn keeping(keep: Duration) -> (ManualClock, Scratch, Jobs) {
        let clock = ManualClock::new(ORIGIN);
        let scratch = Scratch::new();
        let jobs = Jobs::open(scratch.path(), Arc::new(clock.clone()), Options { keep }).unwrap();
        (clock, scratch, jobs)
    }

    fn manual() -> (ManualClock, Scratch, Jobs) {
        keeping(KEEP)
    }

    /// A second reader of the service's history, as another process would have.
    fn reader(jobs: &Jobs) -> History {
        History::open(&jobs.folder().join(HISTORY)).unwrap()
    }

    fn spec(kind: &str, lock: LockUse) -> JobSpec {
        JobSpec::new(kind, format!("A {kind}"), "test", lock)
    }

    fn sleeps() -> Work {
        Box::new(|ctx| {
            ctx.sleep(NEVER)?;
            Ok(JobResult::default())
        })
    }

    fn done() -> Work {
        Box::new(|_| Ok(JobResult::summary("Done")))
    }

    /// The job `id` once it has ended, as the service's wait gives it; a panic if it hasn't
    /// within the safety net, on the system's clock, as the tests' own clock may never move.
    fn wait(jobs: &Jobs, id: JobId) -> Job {
        let (net, waited) = (Cancel::new(), Cancel::new());
        std::thread::scope(|s| {
            s.spawn(|| {
                if SystemClock::new().wait_for(SAFETY, &waited).is_ok() {
                    net.cancel();
                }
            });
            let job = jobs.wait(id, NEVER, &net);
            waited.cancel();
            assert!(!net.is_cancelled(), "only the safety net woke the wait");
            job.expect("the job ends within the safety net")
        })
    }

    /// The service's wait for job `id`, on a thread of its own: what it gives comes through
    /// the receiver, so that a test can wait for it within the safety net, rather than hang.
    fn waiting(
        jobs: &Arc<Jobs>,
        id: JobId,
        timeout: Duration,
        cancel: &Cancel,
    ) -> Receiver<Result<Job>> {
        let (gives, given) = channel();
        let (jobs, cancel) = (Arc::clone(jobs), cancel.clone());
        std::thread::spawn(move || {
            let waited = jobs.wait(id, timeout, &cancel);
            drop(jobs);
            let _ = gives.send(waited);
        });
        given
    }

    /// Stops the service on a thread of its own: a panic if it hasn't stopped within the
    /// safety net, rather than a test that hangs.
    fn stop(jobs: &Arc<Jobs>) {
        let (stopped, said) = channel();
        let jobs = Arc::clone(jobs);
        std::thread::spawn(move || {
            jobs.stop();
            drop(jobs);
            let _ = stopped.send(());
        });
        said.recv_timeout(SAFETY)
            .expect("the service stops within the safety net");
    }

    fn names(events: &Receiver<JobEvent>, id: JobId) -> Vec<&'static str> {
        let name = |e: &JobEvent| match e {
            JobEvent::Queued { .. } => "queued",
            JobEvent::Started { .. } => "started",
            JobEvent::Progress { .. } => "progress",
            JobEvent::Output { .. } => "output",
            JobEvent::Cancelling { .. } => "cancelling",
            JobEvent::Ended { .. } => "ended",
            _ => "another event",
        };
        let all = events.try_iter().filter(|e| e.id() == id);
        all.map(|e| name(&e)).collect()
    }

    /// What `what` gives once it gives something, polling on the system's clock, which
    /// measures the safety net too; a panic naming `waiting_for` if it gives nothing in it.
    fn until<T>(waiting_for: &str, mut what: impl FnMut() -> Option<T>) -> T {
        let host = SystemClock::new();
        loop {
            if let Some(t) = what() {
                return t;
            }
            assert!(host.now().as_duration() < SAFETY, "{waiting_for}");
            // Only a poll's interval: what ends the wait is what it waits for.
            let _ = host.wait_for(Duration::from_millis(1), &Cancel::new());
        }
    }

    #[test]
    fn a_jobs_times_come_from_its_clock_and_the_history_follows_it_as_it_runs() {
        let (clock, _scratch, jobs) = manual();
        let events = jobs.subscribe();
        let other = reader(&jobs);
        clock.advance(Duration::from_secs(10));
        let dataset = Uuid::now_v7();
        let job = jobs
            .submit(
                spec("scan", LockUse::Exclusive),
                Box::new(move |ctx| {
                    ctx.progress(Progress::new("focusing").with_fraction(0.1));
                    ctx.dataset(dataset);
                    ctx.sleep(Duration::from_secs(5))?;
                    Ok(JobResult::summary("Scanned"))
                }),
            )
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY), "it sleeps");
        let kept = other.get(job.id).unwrap().unwrap();
        assert_eq!(kept.state, JobState::Running);
        assert_eq!(
            kept.result.unwrap().datasets,
            [dataset],
            "the dataset is written as soon as it is made"
        );
        assert_eq!(jobs.get(job.id).unwrap().progress.message, "focusing");
        clock.advance(Duration::from_secs(5));
        let ended = wait(&jobs, job.id);
        assert_eq!(
            (Some(ended.submitted), ended.started, ended.ended),
            (Some(at(10)), Some(at(10)), Some(at(15)))
        );
        assert_eq!(ended.state, JobState::Succeeded);
        assert_eq!(
            other.get(job.id).unwrap(),
            Some(ended.clone()),
            "as it ended"
        );
        assert_eq!(jobs.get(job.id).unwrap(), ended, "from the history");
        assert_eq!(
            names(&events, job.id),
            ["queued", "started", "progress", "output", "ended"]
        );
        let shown = format!("{jobs:?}");
        assert!(shown.contains("in_memory: 0"), "{shown}");
    }

    #[test]
    fn a_wait_for_the_lock_is_cancelled_at_once_without_the_clock_moving() {
        let (clock, _scratch, jobs) = manual();
        let lock = jobs.lock();
        let holder = jobs
            .submit(spec("scan", LockUse::Exclusive), sleeps())
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY), "the scan sleeps");
        let mover = jobs
            .submit(spec("move", LockUse::Exclusive), done())
            .unwrap();
        assert!(
            clock.wait_for_waiters(2, SAFETY),
            "the move waits for the lock"
        );
        assert!(lock.status().is_waiting(WorkId::Job { id: mover.id }));
        let other = reader(&jobs);
        let kept = other.get(holder.id).unwrap().unwrap();
        assert_eq!(kept.state, JobState::Running, "written as it started");
        assert_eq!(
            other.get(mover.id).unwrap().as_ref(),
            Some(&mover),
            "written as it was queued"
        );
        let reason = CancelReason::requested("app");
        jobs.cancel(mover.id, reason.clone()).unwrap();
        let mover = wait(&jobs, mover.id);
        assert_eq!(mover.state, JobState::Cancelled);
        assert_eq!(
            (mover.started, mover.ended),
            (None, Some(ORIGIN)),
            "never run, and at once: the clock hasn't moved"
        );
        let error = mover.error.clone().unwrap();
        assert_eq!(
            (error.kind, error.message.as_str()),
            (
                ErrorKind::Cancelled,
                "waiting for the instrument lock: cancelled by app"
            )
        );
        assert_eq!(other.get(mover.id).unwrap(), Some(mover));
        // An action's wait, outside any job, too.
        let action = Claim::action("stage.move_absolute", "A move", "app");
        let cancel = Cancel::new();
        std::thread::scope(|s| {
            let waits = s.spawn(|| lock.acquire(&action, NEVER, &cancel).map(drop));
            until("the action waits for the lock", || {
                lock.status().is_waiting(action.work).then_some(())
            });
            cancel.cancel();
            let refused = waits.join().unwrap().unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::Cancelled);
        });
        assert_eq!(clock.now().as_duration(), Duration::ZERO);
        let status = lock.status();
        assert!(
            status.is_held_by(WorkId::Job { id: holder.id }) && status.waiting.is_empty(),
            "the scan holds the lock still, and nothing waits: {status:?}"
        );
        assert_eq!(jobs.get(holder.id).unwrap().state, JobState::Running);
    }

    #[test]
    fn a_wait_for_a_job_ends_at_its_cancel_at_once_or_at_its_timeout_on_the_clock() {
        let (clock, _scratch, jobs) = manual();
        let jobs = Arc::new(jobs);
        let job = jobs
            .submit(spec("scan", LockUse::OptOut), sleeps())
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY));
        let cancel = Cancel::new();
        let waits = waiting(&jobs, job.id, NEVER, &cancel);
        assert!(clock.wait_for_waiters(2, SAFETY));
        cancel.cancel();
        let refused = waits.recv_timeout(SAFETY).expect("woken by its cancel");
        assert_eq!(refused.unwrap_err().kind(), ErrorKind::Cancelled);
        let waits = waiting(&jobs, job.id, Duration::from_secs(2), &Cancel::new());
        assert!(clock.wait_for_waiters(2, SAFETY));
        assert!(clock.advance(Duration::from_millis(1_999)).is_empty());
        clock.advance(Duration::from_millis(1));
        let refused = waits.recv_timeout(SAFETY).expect("woken at its timeout");
        let refused = refused.unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Timeout);
        assert!(
            refused.message().ends_with("was still running after 2s"),
            "{refused}"
        );
        assert_eq!(jobs.get(job.id).unwrap().state, JobState::Running);
    }

    #[test]
    fn a_wait_for_a_job_wakes_at_its_end_without_the_clock_moving() {
        let (clock, _scratch, jobs) = manual();
        let (go, gate) = channel::<()>();
        let job = jobs
            .submit(
                spec("capture", LockUse::OptOut),
                Box::new(move |_| {
                    let _ = gate.recv();
                    Ok(JobResult::summary("Captured"))
                }),
            )
            .unwrap();
        std::thread::scope(|s| {
            let waits = s.spawn(|| wait(&jobs, job.id));
            assert!(clock.wait_for_waiters(1, SAFETY), "the wait waits");
            go.send(()).unwrap();
            assert_eq!(waits.join().unwrap().state, JobState::Succeeded);
        });
        assert_eq!(clock.now().as_duration(), Duration::ZERO);
    }

    #[test]
    fn stopping_cancels_every_job_for_shutdown_writes_each_and_refuses_new_ones() {
        let (clock, _scratch, jobs) = manual();
        let jobs = Arc::new(jobs);
        let other = reader(&jobs);
        let running = jobs
            .submit(spec("scan", LockUse::Exclusive), sleeps())
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY), "the scan sleeps");
        let queued = jobs
            .submit(spec("move", LockUse::Exclusive), sleeps())
            .unwrap();
        assert!(
            clock.wait_for_waiters(2, SAFETY),
            "the move waits for the lock"
        );
        let beside = jobs
            .submit(spec("stitch", LockUse::OptOut), sleeps())
            .unwrap();
        assert!(clock.wait_for_waiters(3, SAFETY), "the stitch sleeps");
        stop(&jobs);
        for (id, started) in [(running.id, true), (queued.id, false), (beside.id, true)] {
            let job = jobs.get(id).unwrap();
            assert_eq!(job.state, JobState::Cancelled, "{:?}", job.error);
            assert_eq!(job.cancel, Some(CancelReason::Shutdown));
            assert_eq!(job.started.is_some(), started);
            let error = job.error.clone().unwrap();
            assert!(
                error.message.contains("the job service is stopping"),
                "{error:?}"
            );
            assert_eq!(other.get(id).unwrap(), Some(job), "written as it ended");
        }
        let refused = jobs
            .submit(spec("move", LockUse::OptOut), done())
            .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Busy);
        assert_eq!(jobs.lock().status(), LockStatus::default());
        jobs.stop();
    }

    #[test]
    fn a_job_asked_to_stop_before_it_runs_never_starts_though_it_takes_the_lock() {
        let (clock, _scratch, jobs) = manual();
        let running = jobs
            .submit(spec("scan", LockUse::Exclusive), sleeps())
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY), "the scan sleeps");
        let queued = jobs
            .submit(spec("move", LockUse::Exclusive), sleeps())
            .unwrap();
        assert!(
            clock.wait_for_waiters(2, SAFETY),
            "the move waits for the lock"
        );
        // The move is asked to stop, as `stop` and `cancel` ask first, its token not yet
        // cancelled: then the scan lets go of the lock, and the move takes it.
        let (token, _) = {
            let mut state = jobs.shared.state();
            let asked = CancelReason::requested("app");
            jobs.shared.ask_to_cancel(&mut state, queued.id, asked)
        }
        .expect("the move is waiting");
        let events = jobs.subscribe();
        jobs.cancel(running.id, CancelReason::requested("app"))
            .unwrap();
        let ended = loop {
            match events.recv_timeout(SAFETY) {
                Ok(JobEvent::Started { id, .. }) if id == queued.id => {
                    token.cancel(CancelReason::requested("app"));
                    panic!("the move started, though it was asked to stop before it ran");
                }
                Ok(JobEvent::Ended { job }) if job.id == queued.id => break *job,
                Ok(_) => {}
                Err(e) => panic!("the move didn't end: {e}"),
            }
        };
        assert_eq!(ended.state, JobState::Cancelled, "{:?}", ended.error);
        assert_eq!(ended.started, None);
        assert_eq!(ended.cancel, Some(CancelReason::requested("app")));
        let error = ended.error.unwrap();
        assert!(error.message.contains("cancelled by app"), "{error:?}");
        assert_eq!(jobs.lock().status(), LockStatus::default());
        jobs.stop();
    }

    #[test]
    fn a_job_the_history_refuses_is_kept_in_memory_until_the_history_takes_it() {
        let (_clock, _scratch, jobs) = manual();
        let other = reader(&jobs);
        jobs.refuse_writes(true);
        let first = jobs
            .submit(spec("capture", LockUse::OptOut), done())
            .unwrap();
        let ended = wait(&jobs, first.id);
        assert_eq!(ended.state, JobState::Succeeded);
        assert_eq!(jobs.get(first.id).unwrap(), ended, "from memory");
        assert_eq!(
            jobs.list(&JobQuery::all()).unwrap(),
            std::slice::from_ref(&ended)
        );
        assert_eq!(other.get(first.id).unwrap(), None, "never written");
        let shown = format!("{jobs:?}");
        assert!(shown.contains("unsaved: 1"), "{shown}");
        jobs.refuse_writes(false);
        let second = jobs
            .submit(spec("capture", LockUse::OptOut), done())
            .unwrap();
        wait(&jobs, second.id);
        assert_eq!(
            other.get(first.id).unwrap(),
            Some(ended.clone()),
            "written with the next write the history took"
        );
        let shown = format!("{jobs:?}");
        assert!(shown.contains("in_memory: 0, unsaved: 0"), "{shown}");
        assert_eq!(jobs.get(first.id).unwrap(), ended, "from the history");
    }

    #[test]
    fn a_job_ended_while_the_history_refuses_it_is_written_as_the_service_stops() {
        let (_clock, _scratch, jobs) = manual();
        let other = reader(&jobs);
        jobs.refuse_writes(true);
        let job = jobs
            .submit(spec("capture", LockUse::OptOut), done())
            .unwrap();
        let ended = wait(&jobs, job.id);
        jobs.refuse_writes(false);
        jobs.stop();
        assert_eq!(other.get(job.id).unwrap(), Some(ended));
    }

    #[test]
    fn a_record_no_thread_of_this_service_runs_is_not_waited_for() {
        let (clock, _scratch, jobs) = manual();
        let other = reader(&jobs);
        let mut foreign = Job::queued(JobId::new(), spec("scan", LockUse::Exclusive), at(0));
        foreign.start(clock.utc());
        other.save(&foreign).unwrap();
        assert_eq!(jobs.get(foreign.id).unwrap(), foreign);
        let waited = jobs.wait(foreign.id, NEVER, &Cancel::new()).unwrap_err();
        let cancelled = jobs.cancel(foreign.id, CancelReason::requested("app"));
        for refused in [waited, cancelled.unwrap_err()] {
            assert_eq!(refused.kind(), ErrorKind::Internal);
            assert!(refused.message().contains("doesn't run it"), "{refused}");
        }
    }

    #[test]
    fn a_job_whose_thread_wont_start_fails_saying_so_and_is_written() {
        let (_clock, _scratch, jobs) = manual();
        jobs.refuse_threads(true);
        let job = jobs
            .submit(spec("move", LockUse::Exclusive), done())
            .unwrap();
        assert_eq!(job.state, JobState::Failed);
        let error = job.error.clone().unwrap();
        assert_eq!(error.kind, ErrorKind::Internal);
        assert!(error.message.contains("thread won't start"), "{error:?}");
        assert_eq!(reader(&jobs).get(job.id).unwrap(), Some(job));
        jobs.refuse_threads(false);
        let next = jobs
            .submit(spec("move", LockUse::Exclusive), done())
            .unwrap();
        assert_eq!(wait(&jobs, next.id).state, JobState::Succeeded);
    }

    #[test]
    fn jobs_ended_longer_ago_than_the_keep_are_pruned_as_others_end_and_at_the_next_open() {
        let hour = Duration::from_secs(3_600);
        let (clock, scratch, jobs) = keeping(hour);
        let first = jobs
            .submit(spec("capture", LockUse::OptOut), done())
            .unwrap();
        wait(&jobs, first.id);
        clock.advance(hour);
        let second = jobs
            .submit(spec("capture", LockUse::OptOut), done())
            .unwrap();
        wait(&jobs, second.id);
        assert!(jobs.get(first.id).is_ok(), "an hour on: kept");
        clock.advance(Duration::from_secs(1));
        let third = jobs
            .submit(spec("capture", LockUse::OptOut), done())
            .unwrap();
        wait(&jobs, third.id);
        let refused = jobs.get(first.id).unwrap_err();
        assert_eq!(
            refused.kind(),
            ErrorKind::NotFound,
            "pruned as a later job ended"
        );
        let kept: Vec<JobId> = jobs
            .list(&JobQuery::all())
            .unwrap()
            .iter()
            .map(|j| j.id)
            .collect();
        assert_eq!(kept, [third.id, second.id]);
        let running = jobs
            .submit(spec("scan", LockUse::OptOut), sleeps())
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY));
        drop(jobs);
        // Opened two hours on: what ended is past the keep, and what was cancelled as the
        // service stopped ended then.
        let later = ManualClock::new(clock.utc().saturating_add(2 * hour));
        let jobs = Jobs::open(scratch.path(), Arc::new(later), Options { keep: hour }).unwrap();
        for id in [second.id, third.id, running.id] {
            assert_eq!(jobs.get(id).unwrap_err().kind(), ErrorKind::NotFound);
        }
    }

    #[test]
    fn a_jobs_own_end_never_prunes_it_however_short_the_keep() {
        // The cutoff is the keep before the end: so whoever waits for a job finds it, until
        // a later one ends.
        let (clock, _scratch, jobs) = keeping(Duration::ZERO);
        let first = jobs
            .submit(spec("move", LockUse::Exclusive), done())
            .unwrap();
        let first = wait(&jobs, first.id);
        assert_eq!(jobs.get(first.id).unwrap(), first);
        clock.advance(Duration::from_nanos(1));
        let later = jobs
            .submit(spec("move", LockUse::Exclusive), done())
            .unwrap();
        let later = wait(&jobs, later.id);
        assert_eq!(
            jobs.list(&JobQuery::all()).unwrap(),
            [later],
            "the first pruned as the later one ended"
        );
    }

    #[test]
    fn every_subscriber_hears_every_event_and_one_gone_is_let_go() {
        let (_clock, _scratch, jobs) = manual();
        let (kept, gone) = (jobs.subscribe(), jobs.subscribe());
        drop(gone);
        let job = jobs
            .submit(spec("capture", LockUse::OptOut), done())
            .unwrap();
        wait(&jobs, job.id);
        assert_eq!(names(&kept, job.id), ["queued", "started", "ended"]);
        assert_eq!(jobs.shared.state().listeners.len(), 1);
    }

    #[test]
    fn a_service_dropped_by_its_own_jobs_work_stops_without_waiting_for_itself() {
        let scratch = Scratch::new();
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let jobs = Arc::new(Jobs::open(scratch.path(), clock.clone(), Options::default()).unwrap());
        let last: Arc<Mutex<Option<Arc<Jobs>>>> = Arc::default();
        let (go, gate) = channel::<()>();
        let (stopped, said) = channel::<()>();
        let job = {
            let last = last.clone();
            jobs.submit(
                spec("scan", LockUse::Exclusive),
                Box::new(move |_| {
                    let _ = gate.recv();
                    // The service's last owner: it stops here, on the job's own thread.
                    let jobs = last.lock().unwrap().take();
                    drop(jobs);
                    let _ = stopped.send(());
                    Ok(JobResult::summary("Stopped its own service"))
                }),
            )
            .unwrap()
        };
        *last.lock().unwrap() = Some(jobs);
        go.send(()).unwrap();
        said.recv_timeout(SAFETY)
            .expect("the service stops without waiting for the thread it stops from");
        // Once that thread has ended, nothing holds the folder.
        let again = until("the folder is let go", || {
            Jobs::open(scratch.path(), clock.clone(), Options::default()).ok()
        });
        let ended = again.get(job.id).unwrap();
        assert_eq!(
            (ended.state, ended.cancel),
            (JobState::Succeeded, Some(CancelReason::Shutdown)),
            "asked to stop as the service stopped, its work ended well"
        );
    }

    #[test]
    fn an_output_after_its_job_has_ended_is_ignored() {
        let (_clock, _scratch, jobs) = manual();
        let events = jobs.subscribe();
        // Refused, so that the job is kept in memory after it ends.
        jobs.refuse_writes(true);
        let job = jobs
            .submit(spec("capture", LockUse::OptOut), done())
            .unwrap();
        let ended = wait(&jobs, job.id);
        jobs.shared
            .apply(job.id, Update::Output(Output::Artifact { id: Uuid::nil() }));
        assert_eq!(jobs.get(job.id).unwrap(), ended);
        assert_eq!(
            names(&events, job.id),
            ["queued", "started", "ended"],
            "nothing told after its end"
        );
        jobs.refuse_writes(false);
    }

    #[test]
    fn a_job_cancelled_before_its_thread_goes_on_never_starts() {
        let (_clock, _scratch, jobs) = manual();
        let held = jobs.shared.held.lock().unwrap();
        let job = jobs
            .submit(spec("stage.jog", LockUse::OptOut), done())
            .unwrap();
        jobs.cancel(job.id, CancelReason::requested("app")).unwrap();
        drop(held);
        let ended = wait(&jobs, job.id);
        assert_eq!(
            (ended.state, ended.started),
            (JobState::Cancelled, None),
            "never run, though its work never looks"
        );
        let error = ended.error.unwrap();
        assert_eq!(error.message, "before it ran: cancelled by app");
    }

    #[test]
    fn a_job_seen_ended_holds_the_lock_no_more() {
        let (_clock, _scratch, jobs) = manual();
        let lock = jobs.lock();
        let (go, gate) = channel::<()>();
        let job = jobs
            .submit(
                spec("capture", LockUse::Exclusive),
                Box::new(move |_| {
                    let _ = gate.recv();
                    Ok(JobResult::summary("Captured"))
                }),
            )
            .unwrap();
        until("the capture holds the lock", || {
            let status = lock.status();
            status.is_held_by(WorkId::Job { id: job.id }).then_some(())
        });
        // Its thread is held once its end is seen, before it goes on.
        let held = jobs.shared.held.lock().unwrap();
        go.send(()).unwrap();
        assert_eq!(wait(&jobs, job.id).state, JobState::Succeeded);
        assert_eq!(
            lock.status().holder,
            None,
            "seen ended, it holds the lock no more"
        );
        drop(held);
    }

    #[test]
    fn a_list_gives_each_job_once_as_it_stands_though_the_history_is_behind() {
        let (clock, _scratch, jobs) = manual();
        let first = jobs
            .submit(spec("capture", LockUse::OptOut), done())
            .unwrap();
        let first = wait(&jobs, first.id);
        let holder = jobs
            .submit(spec("scan", LockUse::Exclusive), sleeps())
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY), "the scan sleeps");
        let next = jobs
            .submit(spec("move", LockUse::Exclusive), sleeps())
            .unwrap();
        assert!(
            clock.wait_for_waiters(2, SAFETY),
            "the move waits for the lock"
        );
        let ids = |query: &JobQuery| -> Vec<JobId> {
            let listed = jobs.list(query).unwrap();
            listed.iter().map(|j| j.id).collect()
        };
        assert_eq!(
            ids(&JobQuery::all()),
            [next.id, holder.id, first.id],
            "once each, in memory or not, newest first"
        );
        // The history takes nothing more: the scan ends and the move starts in memory alone,
        // and the move's record says it is queued still.
        jobs.refuse_writes(true);
        jobs.cancel(holder.id, CancelReason::requested("app"))
            .unwrap();
        assert_eq!(wait(&jobs, holder.id).state, JobState::Cancelled);
        until("the move runs", || {
            (jobs.get(next.id).unwrap().state == JobState::Running).then_some(())
        });
        let other = reader(&jobs);
        assert_eq!(other.get(next.id).unwrap().unwrap().state, JobState::Queued);
        let listed = jobs.list(&JobQuery::all()).unwrap();
        let states: Vec<JobState> = listed.iter().map(|j| j.state).collect();
        assert_eq!(
            states,
            [JobState::Running, JobState::Cancelled, JobState::Succeeded],
            "as each stands"
        );
        // Its record matches, but not the move as it stands: the list reads past it.
        let queued_or_done = JobQuery {
            states: vec![JobState::Queued, JobState::Succeeded],
            ..JobQuery::all()
        };
        assert_eq!(ids(&queued_or_done.at_most(1)), [first.id]);
        jobs.refuse_writes(false);
    }
}
