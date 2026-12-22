//! The jobs' checks: what any [`JobService`] must do, its lock among it. [`all`] runs them;
//! each panics with what went wrong. Their jobs' kinds begin `suite.`.

use super::{NEVER, kind, until};
use crate::cancel::CancelReason;
use crate::job::{Job, JobEvent, JobId, JobResult, JobSpec, JobState, Progress};
use crate::lock::{Claim, LockUse, WorkId};
use crate::service::{JobContext, JobQuery, JobService, Work};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use tetera_core::{Cancel, Error, ErrorKind, MonoTime, Result};
use uuid::Uuid;

/// Every check, each on a fresh service from `make`.
pub fn all(make: &dyn Fn() -> Box<dyn JobService>, net: Duration) {
    a_job_runs_to_its_end_and_tells_it_in_order(&*make(), net);
    an_exclusive_job_excludes_another(&*make(), net);
    an_opt_out_job_runs_beside_an_exclusive_one(&*make(), net);
    a_job_waiting_for_the_lock_is_cancelled_at_once(&*make(), net);
    a_running_job_is_cancelled_with_its_reason(&*make(), net);
    a_failed_job_lets_the_lock_go(&*make(), net);
    a_job_takes_the_lock_as_itself(&*make(), net);
    refusals_name_what_is_wrong(&*make(), net);
}

fn spec(kind: &str, lock: LockUse) -> JobSpec {
    JobSpec::new(
        format!("suite.{kind}"),
        format!("The suite's {kind}"),
        "suite",
        lock,
    )
}

fn work(id: JobId) -> WorkId {
    WorkId::Job { id }
}

/// Where a job's work waits until the check opens it, or drops it: a check that fails
/// lets its jobs end.
struct Gate(Cancel);

impl Gate {
    fn new() -> Self {
        Self(Cancel::new())
    }

    fn open(&self) {
        self.0.cancel();
    }

    /// Work that waits at the gate, unless its job is cancelled, then gives `result`.
    fn work(&self, result: JobResult) -> Work {
        let open = self.0.clone();
        Box::new(move |ctx| {
            wait_at(ctx, &open)?;
            Ok(result)
        })
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.open();
    }
}

/// Waits on the job's clock until `open` is cancelled, or the job is.
fn wait_at(ctx: &JobContext, open: &Cancel) -> Result<()> {
    let wake = Cancel::new();
    let _opened = open.on_cancel({
        let wake = wake.clone();
        move || wake.cancel()
    });
    let _cancelled = ctx.cancel().as_cancel().on_cancel({
        let wake = wake.clone();
        move || wake.cancel()
    });
    let _ = ctx.clock().wait_until(MonoTime::MAX, &wake);
    ctx.check()
}

fn submit(jobs: &dyn JobService, spec: JobSpec, work: Work) -> Job {
    let kind = spec.kind.clone();
    jobs.submit(spec, work)
        .unwrap_or_else(|e| panic!("submitting {kind}: {e}"))
}

fn ended(jobs: &dyn JobService, net: Duration, job: &Job, what: &str) -> Job {
    jobs.wait(job.id, net, &Cancel::new())
        .unwrap_or_else(|e| panic!("{what}: {e}"))
}

fn running(jobs: &dyn JobService, net: Duration, job: &Job) {
    until(&format!("{} runs", job.spec.kind), net, || {
        (jobs.get(job.id).ok()?.state == JobState::Running).then_some(())
    });
}

/// What `job`'s events among `events` were, by name.
fn told(events: &Receiver<JobEvent>, job: JobId) -> Vec<&'static str> {
    let name = |e: &JobEvent| match e {
        JobEvent::Queued { .. } => "queued",
        JobEvent::Started { .. } => "started",
        JobEvent::Progress { .. } => "progress",
        JobEvent::Output { .. } => "output",
        JobEvent::Cancelling { .. } => "cancelling",
        JobEvent::Ended { .. } => "ended",
    };
    events
        .try_iter()
        .filter(|e| e.id() == job)
        .map(|e| name(&e))
        .collect()
}

/// A job goes from queued, to running, to succeeded, with its progress and its result; it is
/// listed while active, and after; and its events come in order, the last sent by the time it
/// is seen ended.
pub fn a_job_runs_to_its_end_and_tells_it_in_order(jobs: &dyn JobService, net: Duration) {
    let events = jobs.subscribe();
    let dataset = Uuid::now_v7();
    let gate = Gate::new();
    let open = gate.0.clone();
    let asked = spec("capture", LockUse::OptOut);
    let job = submit(
        jobs,
        asked.clone(),
        Box::new(move |ctx| {
            wait_at(ctx, &open)?;
            ctx.progress(Progress::new("half").with_fraction(0.5).in_phase("taking"));
            ctx.dataset(dataset);
            Ok(JobResult::summary("Captured").with_output(serde_json::json!(7)))
        }),
    );
    assert_eq!(
        (job.state, &job.spec),
        (JobState::Queued, &asked),
        "queued as it was asked"
    );
    running(jobs, net, &job);
    let active = jobs.list(&JobQuery::active()).expect("the active jobs");
    assert!(
        active.iter().any(|j| j.id == job.id),
        "a running job is active"
    );
    gate.open();
    let done = ended(jobs, net, &job, "the job, once its gate opens");
    assert_eq!(
        done.state,
        JobState::Succeeded,
        "it succeeds: {:?}",
        done.error
    );
    let result = done
        .result
        .clone()
        .expect("a job that succeeded has its result");
    assert_eq!(
        (result.datasets, result.summary.as_str(), result.output),
        (vec![dataset], "Captured", serde_json::json!(7)),
        "the result is what the work recorded and returned"
    );
    let p = &done.progress;
    assert_eq!(
        (p.fraction, p.message.as_str(), p.phase.as_deref()),
        (Some(1.0), "half", Some("taking")),
        "all the way, with what the work said last"
    );
    let started = done.started.expect("when it started");
    assert!(
        done.submitted <= started && Some(started) <= done.ended,
        "in time order: {done:?}"
    );
    assert_eq!(
        jobs.get(job.id).ok(),
        Some(done.clone()),
        "get gives it as wait did"
    );
    let active = jobs.list(&JobQuery::active()).expect("the active jobs");
    assert!(
        !active.iter().any(|j| j.id == job.id),
        "an ended job isn't active"
    );
    let newest = jobs.list(&JobQuery::all().of_kind("suite.capture").at_most(1));
    assert_eq!(newest.ok(), Some(vec![done]), "listed by its kind");
    let names = told(&events, job.id);
    let expected = ["queued", "started", "progress", "output", "ended"];
    assert_eq!(
        names, expected,
        "its events, in order, all sent once it is seen ended"
    );
}

/// An exclusive job holds the lock while it runs; another is queued, waiting for the lock,
/// and runs once the first has ended. An action outside any job is refused meanwhile.
pub fn an_exclusive_job_excludes_another(jobs: &dyn JobService, net: Duration) {
    let lock = jobs.lock();
    let gate = Gate::new();
    let a = submit(
        jobs,
        spec("scan", LockUse::Exclusive),
        gate.work(JobResult::default()),
    );
    running(jobs, net, &a);
    let status = lock.status();
    assert!(
        status.is_held_by(work(a.id)),
        "A, exclusive and running, holds the lock: {status:?}"
    );
    let ran = Arc::new(AtomicBool::new(false));
    let b = submit(jobs, spec("move", LockUse::Exclusive), {
        let ran = ran.clone();
        Box::new(move |_| {
            ran.store(true, Ordering::SeqCst);
            Ok(JobResult::default())
        })
    });
    until("B waits for the lock", net, || {
        lock.status().is_waiting(work(b.id)).then_some(())
    });
    // The point the service promises: B waits for the lock, so it is queued, not run.
    let state = jobs.get(b.id).map(|j| j.state).ok();
    assert_eq!(
        state,
        Some(JobState::Queued),
        "B is queued while A holds the lock"
    );
    assert!(
        !ran.load(Ordering::SeqCst),
        "B's work hasn't run while A holds the lock"
    );
    let action = Claim::action("suite.move", "A move", "suite");
    let refused = kind(lock.acquire(&action, Duration::ZERO, &Cancel::new()));
    assert_eq!(
        refused,
        Some(ErrorKind::Busy),
        "an action can't take the lock A holds"
    );
    gate.open();
    assert_eq!(
        ended(jobs, net, &a, "A").state,
        JobState::Succeeded,
        "A succeeds"
    );
    assert_eq!(
        ended(jobs, net, &b, "B, once A ended").state,
        JobState::Succeeded,
        "B succeeds"
    );
    assert!(ran.load(Ordering::SeqCst), "B's work ran once A had ended");
    assert_eq!(lock.status().holder, None, "free once both have ended");
}

/// An opt-out job takes no lock: it runs, and ends, while an exclusive job holds the lock.
pub fn an_opt_out_job_runs_beside_an_exclusive_one(jobs: &dyn JobService, net: Duration) {
    let lock = jobs.lock();
    let gate = Gate::new();
    let a = submit(
        jobs,
        spec("scan", LockUse::Exclusive),
        gate.work(JobResult::default()),
    );
    running(jobs, net, &a);
    let jog = submit(
        jobs,
        spec("jog", LockUse::OptOut),
        Box::new(|_| Ok(JobResult::summary("Jogged"))),
    );
    let done = until("the opt-out job ends", net, || {
        assert!(
            !lock.status().is_waiting(work(jog.id)),
            "an opt-out job waits for the lock"
        );
        jobs.get(jog.id).ok().filter(|j| j.state.is_ended())
    });
    assert_eq!(
        done.state,
        JobState::Succeeded,
        "it runs while A holds the lock: {:?}",
        done.error
    );
    assert!(
        lock.status().is_held_by(work(a.id)),
        "A holds the lock still"
    );
    assert_eq!(
        jobs.get(a.id).map(|j| j.state).ok(),
        Some(JobState::Running),
        "A runs on"
    );
    gate.open();
    assert_eq!(ended(jobs, net, &a, "A").state, JobState::Succeeded);
}

/// A job waiting for the lock ends at once when cancelled, never run, with its reason; the
/// holder runs on, holding the lock.
pub fn a_job_waiting_for_the_lock_is_cancelled_at_once(jobs: &dyn JobService, net: Duration) {
    let lock = jobs.lock();
    let gate = Gate::new();
    let a = submit(
        jobs,
        spec("scan", LockUse::Exclusive),
        gate.work(JobResult::default()),
    );
    running(jobs, net, &a);
    let ran = Arc::new(AtomicBool::new(false));
    let b = submit(jobs, spec("move", LockUse::Exclusive), {
        let ran = ran.clone();
        Box::new(move |_| {
            ran.store(true, Ordering::SeqCst);
            Ok(JobResult::default())
        })
    });
    until("B waits for the lock", net, || {
        lock.status().is_waiting(work(b.id)).then_some(())
    });
    let reason = CancelReason::requested("the suite");
    let asked = jobs.cancel(b.id, reason.clone()).expect("cancelling B");
    assert_eq!(
        asked.cancel.as_ref(),
        Some(&reason),
        "the cancel is recorded as it returns"
    );
    let b = ended(
        jobs,
        net,
        &b,
        "a job waiting for the lock ends at once once cancelled",
    );
    assert_eq!(
        b.state,
        JobState::Cancelled,
        "B is cancelled: {:?}",
        b.error
    );
    assert!(
        b.started.is_none() && !ran.load(Ordering::SeqCst),
        "B never ran"
    );
    let error = b.error.clone().expect("why B ended");
    assert_eq!(error.kind, ErrorKind::Cancelled, "{error:?}");
    assert!(
        error.message.contains("cancelled by the suite"),
        "with its reason: {error:?}"
    );
    let status = lock.status();
    assert!(
        status.is_held_by(work(a.id)) && !status.is_waiting(work(b.id)),
        "A holds the lock still, and B waits no more: {status:?}"
    );
    assert_eq!(
        jobs.get(a.id).map(|j| j.state).ok(),
        Some(JobState::Running),
        "A runs on"
    );
    gate.open();
    assert_eq!(ended(jobs, net, &a, "A").state, JobState::Succeeded);
}

/// A running job asked to stop ends cancelled when its work next checks, keeping the
/// reason; `Cancelling` is told before `Ended`; an ended job can't be cancelled.
pub fn a_running_job_is_cancelled_with_its_reason(jobs: &dyn JobService, net: Duration) {
    let events = jobs.subscribe();
    let job = submit(
        jobs,
        spec("scan", LockUse::Exclusive),
        Box::new(|ctx| {
            ctx.sleep(NEVER)?;
            Ok(JobResult::default())
        }),
    );
    running(jobs, net, &job);
    let reason = CancelReason::requested("the suite");
    jobs.cancel(job.id, reason.clone())
        .expect("cancelling a running job");
    let done = ended(jobs, net, &job, "a running job, once cancelled");
    assert_eq!(done.state, JobState::Cancelled, "{:?}", done.error);
    assert_eq!(
        done.cancel.as_ref(),
        Some(&reason),
        "the job keeps the reason it was cancelled for"
    );
    let error = done.error.clone().expect("why it ended");
    assert_eq!(error.kind, ErrorKind::Cancelled, "{error:?}");
    assert!(
        error.message.contains(&reason.to_string()),
        "saying why: {error:?}"
    );
    assert_eq!(
        jobs.lock().status().holder,
        None,
        "a job seen ended holds the lock no more"
    );
    let names = told(&events, job.id);
    assert_eq!(
        names,
        ["queued", "started", "cancelling", "ended"],
        "told in order"
    );
    let again = kind(jobs.cancel(job.id, reason));
    assert_eq!(
        again,
        Some(ErrorKind::InvalidArgument),
        "an ended job can't be cancelled"
    );
}

/// A job whose work fails, or panics, ends failed with why, and holds the lock no more.
pub fn a_failed_job_lets_the_lock_go(jobs: &dyn JobService, net: Duration) {
    let lock = jobs.lock();
    let fails: Work = Box::new(|_: &JobContext| Err(Error::hardware("the stage stalled")));
    let panics: Work = Box::new(|_: &JobContext| panic!("the suite's own panic"));
    let cases = [
        (fails, ErrorKind::Hardware, "the stage stalled"),
        (panics, ErrorKind::Internal, "the suite's own panic"),
    ];
    for (failing, expected, says) in cases {
        let job = submit(jobs, spec("move", LockUse::Exclusive), failing);
        let done = ended(jobs, net, &job, "a failing job");
        let error = done.error.clone().expect("why it failed");
        assert_eq!(
            (done.state, error.kind),
            (JobState::Failed, expected),
            "{error:?}"
        );
        assert!(error.message.contains(says), "saying why: {error:?}");
        let status = lock.status();
        assert_eq!(
            status.holder, None,
            "a failed job holds the lock no more: {status:?}"
        );
    }
}

/// A job takes the lock as itself: an exclusive job takes it again at once, and an opt-out
/// one holds it for a part of its run.
pub fn a_job_takes_the_lock_as_itself(jobs: &dyn JobService, net: Duration) {
    let lock = jobs.lock();
    let (tx, rx) = channel();
    let scan = submit(
        jobs,
        spec("scan", LockUse::Exclusive),
        Box::new(move |ctx| {
            let _ = tx.send(ctx.hold(Duration::ZERO).map(drop));
            Ok(JobResult::default())
        }),
    );
    let again = rx
        .recv_timeout(net)
        .expect("the scan says whether it took the lock again");
    if let Err(e) = again {
        panic!("an exclusive job takes the lock it holds again at once: {e}");
    }
    ended(jobs, net, &scan, "the scan");
    let gate = Gate::new();
    let open = gate.0.clone();
    let (tx, rx) = channel();
    let sequence = submit(
        jobs,
        spec("sequence", LockUse::OptOut),
        Box::new(move |ctx| {
            let held = ctx.hold(net)?;
            let _ = tx.send(());
            wait_at(ctx, &open)?;
            drop(held);
            Ok(JobResult::default())
        }),
    );
    rx.recv_timeout(net)
        .expect("an opt-out job holds the lock for a part of its run");
    assert!(lock.status().is_held_by(work(sequence.id)), "as itself");
    gate.open();
    assert_eq!(
        ended(jobs, net, &sequence, "the sequence").state,
        JobState::Succeeded
    );
    assert_eq!(lock.status().holder, None, "free once it has let go");
}

/// What doesn't exist is `NotFound`; a spec with problems is refused, naming them, and
/// nothing is queued; a wait cancelled is `Cancelled`, and one past its timeout `Timeout`.
pub fn refusals_name_what_is_wrong(jobs: &dyn JobService, net: Duration) {
    let nobody = JobId::new();
    for (what, refused) in [
        ("get", kind(jobs.get(nobody))),
        (
            "cancel",
            kind(jobs.cancel(nobody, CancelReason::requested("the suite"))),
        ),
        (
            "wait",
            kind(jobs.wait(nobody, Duration::ZERO, &Cancel::new())),
        ),
    ] {
        assert_eq!(refused, Some(ErrorKind::NotFound), "{what} for no job");
    }
    let bad = JobSpec::new("Suite Bad", " ", "suite", LockUse::OptOut);
    match jobs.submit(bad.clone(), Box::new(|_| Ok(JobResult::default()))) {
        Ok(job) => panic!("a spec with problems is refused, not queued as {}", job.id),
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
            assert_eq!(
                e.message(),
                bad.problems().join("; "),
                "naming every problem"
            );
        }
    }
    let listed = jobs.list(&JobQuery::all()).expect("every job");
    assert!(
        listed.iter().all(|j| j.spec != bad),
        "nothing queued for it"
    );
    let gate = Gate::new();
    let job = submit(
        jobs,
        spec("capture", LockUse::OptOut),
        gate.work(JobResult::default()),
    );
    running(jobs, net, &job);
    let cancelled = Cancel::new();
    cancelled.cancel();
    let waited = kind(jobs.wait(job.id, net, &cancelled));
    assert_eq!(
        waited,
        Some(ErrorKind::Cancelled),
        "a cancelled wait for a running job"
    );
    let waited = kind(jobs.wait(job.id, Duration::ZERO, &Cancel::new()));
    assert_eq!(waited, Some(ErrorKind::Timeout), "a wait past its timeout");
    gate.open();
    assert_eq!(ended(jobs, net, &job, "the job").state, JobState::Succeeded);
}

#[cfg(test)]
mod tests {
    //! The suite's own tests: a service flawed on purpose, in one way for each check, fails
    //! it.
    use super::*;
    use crate::contract::WAIT;
    use crate::contract::lock::tests::{Flaw as LockFlaw, NET, flawed};
    use crate::fake::FakeJobService;
    use crate::lock::InstrumentLock;
    use tetera_core::SystemClock;

    /// What is wrong with a flawed service.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Flaw {
        /// It forgets a job's result.
        ForgetsResult,
        /// It runs exclusive jobs without the lock.
        IgnoresTheLock,
        /// Its opt-out jobs take the lock.
        OptOutsTakeTheLock,
        /// It cancels for a reason of its own.
        LosesTheReason,
        /// A job that fails keeps the lock.
        KeepsTheLockOnFailure,
        /// It takes a spec with problems.
        AcceptsBadSpecs,
    }

    /// The fake service, with a flaw.
    #[derive(Debug)]
    struct Flawed {
        jobs: FakeJobService,
        flaw: Flaw,
    }

    impl Flawed {
        fn forget(&self, mut job: Job) -> Job {
            if self.flaw == Flaw::ForgetsResult {
                job.result = None;
            }
            job
        }
    }

    impl JobService for Flawed {
        fn submit(&self, mut spec: JobSpec, work: Work) -> Result<Job> {
            let work: Work = match self.flaw {
                Flaw::IgnoresTheLock => {
                    spec.lock = LockUse::OptOut;
                    work
                }
                Flaw::OptOutsTakeTheLock => {
                    spec.lock = LockUse::Exclusive;
                    work
                }
                Flaw::AcceptsBadSpecs if spec.check().is_err() => {
                    spec = JobSpec::new("suite.bad", "Untitled", "suite", spec.lock);
                    work
                }
                Flaw::KeepsTheLockOnFailure => Box::new(move |ctx| {
                    let returned = work(ctx);
                    if returned.is_err() {
                        std::mem::forget(ctx.hold(Duration::ZERO));
                    }
                    returned
                }),
                _ => work,
            };
            self.jobs.submit(spec, work)
        }

        fn get(&self, id: JobId) -> Result<Job> {
            self.jobs.get(id).map(|j| self.forget(j))
        }

        fn list(&self, query: &JobQuery) -> Result<Vec<Job>> {
            self.jobs.list(query)
        }

        fn cancel(&self, id: JobId, reason: CancelReason) -> Result<Job> {
            let reason = match self.flaw {
                Flaw::LosesTheReason => CancelReason::Shutdown,
                _ => reason,
            };
            self.jobs.cancel(id, reason)
        }

        fn wait(&self, id: JobId, timeout: Duration, cancel: &Cancel) -> Result<Job> {
            self.jobs.wait(id, timeout, cancel).map(|j| self.forget(j))
        }

        fn subscribe(&self) -> Receiver<JobEvent> {
            self.jobs.subscribe()
        }

        fn lock(&self) -> Arc<dyn InstrumentLock> {
            self.jobs.lock()
        }
    }

    fn flawed_service(flaw: Flaw) -> Flawed {
        Flawed {
            jobs: FakeJobService::new(Arc::new(SystemClock::new())),
            flaw,
        }
    }

    /// The fake service, its lock flawed.
    fn with_lock(flaw: LockFlaw) -> FakeJobService {
        FakeJobService::with_lock(Arc::new(SystemClock::new()), Arc::new(flawed(flaw)))
    }

    #[test]
    #[should_panic(expected = "a job that succeeded has its result")]
    fn a_service_that_forgets_results_fails() {
        a_job_runs_to_its_end_and_tells_it_in_order(&flawed_service(Flaw::ForgetsResult), WAIT);
    }

    #[test]
    #[should_panic(expected = "A, exclusive and running, holds the lock")]
    fn a_service_that_ignores_the_lock_fails() {
        an_exclusive_job_excludes_another(&flawed_service(Flaw::IgnoresTheLock), WAIT);
    }

    #[test]
    #[should_panic(expected = "an opt-out job waits for the lock")]
    fn a_service_whose_opt_outs_take_the_lock_fails() {
        an_opt_out_job_runs_beside_an_exclusive_one(
            &flawed_service(Flaw::OptOutsTakeTheLock),
            WAIT,
        );
    }

    #[test]
    #[should_panic(expected = "ends at once once cancelled")]
    fn a_service_whose_lock_wait_ignores_its_cancel_fails() {
        a_job_waiting_for_the_lock_is_cancelled_at_once(&with_lock(LockFlaw::DeafWait), NET);
    }

    #[test]
    #[should_panic(expected = "the job keeps the reason it was cancelled for")]
    fn a_service_that_loses_the_reason_fails() {
        a_running_job_is_cancelled_with_its_reason(&flawed_service(Flaw::LosesTheReason), WAIT);
    }

    #[test]
    #[should_panic(expected = "a failed job holds the lock no more")]
    fn a_service_whose_failed_jobs_keep_the_lock_fails() {
        a_failed_job_lets_the_lock_go(&flawed_service(Flaw::KeepsTheLockOnFailure), WAIT);
    }

    #[test]
    #[should_panic(expected = "an exclusive job takes the lock it holds again at once")]
    fn a_service_whose_lock_isnt_reentrant_fails() {
        a_job_takes_the_lock_as_itself(&with_lock(LockFlaw::NotReentrant), WAIT);
    }

    #[test]
    #[should_panic(expected = "a spec with problems is refused")]
    fn a_service_that_accepts_bad_specs_fails() {
        refusals_name_what_is_wrong(&flawed_service(Flaw::AcceptsBadSpecs), WAIT);
    }
}
