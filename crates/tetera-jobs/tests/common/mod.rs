//! What the service's tests share: a folder of a test's own, and a service in one that
//! removes it when it drops.

#![allow(dead_code)]

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Result, SystemClock, UtcTime};
use tetera_job_api::{
    CancelReason, InstrumentLock, Job, JobEvent, JobId, JobQuery, JobService, JobSpec, LockUse,
    Work,
};

/// When the tests' manual clocks start, in UTC: 2026-12-22T00:00:00Z.
pub const ORIGIN: UtcTime = UtcTime::from_unix_nanos(1_798_502_400_000_000_000);
/// The longest a test waits for anything before it fails.
pub const SAFETY: Duration = Duration::from_secs(30);
/// A wait that only a cancel or an end ends.
pub const NEVER: Duration = Duration::from_secs(3_600);

/// A folder of the test's own, under the system's temporary folder, removed when it drops.
pub struct Scratch(PathBuf);

impl Scratch {
    /// A new folder, named `what` and a number of its own.
    pub fn new(what: &str) -> Self {
        Self::new_in(&std::env::temp_dir(), what)
    }

    /// A new folder in `base`, named `what` and a number of its own.
    pub fn new_in(base: &Path, what: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("tetera-jobs-{what}-{}-{n}", std::process::id());
        let dir = base.join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        Self(dir)
    }

    /// A new folder whose path is past `past` characters, past Windows' 260: `what`'s, its
    /// path made long by folders inside it.
    pub fn long(what: &str, past: usize) -> (Self, PathBuf) {
        Self::long_in(&std::env::temp_dir(), what, past)
    }

    /// As [`Scratch::long`], in `base`.
    pub fn long_in(base: &Path, what: &str, past: usize) -> (Self, PathBuf) {
        let scratch = Self::new_in(base, what);
        let mut deep = scratch.0.clone();
        while deep.as_os_str().len() <= past {
            deep.push("a folder to make the path longer than Windows' 260 characters");
        }
        (scratch, deep)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The service in a folder of its own, opened by the server's entry point, on the defaults,
/// on the system's clock: the folder is removed after the service has gone.
pub struct OnDisk {
    jobs: Arc<dyn JobService>,
    _scratch: Scratch,
}

impl OnDisk {
    /// A service in a new folder.
    pub fn new(what: &str) -> Self {
        let scratch = Scratch::new(what);
        let root = scratch.path().join("jobs");
        Self::at(scratch, &root)
    }

    /// A service in a new folder whose path is past `past` characters.
    pub fn long(what: &str, past: usize) -> Self {
        let (scratch, root) = Scratch::long(what, past);
        Self::at(scratch, &root)
    }

    fn at(scratch: Scratch, root: &Path) -> Self {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let jobs = tetera_jobs::open(root, clock).expect("a job service");
        Self {
            jobs,
            _scratch: scratch,
        }
    }
}

impl fmt::Debug for OnDisk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.jobs.fmt(f)
    }
}

impl JobService for OnDisk {
    fn submit(&self, spec: JobSpec, work: Work) -> Result<Job> {
        self.jobs.submit(spec, work)
    }

    fn get(&self, id: JobId) -> Result<Job> {
        self.jobs.get(id)
    }

    fn list(&self, query: &JobQuery) -> Result<Vec<Job>> {
        self.jobs.list(query)
    }

    fn cancel(&self, id: JobId, reason: CancelReason) -> Result<Job> {
        self.jobs.cancel(id, reason)
    }

    fn wait(&self, id: JobId, timeout: Duration, cancel: &Cancel) -> Result<Job> {
        self.jobs.wait(id, timeout, cancel)
    }

    fn subscribe(&self) -> Receiver<JobEvent> {
        self.jobs.subscribe()
    }

    fn lock(&self) -> Arc<dyn InstrumentLock> {
        self.jobs.lock()
    }
}

/// A job of `kind`, for the tests.
pub fn spec(kind: &str, lock: LockUse) -> JobSpec {
    JobSpec::new(kind, format!("A {kind}"), "test", lock)
}

/// Waits for job `id` to end: the job as it ended; a panic if it hasn't within the safety
/// net, on the system's clock, as a test's own clock may never move.
pub fn ended(jobs: &dyn JobService, id: JobId) -> Job {
    let (net, waited) = (Cancel::new(), Cancel::new());
    std::thread::scope(|s| {
        s.spawn(|| {
            if SystemClock::new().wait_for(SAFETY, &waited).is_ok() {
                net.cancel();
            }
        });
        let job = jobs.wait(id, NEVER, &net);
        waited.cancel();
        assert!(
            !net.is_cancelled(),
            "only the safety net woke the wait for job {id}"
        );
        job.unwrap_or_else(|e| panic!("job {id}: {e}"))
    })
}
