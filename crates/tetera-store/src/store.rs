//! The store on disk: `tetera-data-api`'s [`Store`] over a folder (ADR-0019).
//!
//! Everything the store holds goes through one lock, its [`State`]: the index, and who is told
//! of each change. A change is made on disk, committed to the index, and told, all under it, so
//! changes are told in the order they were made. A writer writes its frames and artifacts to its
//! dataset's folder without it, as nothing else writes there while it is open; it takes it to
//! commit each to the index.

use crate::folder::{Metadata, ProjectFile, write_json};
use crate::image::Image;
use crate::index::{Entry, Index};
use crate::layout::{FORMAT, Layout, check_device, io};
use crate::reader::DiskReader;
use crate::recover;
use crate::writer::DiskWriter;
use std::fs::File;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_core::{Clock, Error, Id, Result};
use tetera_data_api::name::same_name;
use tetera_data_api::{
    Change, Dataset, DatasetReader, DatasetSpec, DatasetState, DatasetWriter, Page, Project, Query,
    Store, What,
};

/// What the store and its writers share.
pub(crate) struct Shared {
    /// Where its times come from.
    pub(crate) clock: Arc<dyn Clock>,
    /// Its folder.
    pub(crate) layout: Layout,
    /// What it holds, and who is told.
    state: Mutex<State>,
    /// Held locked while it is open, so that no other store opens its folder.
    _lock: File,
}

/// What is changed under the store's lock.
pub(crate) struct State {
    /// The index.
    pub(crate) index: Index,
    /// Who is told of each change.
    listeners: Vec<Sender<Change>>,
}

impl State {
    /// Tells every listener of `change`, forgetting those gone.
    pub(crate) fn tell(&mut self, change: Change) {
        self.listeners.retain(|l| l.send(change).is_ok());
    }

    /// Dataset `id`, whole, or not found.
    pub(crate) fn entry(&self, id: Id<Dataset>) -> Result<Entry> {
        self.index.entry(id)?.ok_or_else(|| no_dataset(id))
    }
}

pub(crate) fn no_dataset(id: Id<Dataset>) -> Error {
    Error::not_found(format!("there's no dataset {id}"))
}

impl Shared {
    /// The store's lock, taken.
    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The store on disk.
pub(crate) struct DiskStore {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for DiskStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiskStore")
            .field("root", &self.shared.layout.root())
            .finish_non_exhaustive()
    }
}

impl DiskStore {
    /// The store in the folder `root`, made if it isn't there, whose times come from `clock`.
    /// Refused as busy while another store has the folder open. A dataset that was being
    /// written when the last store to open it stopped is marked incomplete, with what its
    /// folder holds.
    pub(crate) fn open(root: &std::path::Path, clock: Arc<dyn Clock>) -> Result<Self> {
        let layout = Layout::new(root)?;
        let own = layout.own();
        std::fs::create_dir_all(&own).map_err(|e| io(e, format!("making {}", own.display())))?;
        let lock = lock(&layout)?;
        let index = Index::open(&layout.index())?;
        let shared = Arc::new(Shared {
            clock,
            layout,
            state: Mutex::new(State {
                index,
                listeners: Vec::new(),
            }),
            _lock: lock,
        });
        recover::recover(&shared)?;
        Ok(Self { shared })
    }

    /// Makes project `name`, in `state`: its folder, its record, and its place in the index.
    fn add_project(&self, state: &mut State, name: &str) -> Result<Project> {
        let project = Project {
            id: Id::new(),
            name: name.to_string(),
            created: self.shared.clock.utc(),
        };
        let folder = self.shared.layout.project(name);
        let made = match std::fs::create_dir(&folder) {
            Ok(()) => true,
            // A folder the index doesn't know, such as one made by hand: it is the project's.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && folder.is_dir() => false,
            Err(e) => return Err(io(e, format!("making project {name:?}'s folder"))),
        };
        let record = folder.join(crate::layout::PROJECT);
        let added = write_json(
            &record,
            &ProjectFile {
                format: FORMAT,
                project: project.clone(),
            },
        )
        .and_then(|()| state.index.add_project(&project));
        if let Err(e) = added {
            let _ = std::fs::remove_file(&record);
            if made {
                let _ = std::fs::remove_dir(&folder);
            }
            return Err(e);
        }
        state.tell(Change::of_project(What::Created, project.id));
        Ok(project)
    }
}

/// Locks the store's folder, refused as busy if another store has it.
fn lock(layout: &Layout) -> Result<File> {
    let path = layout.lock();
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| io(e, format!("opening {}", path.display())))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(Error::busy(format!(
            "another store has {} open",
            layout.root().display()
        ))),
        Err(std::fs::TryLockError::Error(e)) => Err(io(e, format!("locking {}", path.display()))),
    }
}

/// Whether `name` may name a project: as `tetera-data-api` says, and none of the devices it
/// misses.
fn check_project_name(name: &str) -> Result<()> {
    Project::check_name(name)?;
    check_device("a project", name)
}

impl Store for DiskStore {
    fn create_project(&self, name: &str) -> Result<Project> {
        check_project_name(name)?;
        let mut state = self.shared.state();
        let projects = state.index.projects()?;
        if let Some(other) = projects.iter().find(|p| same_name(&p.name, name)) {
            return Err(Error::invalid_argument(format!(
                "a project named {:?} exists",
                other.name
            )));
        }
        self.add_project(&mut state, name)
    }

    fn ensure_project(&self, name: &str) -> Result<Project> {
        check_project_name(name)?;
        let mut state = self.shared.state();
        let projects = state.index.projects()?;
        match projects.into_iter().find(|p| same_name(&p.name, name)) {
            Some(project) => Ok(project),
            None => self.add_project(&mut state, name),
        }
    }

    fn projects(&self) -> Result<Vec<Project>> {
        let mut projects = self.shared.state().index.projects()?;
        projects.sort_by_cached_key(|p| (p.name.to_lowercase(), p.name.clone()));
        Ok(projects)
    }

    fn begin(&self, project: Id<Project>, spec: DatasetSpec) -> Result<Box<dyn DatasetWriter>> {
        Ok(Box::new(self.writer(project, spec)?))
    }

    fn list(&self, query: &Query) -> Result<Page> {
        query.check()?;
        self.shared.state().index.list(query)
    }

    fn get(&self, id: Id<Dataset>) -> Result<Dataset> {
        let state = self.shared.state();
        state.index.dataset(id)?.ok_or_else(|| no_dataset(id))
    }

    fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
        let entry = self.shared.state().entry(id)?;
        let folder = self.shared.layout.dataset(&entry.project, id);
        Ok(Box::new(DiskReader::new(entry.dataset, entry.spec, folder)))
    }

    fn delete(&self, id: Id<Dataset>) -> Result<()> {
        self.remove(id)
    }

    fn subscribe(&self) -> Receiver<Change> {
        let (tx, rx) = channel();
        self.shared.state().listeners.push(tx);
        rx
    }
}

impl DiskStore {
    /// Begins a dataset in `project`, as `spec` says: [`Store::begin`].
    pub(crate) fn writer(&self, project: Id<Project>, spec: DatasetSpec) -> Result<DiskWriter> {
        spec.check()?;
        let mut state = self.shared.state();
        let Some(project) = state.index.project(project)? else {
            return Err(Error::not_found(format!("there's no project {project}")));
        };
        if let Some(source) = spec.source
            && state.index.dataset(source)?.is_none()
        {
            return Err(no_dataset(source).context("a result's source"));
        }
        let dataset = Dataset::begun(Id::new(), project.id, &spec, self.shared.clock.utc());
        let folder = self.shared.layout.dataset(&project.name, dataset.id);
        let made = make_dataset(&folder, &dataset, &spec)
            .and_then(|image| state.index.add_dataset(&dataset, &spec).map(|()| image));
        let image = match made {
            Ok(image) => image,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&folder);
                return Err(e.context(format!("beginning dataset {:?}", spec.name)));
            }
        };
        state.tell(Change::of(What::Created, &dataset));
        drop(state);
        let writer = DiskWriter::new(Arc::clone(&self.shared), dataset, spec, folder, image);
        Ok(writer)
    }

    /// Deletes dataset `id` and its results: [`Store::delete`]. Each folder is moved to the
    /// trash, the index's rows removed at once, the changes told, and the trash emptied of
    /// them after; if a folder can't be moved, those moved are put back, and nothing changes.
    fn remove(&self, id: Id<Dataset>) -> Result<()> {
        let mut state = self.shared.state();
        let entry = state.entry(id)?;
        // It, its results, theirs, and so on.
        let mut doomed = vec![entry];
        let mut next = 0;
        while let Some(of) = doomed.get(next).map(|e| e.dataset.id) {
            for result in state.index.results(of)? {
                doomed.push(state.entry(result)?);
            }
            next += 1;
        }
        if let Some(busy) = doomed
            .iter()
            .find(|e| e.dataset.state == DatasetState::Writing)
        {
            let busy = busy.dataset.id;
            return Err(Error::busy(format!("dataset {busy} is being written")));
        }
        // Results first, as each is derived from what comes before it.
        doomed.reverse();
        let trash = self.shared.layout.trash();
        std::fs::create_dir_all(&trash)
            .map_err(|e| io(e, format!("making {}", trash.display())))?;
        let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
        let put_back = |moved: &[(PathBuf, PathBuf)]| {
            for (from, to) in moved.iter().rev() {
                let _ = std::fs::rename(to, from);
            }
        };
        for e in &doomed {
            let folder = self.shared.layout.dataset(&e.project, e.dataset.id);
            let binned = trash.join(e.dataset.id.to_string());
            match std::fs::rename(&folder, &binned) {
                Ok(()) => moved.push((folder, binned)),
                // Its folder gone already: nothing to move.
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    put_back(&moved);
                    let id = e.dataset.id;
                    return Err(Error::busy(format!(
                        "dataset {id}'s folder can't be moved, as a file in it may be open: {err}"
                    ))
                    .with_source(err));
                }
            }
        }
        let ids: Vec<_> = doomed.iter().map(|e| e.dataset.id).collect();
        if let Err(e) = state.index.remove(&ids) {
            put_back(&moved);
            return Err(e);
        }
        for e in &doomed {
            state.tell(Change::of(What::Deleted, &e.dataset));
        }
        drop(state);
        for (_, binned) in moved {
            if let Err(e) = std::fs::remove_dir_all(&binned) {
                tracing::warn!(
                    "dataset folder {} is left in the trash, to be emptied when the store next opens: {e}",
                    binned.display()
                );
            }
        }
        Ok(())
    }
}

/// Makes dataset `dataset`'s folder, `folder`: its record, what it was begun with, and its
/// image, if it holds frames.
fn make_dataset(
    folder: &std::path::Path,
    dataset: &Dataset,
    spec: &DatasetSpec,
) -> Result<Option<Image>> {
    std::fs::create_dir(folder).map_err(|e| io(e, format!("making {}", folder.display())))?;
    let metadata = Metadata {
        format: FORMAT,
        dataset: dataset.clone(),
        spec: spec.clone(),
    };
    write_json(&folder.join(crate::layout::METADATA), &metadata)?;
    let image = folder.join(crate::layout::IMAGE);
    spec.shape
        .map(|shape| Image::create(&image, spec, shape))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;
    use tetera_core::ManualClock;

    #[test]
    fn a_folder_is_opened_by_one_store_at_a_time() {
        let scratch = Scratch::new();
        let clock = Arc::new(ManualClock::default());
        let first = DiskStore::open(scratch.path(), clock.clone()).unwrap();
        let second = DiskStore::open(scratch.path(), clock.clone()).unwrap_err();
        assert_eq!(second.kind(), tetera_core::ErrorKind::Busy, "{second}");
        drop(first);
        DiskStore::open(scratch.path(), clock).unwrap();
    }

    #[test]
    fn a_project_is_a_folder_named_as_it_is_with_its_record() {
        let scratch = Scratch::new();
        let store = DiskStore::open(scratch.path(), Arc::new(ManualClock::default())).unwrap();
        let project = store.create_project("Gewebe ä").unwrap();
        let record = scratch.path().join("Gewebe ä").join("project.json");
        let file: ProjectFile = crate::folder::read_json(&record).unwrap();
        assert_eq!(file.project, project);
        for name in ["COM0", "lpt\u{b9}.txt", ".tetera"] {
            let refused = store.create_project(name).unwrap_err();
            assert_eq!(
                refused.kind(),
                tetera_core::ErrorKind::InvalidArgument,
                "{name}"
            );
            assert!(store.ensure_project(name).is_err(), "{name}");
        }
        assert_eq!(store.projects().unwrap(), vec![project]);
    }

    #[test]
    fn a_projects_folder_made_by_hand_is_taken_as_its_own() {
        let scratch = Scratch::new();
        std::fs::create_dir(scratch.path().join("Slides")).unwrap();
        std::fs::write(scratch.path().join("Slides").join("notes.txt"), b"mine").unwrap();
        let store = DiskStore::open(scratch.path(), Arc::new(ManualClock::default())).unwrap();
        store.ensure_project("Slides").unwrap();
        let notes = std::fs::read(scratch.path().join("Slides").join("notes.txt")).unwrap();
        assert_eq!(notes, b"mine", "what was there is left");
    }

    #[test]
    fn a_project_or_dataset_the_index_refuses_leaves_nothing() {
        let scratch = Scratch::new();
        let clock = Arc::new(ManualClock::default());
        let store = DiskStore::open(scratch.path(), clock).unwrap();
        let project = store.ensure_project("Slides").unwrap();
        let index = |refuse| store.shared.state().index.refuse_changes(refuse);
        index(true);
        assert!(store.create_project("Blood").is_err());
        let spec = DatasetSpec::new("burst", tetera_data_api::DatasetKind::Burst);
        assert!(store.begin(project.id, spec).is_err());
        index(false);
        let names = |folder: &std::path::Path| {
            let entries = std::fs::read_dir(folder).unwrap();
            let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name()).collect();
            names.sort();
            names
        };
        assert_eq!(names(scratch.path()), [".tetera", "Slides"]);
        assert_eq!(names(&scratch.path().join("Slides")), ["project.json"]);
        assert_eq!(store.projects().unwrap().len(), 1);
        assert_eq!(store.list(&Query::default()).unwrap().total, 0);
    }
}
