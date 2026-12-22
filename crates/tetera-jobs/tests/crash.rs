//! Jobs cut off as the service's process ends, mid-run, with no job ended and nothing closed,
//! are marked failed when the service next opens, each saying why, with what it had made.

mod common;

use common::{NEVER, ORIGIN, SAFETY, Scratch, ended, spec};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, ErrorKind, ManualClock, MonoTime};
use tetera_job_api::{CancelReason, Job, JobId, JobResult, JobState, LockUse, Progress};
use uuid::Uuid;

/// The variable that makes [`the_service_stops_mid_job`] run, naming the service's folder.
const CHILD: &str = "TETERA_JOBS_CRASH_CHILD";
/// What the child's process ends with, once its jobs are where it leaves them.
const STOPPED: i32 = 42;
/// What the child says before its jobs' IDs.
const SAYS: &str = "the jobs' IDs: ";
/// The dataset the child's scan makes.
const DATASET: Uuid = Uuid::from_u128(0x0193_e4a1_7c00_7000_8000_0000_0000_0003);

/// Run alone, in a process of its own, by the test below, which names the service's folder in
/// [`CHILD`]; else it does nothing. It leaves a scan running, with a dataset made; a move
/// waiting for the scan's lock; and a stitch asked to stop whose work doesn't look. It says
/// their IDs, and ends its process there, as a crash would.
#[test]
fn the_service_stops_mid_job() {
    let Some(folder) = std::env::var_os(CHILD) else {
        return;
    };
    let clock = ManualClock::new(ORIGIN);
    let jobs = tetera_jobs::open(Path::new(&folder), Arc::new(clock.clone())).unwrap();
    let scan = jobs
        .submit(
            spec("scan", LockUse::Exclusive),
            Box::new(|ctx| {
                ctx.progress(Progress::new("site 3 of 12").with_items(3, Some(12)));
                ctx.dataset(DATASET);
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
    let deaf = Cancel::new();
    let stitch = jobs
        .submit(
            spec("stitch", LockUse::OptOut),
            Box::new(move |ctx| {
                let _ = ctx.clock().wait_until(MonoTime::MAX, &deaf);
                Ok(JobResult::default())
            }),
        )
        .unwrap();
    assert!(clock.wait_for_waiters(3, SAFETY), "the stitch waits");
    jobs.cancel(stitch.id, CancelReason::requested("app"))
        .unwrap();
    // On a line of its own: the harness has begun one, naming the test.
    println!("\n{SAYS}{} {} {}", scan.id, mover.id, stitch.id);
    // Ends the process: no job ends, no destructor runs, nothing is closed.
    std::process::exit(STOPPED);
}

#[test]
fn jobs_cut_off_as_the_service_stops_are_marked_failed_when_it_next_opens() {
    let scratch = Scratch::new("crash");
    let root = scratch.path().join("jobs");
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["the_service_stops_mid_job", "--exact", "--nocapture"])
        .args(["--test-threads", "1"])
        .env(CHILD, &root)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&child.stdout);
    let why = String::from_utf8_lossy(&child.stderr);
    assert_eq!(child.status.code(), Some(STOPPED), "{said}\n{why}");
    let ids: Vec<JobId> = said
        .lines()
        .find_map(|l| l.strip_prefix(SAYS))
        .expect("the child says its jobs' IDs")
        .split_whitespace()
        .map(|id| id.parse().unwrap())
        .collect();
    let [scan, mover, stitch] = ids[..] else {
        panic!("three IDs: {ids:?}");
    };
    // The lock the child held on its folder went with its process.
    let reopened = ORIGIN.saturating_add(Duration::from_secs(3_600));
    let jobs = tetera_jobs::open(&root, Arc::new(ManualClock::new(reopened))).unwrap();
    let failed = |id: JobId, why: &str| -> Job {
        let job = jobs.get(id).unwrap();
        assert_eq!(job.state, JobState::Failed, "{}", job.spec.kind);
        let error = job.error.clone().unwrap();
        assert_eq!(error.kind, ErrorKind::Internal);
        assert!(error.message.starts_with("interrupted"), "{error:?}");
        assert!(error.message.contains(why), "{error:?}");
        assert_eq!(job.ended, Some(reopened), "marked as the service opened");
        job
    };
    let scan = failed(scan, "while the job ran");
    assert_eq!(scan.started, Some(ORIGIN));
    assert_eq!(
        scan.result.unwrap().datasets,
        [DATASET],
        "what it made is kept"
    );
    let items = scan.progress.items.unwrap();
    assert_eq!((items.done, items.total), (3, Some(12)), "how far it got");
    let mover = failed(mover, "before the job ran");
    assert_eq!(mover.started, None);
    let stitch = failed(stitch, "while the job ran");
    assert_eq!(
        stitch.cancel,
        Some(CancelReason::requested("app")),
        "asked to stop, which its work never saw: failed, keeping the ask"
    );
    // Marked once: opened again, nothing changes, and jobs run.
    drop(jobs);
    let again = ORIGIN.saturating_add(Duration::from_secs(7_200));
    let jobs = tetera_jobs::open(&root, Arc::new(ManualClock::new(again))).unwrap();
    assert_eq!(jobs.get(stitch.id).unwrap(), stitch);
    let next = jobs
        .submit(
            spec("move", LockUse::Exclusive),
            Box::new(|_| Ok(JobResult::default())),
        )
        .unwrap();
    assert_eq!(ended(&*jobs, next.id).state, JobState::Succeeded);
}
