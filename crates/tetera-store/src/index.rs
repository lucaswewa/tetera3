//! The index (ADR-0019), in SQLite: each project, and each dataset's record and what it was
//! begun with, so that a list, a dataset's record and a reader need no folder read. The
//! folders hold the same, and are the truth when the two differ: a dataset still being
//! written when the store opens is read back from its folder ([`crate::recover`]).
//!
//! It is written in WAL mode with `synchronous = NORMAL`: a commit is atomic, and the last
//! commits before a power cut may be lost, but never the index. Its file is opened with
//! `\\?\` and SQLite's `win32-longpath` VFS, which a path past 260 characters needs while
//! Windows' long paths are off.

use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params, params_from_iter};
use std::path::Path;
use tetera_core::{Error, Id, Result, UtcTime};
use tetera_data_api::{Dataset, DatasetSpec, DatasetState, Page, Project, Query};

/// The schema's version, in SQLite's `user_version`.
const VERSION: i64 = 1;

/// The schema: projects, and datasets, the newest the greatest ID.
const SCHEMA: &str = "
    CREATE TABLE projects (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        created INTEGER NOT NULL
    );
    CREATE TABLE datasets (
        id TEXT PRIMARY KEY,
        project TEXT NOT NULL REFERENCES projects (id),
        kind TEXT NOT NULL,
        state TEXT NOT NULL,
        source TEXT REFERENCES datasets (id),
        updated INTEGER NOT NULL,
        record TEXT NOT NULL,
        spec TEXT NOT NULL
    );
    CREATE INDEX datasets_by_project ON datasets (project, id);
    CREATE INDEX datasets_by_kind ON datasets (kind, id);
    CREATE INDEX datasets_by_source ON datasets (source);
    CREATE INDEX datasets_by_state ON datasets (state);
";

/// An error from SQLite, met doing `what`.
pub(crate) fn sql(e: rusqlite::Error, what: &str) -> Error {
    Error::internal(format!("the datasets' index, {what}: {e}")).with_source(e)
}

fn json(e: serde_json::Error, what: &str) -> Error {
    Error::internal(format!("the datasets' index, {what}: {e}")).with_source(e)
}

fn state_name(state: DatasetState) -> &'static str {
    match state {
        DatasetState::Writing => "writing",
        DatasetState::Complete => "complete",
        DatasetState::Incomplete => "incomplete",
    }
}

fn nanos(time: UtcTime) -> i64 {
    time.unix_nanos()
}

/// A dataset as the index has it: its record, what it was begun with, its project's name,
/// which names its folder, and when it last changed.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    /// Its record.
    pub(crate) dataset: Dataset,
    /// What it was begun with.
    pub(crate) spec: DatasetSpec,
    /// Its project's name.
    pub(crate) project: String,
    /// When it last changed, by the store's clock.
    pub(crate) updated: UtcTime,
}

/// The index.
pub(crate) struct Index {
    db: Connection,
}

impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Index").finish_non_exhaustive()
    }
}

impl Index {
    /// Makes it refuse every change, or take them again, as a disk that fails would.
    #[cfg(test)]
    pub(crate) fn refuse_changes(&self, refuse: bool) {
        let on = if refuse { "ON" } else { "OFF" };
        let pragma = format!("PRAGMA query_only = {on}");
        self.db.execute_batch(&pragma).expect("query_only");
    }

    /// The index in the file at `path`, made if it isn't there: refused if a newer store
    /// made it.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let db = connect(path).map_err(|e| sql(e, &format!("opening {}", path.display())))?;
        let what = "setting it up";
        let mode: String = db
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .map_err(|e| sql(e, what))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(Error::internal(format!(
                "the datasets' index, {}, keeps its journal as {mode:?}, not in WAL mode",
                path.display()
            )));
        }
        db.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")
            .map_err(|e| sql(e, what))?;
        let version: i64 = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| sql(e, what))?;
        match version {
            0 => {
                let made = format!("BEGIN; {SCHEMA} PRAGMA user_version = {VERSION}; COMMIT;");
                db.execute_batch(&made)
                    .map_err(|e| sql(e, "making its tables"))?;
            }
            VERSION => {}
            other => {
                return Err(Error::internal(format!(
                    "the datasets' index, {}, is of version {other}, made by a newer Tetera: \
                     this one reads version {VERSION}",
                    path.display()
                )));
            }
        }
        Ok(Self { db })
    }

    /// Every project, in no order.
    pub(crate) fn projects(&self) -> Result<Vec<Project>> {
        let what = "listing the projects";
        let mut q = self
            .db
            .prepare_cached("SELECT id, name, created FROM projects")
            .map_err(|e| sql(e, what))?;
        let rows = q.query_map([], project).map_err(|e| sql(e, what))?;
        rows.map(|r| r.map_err(|e| sql(e, what))?).collect()
    }

    /// Project `id`, if it is there.
    pub(crate) fn project(&self, id: Id<Project>) -> Result<Option<Project>> {
        let what = "finding a project";
        let mut q = self
            .db
            .prepare_cached("SELECT id, name, created FROM projects WHERE id = ?1")
            .map_err(|e| sql(e, what))?;
        let found = q
            .query_row([id.to_string()], project)
            .optional()
            .map_err(|e| sql(e, what))?;
        found.transpose()
    }

    /// Adds `project`.
    pub(crate) fn add_project(&self, project: &Project) -> Result<()> {
        let at = nanos(project.created);
        self.db
            .execute(
                "INSERT INTO projects (id, name, created) VALUES (?1, ?2, ?3)",
                params![project.id.to_string(), project.name, at],
            )
            .map_err(|e| sql(e, "adding a project"))?;
        Ok(())
    }

    /// Adds `dataset`, just begun with `spec`.
    pub(crate) fn add_dataset(&self, dataset: &Dataset, spec: &DatasetSpec) -> Result<()> {
        let record = serde_json::to_string(dataset).map_err(|e| json(e, "a dataset"))?;
        let spec = serde_json::to_string(spec).map_err(|e| json(e, "a dataset's spec"))?;
        self.db
            .execute(
                "INSERT INTO datasets (id, project, kind, state, source, updated, record, spec)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    dataset.id.to_string(),
                    dataset.project.to_string(),
                    dataset.kind.name(),
                    state_name(dataset.state),
                    dataset.source.map(|s| s.to_string()),
                    nanos(dataset.created),
                    record,
                    spec,
                ],
            )
            .map_err(|e| sql(e, "adding a dataset"))?;
        Ok(())
    }

    /// Puts `dataset`'s record in its place, as it was at `updated`.
    pub(crate) fn put_dataset(&self, dataset: &Dataset, updated: UtcTime) -> Result<()> {
        let record = serde_json::to_string(dataset).map_err(|e| json(e, "a dataset"))?;
        let changed = self
            .db
            .execute(
                "UPDATE datasets SET state = ?2, updated = ?3, record = ?4 WHERE id = ?1",
                params![
                    dataset.id.to_string(),
                    state_name(dataset.state),
                    nanos(updated),
                    record,
                ],
            )
            .map_err(|e| sql(e, "updating a dataset"))?;
        if changed != 1 {
            return Err(Error::internal(format!(
                "the datasets' index has no dataset {} to update",
                dataset.id
            )));
        }
        Ok(())
    }

    /// Dataset `id`'s record, if it is there.
    pub(crate) fn dataset(&self, id: Id<Dataset>) -> Result<Option<Dataset>> {
        let what = "finding a dataset";
        let mut q = self
            .db
            .prepare_cached("SELECT record FROM datasets WHERE id = ?1")
            .map_err(|e| sql(e, what))?;
        let found = q
            .query_row([id.to_string()], |r| r.get::<_, String>(0))
            .optional()
            .map_err(|e| sql(e, what))?;
        found.map(|text| record(&text)).transpose()
    }

    /// Dataset `id`, whole, if it is there.
    pub(crate) fn entry(&self, id: Id<Dataset>) -> Result<Option<Entry>> {
        let what = "finding a dataset";
        let mut q = self
            .db
            .prepare_cached(
                "SELECT d.record, d.spec, p.name, d.updated
                 FROM datasets d JOIN projects p ON p.id = d.project WHERE d.id = ?1",
            )
            .map_err(|e| sql(e, what))?;
        let found = q
            .query_row([id.to_string()], raw_entry)
            .optional()
            .map_err(|e| sql(e, what))?;
        found.map(RawEntry::parse).transpose()
    }

    /// Every dataset being written, the oldest first.
    pub(crate) fn writing(&self) -> Result<Vec<Entry>> {
        let what = "finding the datasets being written";
        let mut q = self
            .db
            .prepare(
                "SELECT d.record, d.spec, p.name, d.updated
                 FROM datasets d JOIN projects p ON p.id = d.project
                 WHERE d.state = 'writing' ORDER BY d.id",
            )
            .map_err(|e| sql(e, what))?;
        let rows = q.query_map([], raw_entry).map_err(|e| sql(e, what))?;
        rows.map(|r| r.map_err(|e| sql(e, what))?.parse()).collect()
    }

    /// The IDs of `id`'s results, those derived from it.
    pub(crate) fn results(&self, id: Id<Dataset>) -> Result<Vec<Id<Dataset>>> {
        let what = "finding a dataset's results";
        let mut q = self
            .db
            .prepare_cached("SELECT id FROM datasets WHERE source = ?1 ORDER BY id")
            .map_err(|e| sql(e, what))?;
        let rows = q
            .query_map([id.to_string()], |r| r.get::<_, String>(0))
            .map_err(|e| sql(e, what))?;
        rows.map(|r| r.map_err(|e| sql(e, what))?.parse()).collect()
    }

    /// The page of datasets `query` asks for, the newest first.
    pub(crate) fn list(&self, query: &Query) -> Result<Page> {
        let what = "listing datasets";
        let mut filter = String::from("WHERE 1 = 1");
        let mut values: Vec<String> = Vec::new();
        if let Some(project) = query.project {
            filter.push_str(" AND project = ?");
            values.push(project.to_string());
        }
        if !query.kinds.is_empty() {
            let marks = vec!["?"; query.kinds.len()].join(", ");
            filter.push_str(&format!(" AND kind IN ({marks})"));
            values.extend(query.kinds.iter().map(|k| k.name().to_string()));
        }
        let total: i64 = self
            .db
            .query_row(
                &format!("SELECT COUNT(*) FROM datasets {filter}"),
                params_from_iter(&values),
                |r| r.get(0),
            )
            .map_err(|e| sql(e, what))?;
        let offset = i64::try_from(query.offset).unwrap_or(i64::MAX);
        let page = format!(
            "SELECT record FROM datasets {filter} ORDER BY id DESC LIMIT {} OFFSET {offset}",
            query.limit
        );
        let mut q = self.db.prepare(&page).map_err(|e| sql(e, what))?;
        let rows = q
            .query_map(params_from_iter(&values), |r| r.get::<_, String>(0))
            .map_err(|e| sql(e, what))?;
        let datasets = rows
            .map(|r| record(&r.map_err(|e| sql(e, what))?))
            .collect::<Result<Vec<_>>>()?;
        Ok(Page {
            datasets,
            total: u64::try_from(total).unwrap_or(0),
            offset: query.offset,
        })
    }

    /// Removes datasets `ids` at once, each after those derived from it: all, or none.
    pub(crate) fn remove(&self, ids: &[Id<Dataset>]) -> Result<()> {
        let what = "removing datasets";
        let tx = self.db.unchecked_transaction().map_err(|e| sql(e, what))?;
        for id in ids {
            tx.execute("DELETE FROM datasets WHERE id = ?1", [id.to_string()])
                .map_err(|e| sql(e, what))?;
        }
        tx.commit().map_err(|e| sql(e, what))
    }
}

/// The connection to the file at `path`. On Windows, by `\\?\` and the `win32-longpath` VFS:
/// SQLite opens its files itself, so it is refused a path past 260 characters without the
/// prefix while Windows' long paths are off, and the plain `win32` VFS refuses one past about
/// 1,040 bytes even with it.
fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_EXRESCODE;
    if cfg!(windows) {
        Connection::open_with_flags_and_vfs(crate::layout::verbatim(path), flags, "win32-longpath")
    } else {
        Connection::open_with_flags(path, flags)
    }
}

fn project(r: &Row<'_>) -> rusqlite::Result<Result<Project>> {
    let (id, name, created): (String, String, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
    Ok(id.parse().map(|id| Project {
        id,
        name,
        created: UtcTime::from_unix_nanos(created),
    }))
}

fn record(text: &str) -> Result<Dataset> {
    serde_json::from_str(text).map_err(|e| json(e, "a dataset's record"))
}

/// An entry's columns, before they are read.
struct RawEntry {
    record: String,
    spec: String,
    project: String,
    updated: i64,
}

fn raw_entry(r: &Row<'_>) -> rusqlite::Result<RawEntry> {
    Ok(RawEntry {
        record: r.get(0)?,
        spec: r.get(1)?,
        project: r.get(2)?,
        updated: r.get(3)?,
    })
}

impl RawEntry {
    fn parse(self) -> Result<Entry> {
        Ok(Entry {
            dataset: record(&self.record)?,
            spec: serde_json::from_str(&self.spec).map_err(|e| json(e, "a dataset's spec"))?,
            project: self.project,
            updated: UtcTime::from_unix_nanos(self.updated),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;
    use tetera_data_api::DatasetKind;
    use tetera_data_api::DatasetKind::{Burst, Capture, Stack};

    fn begun(project: &Project, kind: DatasetKind, at: i64) -> (Dataset, DatasetSpec) {
        let spec = DatasetSpec::new(kind.name(), kind);
        let created = UtcTime::from_unix_nanos(at);
        (Dataset::begun(Id::new(), project.id, &spec, created), spec)
    }

    fn slides() -> Project {
        Project {
            id: Id::new(),
            name: "Slides".into(),
            created: UtcTime::from_unix_nanos(1_797_897_600_123_456_789),
        }
    }

    #[test]
    fn what_it_keeps_survives_reopening_it() {
        let scratch = Scratch::new();
        let path = scratch.path().join("index.db");
        let project = slides();
        let (mut dataset, spec) = begun(&project, Stack, 5);
        {
            let index = Index::open(&path).unwrap();
            index.add_project(&project).unwrap();
            index.add_dataset(&dataset, &spec).unwrap();
            dataset.frames = 3;
            dataset.state = DatasetState::Complete;
            index
                .put_dataset(&dataset, UtcTime::from_unix_nanos(9))
                .unwrap();
        }
        let index = Index::open(&path).unwrap();
        assert_eq!(index.projects().unwrap(), vec![project.clone()]);
        assert_eq!(index.project(project.id).unwrap(), Some(project));
        let entry = index.entry(dataset.id).unwrap().unwrap();
        assert_eq!(entry.dataset, dataset);
        assert_eq!(entry.spec, spec);
        assert_eq!(entry.project, "Slides");
        assert_eq!(entry.updated, UtcTime::from_unix_nanos(9));
        assert!(index.writing().unwrap().is_empty());
    }

    #[test]
    fn lists_are_newest_first_filtered_and_paged() {
        let scratch = Scratch::new();
        let index = Index::open(&scratch.path().join("index.db")).unwrap();
        let project = slides();
        index.add_project(&project).unwrap();
        let kinds = [Capture, Burst, Capture, Stack, Capture];
        let mut ids = Vec::new();
        for (at, kind) in (0..).zip(kinds) {
            let (dataset, spec) = begun(&project, kind, at);
            index.add_dataset(&dataset, &spec).unwrap();
            ids.push(dataset.id);
        }
        let ask = |kinds: Vec<DatasetKind>, offset, limit| {
            let query = Query {
                project: Some(project.id),
                kinds,
                offset,
                limit,
            };
            let page = index.list(&query).unwrap();
            let got: Vec<_> = page.datasets.iter().map(|d| d.id).collect();
            (got, page.total)
        };
        let newest: Vec<_> = ids.iter().rev().copied().collect();
        assert_eq!(ask(vec![], 0, 50), (newest.clone(), 5));
        assert_eq!(ask(vec![], 1, 2), (newest[1..3].to_vec(), 5));
        assert_eq!(ask(vec![], 9, 2), (vec![], 5));
        assert_eq!(ask(vec![Capture], 0, 50), (vec![ids[4], ids[2], ids[0]], 3));
        assert_eq!(ask(vec![Burst, Stack], 0, 1), (vec![ids[3]], 2));
        let elsewhere = Query {
            project: Some(Id::new()),
            ..Query::default()
        };
        assert_eq!(index.list(&elsewhere).unwrap().total, 0);
        let huge = Query {
            offset: u64::MAX,
            ..Query::default()
        };
        assert!(index.list(&huge).unwrap().datasets.is_empty());
    }

    #[test]
    fn results_are_found_and_removed_with_their_source() {
        let scratch = Scratch::new();
        let index = Index::open(&scratch.path().join("index.db")).unwrap();
        let project = slides();
        index.add_project(&project).unwrap();
        let (source, spec) = begun(&project, Capture, 1);
        index.add_dataset(&source, &spec).unwrap();
        let mut result_spec = DatasetSpec::new("result", DatasetKind::Result);
        result_spec.source = Some(source.id);
        let result = Dataset::begun(
            Id::new(),
            project.id,
            &result_spec,
            UtcTime::from_unix_nanos(2),
        );
        index.add_dataset(&result, &result_spec).unwrap();
        assert_eq!(index.results(source.id).unwrap(), vec![result.id]);
        assert_eq!(index.writing().unwrap().len(), 2);
        // Its source can't go before it.
        assert!(index.remove(&[source.id]).is_err());
        assert!(index.dataset(source.id).unwrap().is_some(), "all or none");
        index.remove(&[result.id, source.id]).unwrap();
        assert_eq!(index.dataset(source.id).unwrap(), None);
        assert_eq!(index.entry(result.id).unwrap().map(|e| e.dataset), None);
    }

    #[test]
    fn an_index_of_a_newer_store_is_refused() {
        let scratch = Scratch::new();
        let path = scratch.path().join("index.db");
        drop(Index::open(&path).unwrap());
        let db = Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA user_version = 7").unwrap();
        drop(db);
        let refused = Index::open(&path).unwrap_err().to_string();
        assert!(refused.contains("version 7"), "{refused}");
    }
}
