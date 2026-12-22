//! Folders past 260 characters, whether or not Windows' long paths are on (on the instrument's
//! laptop they are off): jobs run, and their history is there after a restart. SQLite's own
//! VFS for Windows holds a path of up to 1,040 bytes, even through `\\?\`; the history is
//! opened through its `win32-longpath` VFS, which holds any, and the longest path here is past
//! what the other holds.

mod common;

use common::{ORIGIN, Scratch, ended, spec};
use std::sync::Arc;
use std::time::Duration;
use tetera_core::ManualClock;
use tetera_job_api::{JobQuery, JobResult, JobState, LockUse};

/// Runs a job in a service whose folder's path is past `past` characters, and reads it back
/// after a restart.
fn kept_across_a_restart(past: usize) {
    let (_scratch, root) = Scratch::long("long", past);
    let clock = ManualClock::new(ORIGIN);
    let job = {
        let jobs = tetera_jobs::open(&root, Arc::new(clock)).unwrap();
        let job = jobs
            .submit(
                spec("capture", LockUse::Exclusive),
                Box::new(|_| Ok(JobResult::summary("Captured"))),
            )
            .unwrap();
        ended(&*jobs, job.id)
    };
    assert_eq!(job.state, JobState::Succeeded);
    for file in ["history.db", "history.lock"] {
        let path = root.join(file);
        assert!(path.as_os_str().len() > past, "{}", path.display());
        assert!(path.is_file(), "{}", path.display());
    }
    let later = ManualClock::new(ORIGIN.saturating_add(Duration::from_secs(60)));
    let jobs = tetera_jobs::open(&root, Arc::new(later)).unwrap();
    assert_eq!(jobs.get(job.id).unwrap(), job);
    assert_eq!(jobs.list(&JobQuery::all()).unwrap(), [job]);
}

#[test]
fn a_history_past_260_characters_is_kept_across_a_restart() {
    kept_across_a_restart(260);
}

#[test]
fn and_past_what_sqlites_own_vfs_holds() {
    kept_across_a_restart(1_100);
}
