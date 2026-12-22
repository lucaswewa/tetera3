//! The jobs' history (ADR-0012), in SQLite: each job as it last stood, kept across restarts,
//! newest first by its ID, and pruned by age.
//!
//! - The service writes a job when it is queued, starts, is asked to stop, makes a dataset
//!   or an artifact, and ends. Its progress goes with it then, but isn't written on its own.
//! - A job the history holds as queued or running when a service opens it was left so by the
//!   last service, which stopped before it ended: it is marked failed, saying why.
//! - A job that ended before the cutoff a service gives is pruned.
//!
//! It is written in WAL mode with `synchronous = NORMAL`: a commit is atomic, and the last
//! commits before a power cut may be lost, but never the file. Its file is opened with `\\?\`
//! and SQLite's `win32-longpath` VFS, which a path past 260 characters needs while Windows'
//! long paths are off.

use crate::folder::verbatim;
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params, params_from_iter};
use std::path::Path;
use tetera_core::{Error, Result, UtcTime};
use tetera_job_api::{Ending, Job, JobId, JobQuery};

/// The schema's version, in SQLite's `user_version`.
const VERSION: i64 = 1;

/// The schema: a job a row, its record whole as JSON, beside the columns a list reads.
const SCHEMA: &str = "
    CREATE TABLE jobs (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        state TEXT NOT NULL,
        submitted INTEGER NOT NULL,
        ended INTEGER,
        job TEXT NOT NULL
    );
    CREATE INDEX jobs_by_kind ON jobs (kind, id);
    CREATE INDEX jobs_by_state ON jobs (state, id);
    CREATE INDEX jobs_by_end ON jobs (ended);
";

/// Why a job the last service left running is marked failed.
pub(crate) const WHILE_IT_RAN: &str = "interrupted: the job service stopped while the job ran";
/// Why a job the last service left queued is marked failed.
pub(crate) const BEFORE_IT_RAN: &str = "interrupted: the job service stopped before the job ran";

/// An error from SQLite, met doing `what`.
fn sql(e: rusqlite::Error, what: &str) -> Error {
    Error::internal(format!("the jobs' history, {what}: {e}")).with_source(e)
}

/// A record that won't read or write as JSON, met doing `what`.
fn json(e: serde_json::Error, what: &str) -> Error {
    Error::internal(format!("the jobs' history, {what}: {e}")).with_source(e)
}

/// The jobs' history.
pub(crate) struct History {
    db: Connection,
}

impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("History").finish_non_exhaustive()
    }
}

impl History {
    /// The history in the file at `path`, made if it isn't there: refused if a newer service
    /// made it.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let db = connect(path).map_err(|e| sql(e, &format!("opening {}", path.display())))?;
        let what = "setting it up";
        let mode: String = db
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .map_err(|e| sql(e, what))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(Error::internal(format!(
                "the jobs' history, {}, keeps its journal as {mode:?}, not in WAL mode",
                path.display()
            )));
        }
        db.execute_batch("PRAGMA synchronous = NORMAL;")
            .map_err(|e| sql(e, what))?;
        let version: i64 = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| sql(e, what))?;
        match version {
            0 => {
                let made = format!("BEGIN; {SCHEMA} PRAGMA user_version = {VERSION}; COMMIT;");
                db.execute_batch(&made)
                    .map_err(|e| sql(e, "making its table"))?;
            }
            VERSION => {}
            other => {
                return Err(Error::internal(format!(
                    "the jobs' history, {}, is of version {other}, made by a newer Tetera: this \
                     one reads version {VERSION}",
                    path.display()
                )));
            }
        }
        Ok(Self { db })
    }

    /// Writes `job` as it stands, over what the history had of it.
    pub(crate) fn save(&self, job: &Job) -> Result<()> {
        write(&self.db, job)
    }

    /// The job `id`, if the history has it.
    pub(crate) fn get(&self, id: JobId) -> Result<Option<Job>> {
        let what = "reading a job";
        let mut q = self
            .db
            .prepare_cached("SELECT job FROM jobs WHERE id = ?1")
            .map_err(|e| sql(e, what))?;
        let found: Option<String> = q
            .query_row([id.to_string()], |r| r.get(0))
            .optional()
            .map_err(|e| sql(e, what))?;
        found.map(|text| parse(&text)).transpose()
    }

    /// The jobs `query` gives, newest first, `limit` at most, whatever the query's own limit:
    /// by ID, a UUID v7, which one process makes in order whatever the wall clock does.
    pub(crate) fn list(&self, query: &JobQuery, limit: Option<usize>) -> Result<Vec<Job>> {
        let what = "listing jobs";
        let mut clauses = Vec::new();
        let mut values: Vec<Value> = Vec::new();
        if !query.states.is_empty() {
            let marks = vec!["?"; query.states.len()].join(", ");
            clauses.push(format!("state IN ({marks})"));
            values.extend(
                query
                    .states
                    .iter()
                    .map(|s| Value::from(s.name().to_string())),
            );
        }
        if let Some(kind) = &query.kind {
            clauses.push("kind = ?".to_string());
            values.push(Value::from(kind.clone()));
        }
        let mut text = String::from("SELECT job FROM jobs");
        if !clauses.is_empty() {
            text.push_str(" WHERE ");
            text.push_str(&clauses.join(" AND "));
        }
        // SQLite reads a negative limit as none.
        text.push_str(" ORDER BY id DESC LIMIT ?");
        values.push(Value::from(
            limit.map_or(-1, |n| i64::try_from(n).unwrap_or(i64::MAX)),
        ));
        let mut q = self.db.prepare_cached(&text).map_err(|e| sql(e, what))?;
        let rows = q
            .query_map(params_from_iter(values), |r| r.get::<_, String>(0))
            .map_err(|e| sql(e, what))?;
        rows.map(|r| parse(&r.map_err(|e| sql(e, what))?)).collect()
    }

    /// Marks every job it holds as queued or running, which the last service left so when it
    /// stopped, failed at `at`, saying why: how many, in one commit.
    pub(crate) fn interrupt(&mut self, at: UtcTime) -> Result<usize> {
        let open = self.list(&JobQuery::active(), None)?;
        let what = "marking the interrupted jobs";
        let tx = self.db.transaction().map_err(|e| sql(e, what))?;
        for mut job in open.iter().cloned() {
            let why = if job.started.is_some() {
                WHILE_IT_RAN
            } else {
                BEFORE_IT_RAN
            };
            // As every service ends a job: an error of kind `Internal` is a failure, whether
            // or not the job had begun, or had been asked to stop.
            job.end(Ending::NotRun(Error::internal(why)), at);
            write(&tx, &job)?;
        }
        tx.commit().map_err(|e| sql(e, what))?;
        Ok(open.len())
    }

    /// Deletes the jobs that ended before `before`: how many.
    pub(crate) fn prune(&self, before: UtcTime) -> Result<usize> {
        self.db
            .execute(
                "DELETE FROM jobs WHERE ended IS NOT NULL AND ended < ?1",
                [before.unix_nanos()],
            )
            .map_err(|e| sql(e, "pruning it"))
    }

    /// Makes it refuse every write, or take them again, as a disk that fails would.
    #[cfg(test)]
    pub(crate) fn refuse_writes(&self, refuse: bool) {
        let on = if refuse { "ON" } else { "OFF" };
        let pragma = format!("PRAGMA query_only = {on}");
        self.db.execute_batch(&pragma).expect("query_only");
    }
}

/// Writes `job` through `db`, over what it had of it.
fn write(db: &Connection, job: &Job) -> Result<()> {
    let what = "writing a job";
    let record = serde_json::to_string(job).map_err(|e| json(e, what))?;
    db.prepare_cached(
        "INSERT INTO jobs (id, kind, state, submitted, ended, job)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET
             kind = excluded.kind,
             state = excluded.state,
             submitted = excluded.submitted,
             ended = excluded.ended,
             job = excluded.job",
    )
    .and_then(|mut q| {
        q.execute(params![
            job.id.to_string(),
            job.spec.kind,
            job.state.name(),
            job.submitted.unix_nanos(),
            job.ended.map(UtcTime::unix_nanos),
            record,
        ])
    })
    .map_err(|e| sql(e, what))?;
    Ok(())
}

fn parse(text: &str) -> Result<Job> {
    serde_json::from_str(text).map_err(|e| json(e, "reading a job's record"))
}

/// The SQLite file at `path`, made if it isn't there: through `\\?\` and the `win32-longpath`
/// VFS on Windows, so that a path of any length opens.
fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_EXRESCODE;
    if cfg!(windows) {
        Connection::open_with_flags_and_vfs(verbatim(path), flags, "win32-longpath")
    } else {
        Connection::open_with_flags(path, flags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;
    use tetera_core::ErrorKind;
    use tetera_job_api::{
        CancelReason, JobResult, JobSpec, JobState, LockUse, Output, Progress, Update,
    };

    fn at(s: i64) -> UtcTime {
        UtcTime::from_unix_nanos(1_797_897_600_000_000_000 + s * 1_000_000_000)
    }

    fn queued(kind: &str, s: i64) -> Job {
        let spec = JobSpec::new(kind, format!("A {kind}"), "test", LockUse::Exclusive);
        Job::queued(JobId::new(), spec, at(s))
    }

    fn succeeded(kind: &str, s: i64) -> Job {
        let mut job = queued(kind, s);
        job.start(at(s));
        job.apply(&Update::Progress(Progress::new("half").with_fraction(0.25)));
        job.apply(&Update::Output(Output::Dataset {
            id: uuid::Uuid::now_v7(),
        }));
        let returned = JobResult::summary("Done").with_output(serde_json::json!({"z": 0.1}));
        job.end(Ending::Returned(Ok(returned)), at(s + 1));
        job
    }

    fn history(scratch: &Scratch) -> History {
        History::open(&scratch.path().join("history.db")).unwrap()
    }

    #[test]
    fn what_it_keeps_survives_reopening_it_whole() {
        let scratch = Scratch::new();
        let mut cancelled = queued("scan", 3);
        cancelled.start(at(3));
        assert!(cancelled.ask_to_cancel(CancelReason::requested("app")));
        cancelled.end(Ending::Returned(Err(Error::cancelled("stopped"))), at(4));
        let jobs = [succeeded("capture", 1), cancelled, queued("move", 5)];
        {
            let h = history(&scratch);
            for job in &jobs {
                h.save(job).unwrap();
            }
            let mut moved = jobs[2].clone();
            moved.start(at(6));
            h.save(&moved).unwrap();
            assert_eq!(h.get(moved.id).unwrap(), Some(moved), "written over");
            h.save(&jobs[2]).unwrap();
        }
        let h = history(&scratch);
        for job in &jobs {
            assert_eq!(
                h.get(job.id).unwrap().as_ref(),
                Some(job),
                "{}",
                job.spec.kind
            );
        }
        assert_eq!(h.get(JobId::new()).unwrap(), None);
        let mode: String =
            h.db.query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
        assert_eq!(mode, "wal");
        assert!(format!("{h:?}").starts_with("History"));
    }

    #[test]
    fn a_list_is_newest_first_by_state_and_kind_and_limited() {
        let scratch = Scratch::new();
        let h = history(&scratch);
        // The oldest first: each ID later than the last.
        let jobs = [
            succeeded("capture", 1),
            queued("scan", 2),
            succeeded("scan", 3),
            queued("capture", 4),
        ];
        for job in &jobs {
            h.save(job).unwrap();
        }
        let ids = |query: &JobQuery, limit| -> Vec<JobId> {
            let listed = h.list(query, limit).unwrap();
            listed.iter().map(|j| j.id).collect()
        };
        let all: Vec<JobId> = jobs.iter().rev().map(|j| j.id).collect();
        assert_eq!(ids(&JobQuery::all(), None), all, "newest first");
        assert_eq!(ids(&JobQuery::all(), Some(2)), all[..2]);
        assert_eq!(ids(&JobQuery::all(), Some(0)), []);
        assert_eq!(ids(&JobQuery::active(), None), [jobs[3].id, jobs[1].id]);
        let scans = JobQuery::all().of_kind("scan");
        assert_eq!(ids(&scans, None), [jobs[2].id, jobs[1].id]);
        let done_scans = JobQuery {
            states: vec![JobState::Succeeded, JobState::Failed],
            ..scans
        };
        assert_eq!(ids(&done_scans, None), [jobs[2].id]);
        let nothing = JobQuery::all().of_kind("sequence");
        assert_eq!(ids(&nothing, None), []);
    }

    #[test]
    fn the_newest_job_is_the_last_made_even_when_the_clock_stepped_back() {
        // A job made after another can carry an earlier time, if the UTC clock stepped back
        // between them. Its ID, a UUID v7, still sorts after the other's, as one process
        // makes them in order.
        let scratch = Scratch::new();
        let h = history(&scratch);
        let (first, second) = (queued("move", 5), queued("scan", 1));
        for job in [&first, &second] {
            h.save(job).unwrap();
        }
        let ids = |limit| -> Vec<JobId> {
            let listed = h.list(&JobQuery::all(), limit).unwrap();
            listed.iter().map(|j| j.id).collect()
        };
        assert_eq!(ids(None), [second.id, first.id], "the last made first");
        assert_eq!(ids(Some(1)), [second.id]);
    }

    #[test]
    fn jobs_left_queued_or_running_are_marked_failed_saying_why() {
        let scratch = Scratch::new();
        let mut h = history(&scratch);
        let left_queued = queued("move", 1);
        let mut left_running = queued("scan", 2);
        left_running.start(at(2));
        left_running.apply(&Update::Output(Output::Dataset {
            id: uuid::Uuid::nil(),
        }));
        assert!(left_running.ask_to_cancel(CancelReason::requested("app")));
        let done = succeeded("capture", 3);
        for job in [&left_queued, &left_running, &done] {
            h.save(job).unwrap();
        }
        assert_eq!(h.interrupt(at(9)).unwrap(), 2);
        for (job, why) in [(&left_queued, BEFORE_IT_RAN), (&left_running, WHILE_IT_RAN)] {
            let marked = h.get(job.id).unwrap().unwrap();
            assert_eq!(marked.state, JobState::Failed, "{why}");
            let error = marked.error.clone().unwrap();
            assert_eq!(
                (error.kind, error.message.as_str()),
                (ErrorKind::Internal, why)
            );
            assert_eq!(marked.ended, Some(at(9)));
            assert_eq!(marked.started, job.started, "{why}");
        }
        let kept = h.get(left_running.id).unwrap().unwrap();
        assert_eq!(
            kept.result.unwrap().datasets,
            [uuid::Uuid::nil()],
            "what it made is kept"
        );
        assert_eq!(kept.cancel, Some(CancelReason::requested("app")));
        assert_eq!(
            h.get(done.id).unwrap(),
            Some(done),
            "an ended job is let be"
        );
        assert_eq!(h.interrupt(at(10)).unwrap(), 0, "once");
    }

    #[test]
    fn pruning_takes_the_jobs_that_ended_before_the_cutoff_alone() {
        let scratch = Scratch::new();
        let h = history(&scratch);
        let (old, new, open) = (
            succeeded("capture", 1),
            succeeded("capture", 5),
            queued("scan", 0),
        );
        for job in [&old, &new, &open] {
            h.save(job).unwrap();
        }
        // `old` ended at 2, `new` at 6.
        assert_eq!(h.prune(at(2)).unwrap(), 0, "not before its end");
        assert_eq!(h.prune(at(3)).unwrap(), 1);
        assert_eq!(h.get(old.id).unwrap(), None);
        assert_eq!(h.prune(at(1_000)).unwrap(), 1);
        assert_eq!(
            h.list(&JobQuery::all(), None).unwrap(),
            [open],
            "a job that hasn't ended is never pruned"
        );
    }

    #[test]
    fn a_history_of_a_newer_service_or_no_history_at_all_is_refused() {
        let scratch = Scratch::new();
        let path = scratch.path().join("history.db");
        drop(History::open(&path).unwrap());
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("PRAGMA user_version = 2").unwrap();
        }
        let refused = History::open(&path).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Internal);
        assert!(refused.message().contains("version 2"), "{refused}");
        let junk = scratch.path().join("junk.db");
        std::fs::write(&junk, vec![7_u8; 4_096]).unwrap();
        let refused = History::open(&junk).unwrap_err();
        assert!(
            refused.message().starts_with("the jobs' history"),
            "{refused}"
        );
    }

    #[test]
    fn a_history_sqlite_wont_keep_in_wal_mode_is_refused() {
        // A database in memory keeps its journal there, whatever it is asked.
        let refused = History::open(Path::new(":memory:")).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Internal);
        assert!(refused.message().contains("not in WAL mode"), "{refused}");
    }

    #[test]
    fn a_record_that_wont_read_is_refused_naming_the_history() {
        let scratch = Scratch::new();
        let h = history(&scratch);
        let job = queued("move", 1);
        h.save(&job).unwrap();
        h.db.execute("UPDATE jobs SET job = '{\"id\": 7}'", [])
            .unwrap();
        let refused = h.get(job.id).unwrap_err();
        assert!(refused.message().contains("a job's record"), "{refused}");
        assert!(h.list(&JobQuery::all(), None).is_err());
    }

    #[test]
    fn a_history_that_refuses_writes_says_so() {
        let scratch = Scratch::new();
        let h = history(&scratch);
        h.refuse_writes(true);
        let refused = h.save(&queued("move", 1)).unwrap_err();
        assert!(refused.message().contains("writing a job"), "{refused}");
        h.refuse_writes(false);
        h.save(&queued("move", 1)).unwrap();
    }
}
