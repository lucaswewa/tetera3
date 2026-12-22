//! The history survives a restart: each job as it ended, with what it left, why it failed and
//! why it was cancelled, listed as before, newest first. A folder is held by one service at a
//! time.

mod common;

use common::{NEVER, ORIGIN, SAFETY, Scratch, ended, spec};
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Error, ErrorKind, ManualClock};
use tetera_job_api::{CancelReason, Job, JobId, JobQuery, JobResult, JobState, LockUse, Progress};
use uuid::Uuid;

fn ids(jobs: &[Job]) -> Vec<JobId> {
    jobs.iter().map(|j| j.id).collect()
}

#[test]
fn the_history_survives_a_restart() {
    let scratch = Scratch::new("restart");
    let root = scratch.path().join("jobs");
    let clock = ManualClock::new(ORIGIN);
    let (dataset, artifact) = (Uuid::now_v7(), Uuid::now_v7());
    let (before, listed) = {
        let jobs = tetera_jobs::open(&root, Arc::new(clock.clone())).unwrap();
        let captured = jobs
            .submit(
                spec("capture", LockUse::Exclusive),
                Box::new(move |ctx| {
                    let progress = Progress::new("exposed").in_phase("taking");
                    ctx.progress(progress.with_items(1, Some(1)));
                    ctx.dataset(dataset);
                    ctx.artifact(artifact);
                    let output = serde_json::json!({"best_z": 12.5});
                    Ok(JobResult::summary("Captured").with_output(output))
                }),
            )
            .unwrap();
        let captured = ended(&*jobs, captured.id);
        let stalled = jobs
            .submit(
                spec("move", LockUse::Exclusive),
                Box::new(|_| Err(Error::hardware("the stage stalled").context("moving"))),
            )
            .unwrap();
        let stalled = ended(&*jobs, stalled.id);
        let panicked = jobs
            .submit(
                spec("autofocus", LockUse::Exclusive),
                Box::new(|_| panic!("out of range")),
            )
            .unwrap();
        let panicked = ended(&*jobs, panicked.id);
        // A scan cancelled while it runs, and a move cancelled while it waits for its lock.
        let scan = jobs
            .submit(
                spec("scan", LockUse::Exclusive),
                Box::new(|ctx| {
                    ctx.sleep(NEVER)?;
                    Ok(JobResult::default())
                }),
            )
            .unwrap();
        assert!(clock.wait_for_waiters(1, SAFETY), "the scan sleeps");
        let mover = jobs
            .submit(
                spec("move", LockUse::Exclusive),
                Box::new(|_| Ok(JobResult::default())),
            )
            .unwrap();
        assert!(
            clock.wait_for_waiters(2, SAFETY),
            "the move waits for the lock"
        );
        jobs.cancel(mover.id, CancelReason::requested("app"))
            .unwrap();
        let mover = ended(&*jobs, mover.id);
        jobs.cancel(scan.id, CancelReason::requested("app"))
            .unwrap();
        let scan = ended(&*jobs, scan.id);
        let refused = tetera_jobs::open(&root, Arc::new(clock.clone())).unwrap_err();
        assert_eq!(
            refused.kind(),
            ErrorKind::Busy,
            "one service a folder: {refused}"
        );
        let before = vec![captured, stalled, panicked, scan, mover];
        (before, jobs.list(&JobQuery::all()).unwrap())
    };
    let [captured, stalled, panicked, scan, mover] = &before[..] else {
        unreachable!()
    };
    let states: Vec<JobState> = before.iter().map(|j| j.state).collect();
    assert_eq!(
        states,
        [
            JobState::Succeeded,
            JobState::Failed,
            JobState::Failed,
            JobState::Cancelled,
            JobState::Cancelled
        ]
    );
    let newest_first = [mover.id, scan.id, panicked.id, stalled.id, captured.id];
    assert_eq!(ids(&listed), newest_first);

    // Stopped, and started again a day on.
    let later = ManualClock::new(ORIGIN.saturating_add(Duration::from_secs(86_400)));
    let jobs = tetera_jobs::open(&root, Arc::new(later)).unwrap();
    for job in &before {
        assert_eq!(
            &jobs.get(job.id).unwrap(),
            job,
            "{} as it ended",
            job.spec.kind
        );
    }
    assert_eq!(
        jobs.list(&JobQuery::all()).unwrap(),
        listed,
        "listed as before"
    );
    let result = captured.result.clone().unwrap();
    assert_eq!(
        (result.datasets, result.artifacts),
        (vec![dataset], vec![artifact])
    );
    assert_eq!(result.output, serde_json::json!({"best_z": 12.5}));
    assert_eq!(captured.progress.phase.as_deref(), Some("taking"));
    let failed = |job: &Job| {
        let error = job.error.clone().unwrap();
        (error.kind, error.message)
    };
    assert_eq!(
        failed(stalled),
        (ErrorKind::Hardware, "moving: the stage stalled".to_string())
    );
    assert_eq!(
        failed(panicked),
        (
            ErrorKind::Internal,
            "the job panicked: out of range".to_string()
        )
    );
    for job in [scan, mover] {
        assert_eq!(job.cancel, Some(CancelReason::requested("app")));
        assert_eq!(failed(job).0, ErrorKind::Cancelled);
    }
    assert!(mover.started.is_none(), "the move never ran");
    let cancelled = JobQuery {
        states: vec![JobState::Cancelled],
        ..JobQuery::all()
    };
    assert_eq!(ids(&jobs.list(&cancelled).unwrap()), [mover.id, scan.id]);
    let moves = JobQuery::all().of_kind("move");
    assert_eq!(ids(&jobs.list(&moves).unwrap()), [mover.id, stalled.id]);
    assert_eq!(
        ids(&jobs.list(&JobQuery::all().at_most(2)).unwrap()),
        [mover.id, scan.id]
    );
    // What runs after the restart is the newest.
    let next = jobs
        .submit(
            spec("capture", LockUse::OptOut),
            Box::new(|_| Ok(JobResult::default())),
        )
        .unwrap();
    let next = ended(&*jobs, next.id);
    assert_eq!(jobs.list(&JobQuery::all().at_most(1)).unwrap(), [next]);
}
