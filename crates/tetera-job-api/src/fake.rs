//! [`FakeJobService`]: a [`JobService`] for tests, every job on a thread of its own, the
//! exclusive ones serialised by the instrument lock, its history in memory. All its time
//! comes from its clock, so a test on a [`ManualClock`](tetera_core::ManualClock) drives it
//! step by step.

use crate::cancel::{CancelReason, CancelToken};
use crate::job::{Ending, Job, JobEvent, JobId, JobSpec};
use crate::lock::{Claim, FairLock, InstrumentLock, LockUse, WorkId};
use crate::service::{JobContext, JobQuery, JobService, Update, Work};
use crate::{Listeners, locked};
use std::collections::BTreeMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, Result};

/// A job service for tests: each job runs on a thread of its own, an exclusive one once it
/// holds the lock, and every job stays in memory after it ends. Dropping it stops it.
pub struct FakeJobService {
    shared: Arc<Shared>,
}

struct Shared {
    clock: Arc<dyn Clock>,
    lock: Arc<dyn InstrumentLock>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    jobs: BTreeMap<JobId, Entry>,
    listeners: Listeners<JobEvent>,
    threads: Vec<JoinHandle<()>>,
    stopping: bool,
}

struct Entry {
    job: Job,
    cancel: CancelToken,
    /// Cancelled once the job has ended, to wake the waits for it.
    ended: Cancel,
}

impl FakeJobService {
    /// A service on `clock`, with a [`FairLock`] on the same clock.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        let lock = Arc::new(FairLock::new(clock.clone()));
        Self::with_lock(clock, lock)
    }

    /// A service on `clock`, its exclusive jobs holding `lock`.
    pub fn with_lock(clock: Arc<dyn Clock>, lock: Arc<dyn InstrumentLock>) -> Self {
        Self {
            shared: Arc::new(Shared {
                clock,
                lock,
                state: Mutex::default(),
            }),
        }
    }

    /// Stops: every job not yet ended is cancelled, for [`CancelReason::Shutdown`], and its
    /// thread waited for; a job submitted from now is refused as `Busy`. Not from a job's
    /// own work, which would wait for itself.
    pub fn stop(&self) {
        let (tokens, threads) = {
            let mut state = locked(&self.shared.state);
            state.stopping = true;
            let tokens: Vec<_> = state
                .jobs
                .values()
                .filter(|e| !e.job.state.is_ended())
                .map(|e| (e.job.id, e.cancel.clone()))
                .collect();
            (tokens, std::mem::take(&mut state.threads))
        };
        for (id, _) in &tokens {
            self.shared.ask_to_cancel(*id, CancelReason::Shutdown);
        }
        for (_, token) in tokens {
            token.cancel(CancelReason::Shutdown);
        }
        for thread in threads {
            let _ = thread.join();
        }
    }
}

impl Shared {
    fn tell(state: &mut State, event: JobEvent) {
        state.listeners.send(&event);
    }

    /// Records that `id` is asked to stop, and tells; whether it is the first time.
    fn ask_to_cancel(&self, id: JobId, reason: CancelReason) -> bool {
        let mut state = locked(&self.state);
        let Some(entry) = state.jobs.get_mut(&id) else {
            return false;
        };
        if !entry.job.ask_to_cancel(reason.clone()) {
            return false;
        }
        let at = self.clock.stamp();
        Self::tell(&mut state, JobEvent::Cancelling { id, reason, at });
        true
    }

    /// Starts `id`, unless it was asked to stop first: then it doesn't start, and the reason it
    /// was asked for is given back. `stop` records that every job is asked to stop before it
    /// cancels their tokens, one by one: a job that takes the lock between the two, as the job
    /// ahead of it lets go, still never starts.
    fn start(&self, id: JobId) -> Option<CancelReason> {
        let mut state = locked(&self.state);
        let at = self.clock.stamp();
        let entry = state.jobs.get_mut(&id)?;
        if let Some(reason) = &entry.job.cancel {
            return Some(reason.clone());
        }
        entry.job.start(at.utc);
        Self::tell(&mut state, JobEvent::Started { id, at });
        None
    }

    fn apply(&self, id: JobId, update: Update) {
        let mut state = locked(&self.state);
        let Some(entry) = state.jobs.get_mut(&id) else {
            return;
        };
        entry.job.apply(&update);
        let event = match update {
            Update::Progress(_) => JobEvent::Progress {
                id,
                progress: entry.job.progress.clone(),
            },
            Update::Output(output) => JobEvent::Output { id, output },
        };
        Self::tell(&mut state, event);
    }

    /// Ends `id` as `ending` says, tells, then wakes the waits for it: so whoever sees it
    /// ended has had its `Ended` event.
    fn end(&self, id: JobId, ending: Ending) {
        let ended = {
            let mut state = locked(&self.state);
            let at = self.clock.utc();
            let Some(entry) = state.jobs.get_mut(&id) else {
                return;
            };
            entry.job.end(ending, at);
            let job = Box::new(entry.job.clone());
            let ended = entry.ended.clone();
            Self::tell(&mut state, JobEvent::Ended { job });
            ended
        };
        ended.cancel();
    }

    /// A job's thread: the lock for an exclusive job, then its work, then its end. The lock
    /// is let go before the job ends, so a job seen ended holds it no more.
    fn run(self: &Arc<Self>, job: &Job, cancel: CancelToken, work: Work) {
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

impl JobService for FakeJobService {
    fn submit(&self, spec: JobSpec, work: Work) -> Result<Job> {
        spec.check()?;
        let shared = &self.shared;
        let mut state = locked(&shared.state);
        if state.stopping {
            return Err(Error::busy("the job service is stopping"));
        }
        let job = Job::queued(JobId::new(), spec, shared.clock.utc());
        let cancel = CancelToken::new();
        state.jobs.insert(
            job.id,
            Entry {
                job: job.clone(),
                cancel: cancel.clone(),
                ended: Cancel::new(),
            },
        );
        Shared::tell(
            &mut state,
            JobEvent::Queued {
                job: Box::new(job.clone()),
            },
        );
        state.threads.retain(|t| !t.is_finished());
        let thread = std::thread::Builder::new()
            .name(format!("job {}", job.id))
            .spawn({
                let (shared, job) = (Arc::clone(shared), job.clone());
                move || shared.run(&job, cancel, work)
            });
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
        locked(&self.shared.state)
            .jobs
            .get(&id)
            .map(|e| e.job.clone())
            .ok_or_else(|| Error::not_found(format!("no job {id}")))
    }

    fn list(&self, query: &JobQuery) -> Result<Vec<Job>> {
        let state = locked(&self.shared.state);
        let jobs = state.jobs.values().rev().map(|e| &e.job);
        let matching = jobs.filter(|job| query.matches(job)).cloned();
        Ok(matching.take(query.limit.unwrap_or(usize::MAX)).collect())
    }

    fn cancel(&self, id: JobId, reason: CancelReason) -> Result<Job> {
        let token = {
            let state = locked(&self.shared.state);
            let entry = state
                .jobs
                .get(&id)
                .ok_or_else(|| Error::not_found(format!("no job {id}")))?;
            if entry.job.state.is_ended() {
                return Err(Error::invalid_argument(format!(
                    "job {id} has ended: {}",
                    entry.job.state.name()
                )));
            }
            entry.cancel.clone()
        };
        // Recorded and told before the token wakes the work, so `Cancelling` comes before
        // `Ended`, and the job ends with its reason.
        self.shared.ask_to_cancel(id, reason.clone());
        token.cancel(reason);
        self.get(id)
    }

    fn wait(&self, id: JobId, timeout: Duration, cancel: &Cancel) -> Result<Job> {
        let clock = &self.shared.clock;
        let deadline = clock.now().saturating_add(timeout);
        loop {
            let ended = {
                let state = locked(&self.shared.state);
                let entry = state
                    .jobs
                    .get(&id)
                    .ok_or_else(|| Error::not_found(format!("no job {id}")))?;
                if entry.job.state.is_ended() {
                    return Ok(entry.job.clone());
                }
                entry.ended.clone()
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
        locked(&self.shared.state).listeners.subscribe()
    }

    fn lock(&self) -> Arc<dyn InstrumentLock> {
        self.shared.lock.clone()
    }
}

impl Drop for FakeJobService {
    fn drop(&mut self) {
        self.stop();
    }
}

impl fmt::Debug for FakeJobService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = locked(&self.shared.state);
        f.debug_struct("FakeJobService")
            .field("jobs", &state.jobs.len())
            .field("stopping", &state.stopping)
            .field("lock", &self.shared.lock)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract;
    use crate::job::{JobResult, JobState, Progress};
    use tetera_core::{ErrorKind, ManualClock, SystemClock, UtcTime};
    use uuid::Uuid;

    const SAFETY: Duration = Duration::from_secs(30);
    const NEVER: Duration = Duration::from_secs(3_600);

    fn manual() -> (ManualClock, FakeJobService) {
        let clock = ManualClock::default();
        (clock.clone(), FakeJobService::new(Arc::new(clock)))
    }

    fn spec(kind: &str, lock: LockUse) -> JobSpec {
        JobSpec::new(kind, format!("A {kind}"), "test", lock)
    }

    fn wait(jobs: &FakeJobService, id: JobId) -> Job {
        jobs.wait(id, NEVER, &Cancel::new()).unwrap()
    }

    #[test]
    fn the_fake_passes_the_suite() {
        contract::all(
            &|| Box::new(FakeJobService::new(Arc::new(SystemClock::new()))),
            contract::WAIT,
        );
    }

    #[test]
    fn a_jobs_times_come_from_its_clock_and_its_work_sleeps_on_it() {
        let (clock, jobs) = manual();
        clock.advance(Duration::from_secs(10));
        let job = jobs
            .submit(
                spec("capture", LockUse::Exclusive),
                Box::new(|ctx| {
                    ctx.sleep(Duration::from_secs(5))?;
                    ctx.progress(Progress::new("taken").with_items(1, Some(1)));
                    Ok(JobResult::summary("One frame"))
                }),
            )
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY), "it sleeps");
        assert_eq!(jobs.get(job.id).unwrap().state, JobState::Running);
        clock.advance(Duration::from_secs(5));
        let done = wait(&jobs, job.id);
        let at = |s| Some(UtcTime::UNIX_EPOCH.saturating_add(Duration::from_secs(s)));
        assert_eq!(
            (Some(done.submitted), done.started, done.ended),
            (at(10), at(10), at(15))
        );
        assert_eq!(done.state, JobState::Succeeded);
        assert!(format!("{jobs:?}").contains("FakeJobService"));
    }

    #[test]
    fn a_wait_for_a_job_ends_at_its_timeout_on_the_clock() {
        let (clock, jobs) = manual();
        let job = jobs
            .submit(
                spec("scan", LockUse::OptOut),
                Box::new(|ctx| {
                    ctx.sleep(NEVER)?;
                    Ok(JobResult::default())
                }),
            )
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY));
        std::thread::scope(|s| {
            let waiter = s.spawn(|| jobs.wait(job.id, Duration::from_secs(2), &Cancel::new()));
            assert!(clock.wait_for_waiters(2, SAFETY));
            clock.advance(Duration::from_secs(2));
            let err = waiter.join().unwrap().unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Timeout);
            assert!(
                err.message().ends_with("was still running after 2s"),
                "{err}"
            );
        });
    }

    #[test]
    fn stopping_cancels_every_job_for_shutdown_and_refuses_new_ones() {
        let (clock, jobs) = manual();
        let sleeps = || -> Work {
            Box::new(|ctx| {
                ctx.sleep(NEVER)?;
                Ok(JobResult::default())
            })
        };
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
        jobs.stop();
        for (id, started) in [(running.id, true), (queued.id, false)] {
            let job = jobs.get(id).unwrap();
            assert_eq!(job.state, JobState::Cancelled);
            assert_eq!(job.cancel, Some(CancelReason::Shutdown));
            assert_eq!(job.started.is_some(), started);
            assert!(
                job.error
                    .unwrap()
                    .message
                    .contains("the job service is stopping")
            );
        }
        let refused = jobs
            .submit(spec("move", LockUse::OptOut), sleeps())
            .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Busy);
        assert_eq!(jobs.lock().status(), crate::LockStatus::default());
    }

    #[test]
    fn a_job_asked_to_stop_before_it_runs_never_starts_though_it_takes_the_lock() {
        let (clock, jobs) = manual();
        let sleeps = || -> Work {
            Box::new(|ctx| {
                ctx.sleep(NEVER)?;
                Ok(JobResult::default())
            })
        };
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
        // The move is asked to stop, as `stop` asks first, its token not yet cancelled: then
        // the scan lets go of the lock, and the move takes it.
        let asked = CancelReason::requested("app");
        assert!(jobs.shared.ask_to_cancel(queued.id, asked.clone()));
        let token = locked(&jobs.shared.state).jobs[&queued.id].cancel.clone();
        let events = jobs.subscribe();
        jobs.cancel(running.id, asked.clone()).unwrap();
        let ended = loop {
            match events.recv_timeout(SAFETY) {
                Ok(JobEvent::Started { id, .. }) if id == queued.id => {
                    token.cancel(asked.clone());
                    panic!("the move started, though it was asked to stop before it ran");
                }
                Ok(JobEvent::Ended { job }) if job.id == queued.id => break *job,
                Ok(_) => {}
                Err(e) => panic!("the move didn't end: {e}"),
            }
        };
        assert_eq!(ended.state, JobState::Cancelled, "{:?}", ended.error);
        assert_eq!(ended.started, None);
        assert_eq!(ended.cancel, Some(asked));
        let error = ended.error.unwrap();
        assert!(error.message.contains("cancelled by app"), "{error:?}");
        assert_eq!(jobs.lock().status(), crate::LockStatus::default());
    }

    #[test]
    fn a_job_cancelled_part_way_keeps_the_datasets_it_made() {
        let (clock, jobs) = manual();
        let (first, second) = (Uuid::now_v7(), Uuid::now_v7());
        let job = jobs
            .submit(
                spec("burst", LockUse::Exclusive),
                Box::new(move |ctx| {
                    ctx.dataset(first);
                    ctx.sleep(Duration::from_secs(1))?;
                    ctx.dataset(second);
                    ctx.sleep(Duration::from_secs(1))?;
                    Ok(JobResult::summary("never"))
                }),
            )
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY));
        clock.advance(Duration::from_secs(1));
        assert!(clock.wait_for_waiters(1, SAFETY));
        assert_eq!(
            jobs.get(job.id).unwrap().result.unwrap().datasets,
            [first, second]
        );
        jobs.cancel(job.id, CancelReason::requested("app")).unwrap();
        let ended = wait(&jobs, job.id);
        assert_eq!(ended.state, JobState::Cancelled);
        let result = ended.result.unwrap();
        assert_eq!(
            (result.datasets, result.summary),
            (vec![first, second], String::new())
        );
    }

    #[test]
    fn every_subscriber_hears_every_event_and_one_gone_is_let_go() {
        let (_, jobs) = manual();
        let (kept, gone) = (jobs.subscribe(), jobs.subscribe());
        drop(gone);
        let job = jobs
            .submit(
                spec("capture", LockUse::OptOut),
                Box::new(|_| Ok(JobResult::default())),
            )
            .unwrap();
        wait(&jobs, job.id);
        assert_eq!(kept.try_iter().count(), 3, "queued, started, ended");
        assert_eq!(locked(&jobs.shared.state).listeners.len(), 1);
    }
}
