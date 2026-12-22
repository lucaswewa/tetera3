//! [`MemoryStore`]: a store in memory, for other phases' tests. It keeps every rule of
//! [`store`](crate::store), as the store on disk does (P1.07), and passes the same
//! [`contract`](crate::contract) suite; it forgets everything when its last clone drops.

use crate::artifact::{Artifact, ArtifactKind, NewArtifact};
use crate::change::{Change, What};
use crate::dataset::{Dataset, DatasetKind, DatasetSpec, DatasetState, Project};
use crate::name::same_name;
use crate::record::{FrameEntry, FrameRecord};
use crate::store::{DatasetReader, DatasetWriter, Page, Query, Store};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_core::{Clock, Error, Frame, Id, Result};

/// A store in memory. Cloning it shares the same store.
#[derive(Clone)]
pub struct MemoryStore {
    shared: Arc<Shared>,
}

struct Shared {
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    projects: Vec<Project>,
    /// By ID, so the oldest first.
    datasets: BTreeMap<Id<Dataset>, Kept>,
    listeners: Vec<Sender<Change>>,
}

/// A dataset, with all it holds.
struct Kept {
    dataset: Dataset,
    spec: DatasetSpec,
    frames: Vec<Arc<StoredFrame>>,
    artifacts: Vec<Arc<StoredArtifact>>,
    /// The places of the frames written, by [`Place::key`](crate::Place::key).
    places: HashSet<[Option<u32>; 4]>,
}

struct StoredFrame {
    entry: FrameEntry,
    pixels: Vec<u8>,
}

struct StoredArtifact {
    artifact: Artifact,
    bytes: Vec<u8>,
}

impl State {
    /// Tells every listener of `change`, forgetting those gone.
    fn tell(&mut self, change: Change) {
        self.listeners.retain(|l| l.send(change).is_ok());
    }

    fn kept(&self, id: Id<Dataset>) -> Result<&Kept> {
        self.datasets.get(&id).ok_or_else(|| no_dataset(id))
    }

    fn kept_mut(&mut self, id: Id<Dataset>) -> Result<&mut Kept> {
        self.datasets.get_mut(&id).ok_or_else(|| no_dataset(id))
    }

    fn add_project(&mut self, name: &str, clock: &dyn Clock) -> Project {
        let project = Project {
            id: Id::new(),
            name: name.to_string(),
            created: clock.utc(),
        };
        self.projects.push(project.clone());
        self.tell(Change::of_project(What::Created, project.id));
        project
    }
}

fn no_dataset(id: Id<Dataset>) -> Error {
    Error::not_found(format!("there's no dataset {id}"))
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl MemoryStore {
    /// An empty store, whose times come from `clock`.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            shared: Arc::new(Shared {
                clock,
                state: Mutex::new(State::default()),
            }),
        }
    }
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.shared.state();
        f.debug_struct("MemoryStore")
            .field("projects", &state.projects.len())
            .field("datasets", &state.datasets.len())
            .finish()
    }
}

impl Store for MemoryStore {
    fn create_project(&self, name: &str) -> Result<Project> {
        Project::check_name(name)?;
        let mut state = self.shared.state();
        if let Some(other) = state.projects.iter().find(|p| same_name(&p.name, name)) {
            return Err(Error::invalid_argument(format!(
                "a project named {:?} exists",
                other.name
            )));
        }
        Ok(state.add_project(name, &*self.shared.clock))
    }

    fn ensure_project(&self, name: &str) -> Result<Project> {
        Project::check_name(name)?;
        let mut state = self.shared.state();
        match state.projects.iter().find(|p| same_name(&p.name, name)) {
            Some(project) => Ok(project.clone()),
            None => Ok(state.add_project(name, &*self.shared.clock)),
        }
    }

    fn projects(&self) -> Result<Vec<Project>> {
        let mut projects = self.shared.state().projects.clone();
        projects.sort_by_cached_key(|p| (p.name.to_lowercase(), p.name.clone()));
        Ok(projects)
    }

    fn begin(&self, project: Id<Project>, spec: DatasetSpec) -> Result<Box<dyn DatasetWriter>> {
        spec.check()?;
        let mut state = self.shared.state();
        if !state.projects.iter().any(|p| p.id == project) {
            return Err(Error::not_found(format!("there's no project {project}")));
        }
        if let Some(source) = spec.source {
            state
                .kept(source)
                .map_err(|e| e.context("a result's source"))?;
        }
        let dataset = Dataset::begun(Id::new(), project, &spec, self.shared.clock.utc());
        let id = dataset.id;
        state.tell(Change::of(What::Created, &dataset));
        let kept = Kept {
            dataset,
            spec,
            frames: Vec::new(),
            artifacts: Vec::new(),
            places: HashSet::new(),
        };
        state.datasets.insert(id, kept);
        Ok(Box::new(MemoryWriter {
            shared: Arc::clone(&self.shared),
            id,
            open: true,
            written: 0,
        }))
    }

    fn list(&self, query: &Query) -> Result<Page> {
        query.check()?;
        let state = self.shared.state();
        let newest_first = state.datasets.values().rev().map(|k| &k.dataset);
        let matching: Vec<&Dataset> = newest_first.filter(|d| query.matches(d)).collect();
        let skip = usize::try_from(query.offset).unwrap_or(usize::MAX);
        let page = matching.iter().skip(skip).take(query.limit as usize);
        Ok(Page {
            datasets: page.map(|d| (*d).clone()).collect(),
            total: matching.len() as u64,
            offset: query.offset,
        })
    }

    fn get(&self, id: Id<Dataset>) -> Result<Dataset> {
        Ok(self.shared.state().kept(id)?.dataset.clone())
    }

    fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
        let state = self.shared.state();
        let kept = state.kept(id)?;
        Ok(Box::new(MemoryReader {
            dataset: kept.dataset.clone(),
            spec: kept.spec.clone(),
            frames: kept.frames.clone(),
            artifacts: kept.artifacts.clone(),
        }))
    }

    fn delete(&self, id: Id<Dataset>) -> Result<()> {
        let mut state = self.shared.state();
        state.kept(id)?;
        // It, its results, theirs, and so on.
        let mut doomed = vec![id];
        let mut next = 0;
        while let Some(&of) = doomed.get(next) {
            let results = state.datasets.values().map(|k| &k.dataset);
            let results = results.filter(|d| d.source == Some(of)).map(|d| d.id);
            doomed.extend(results.collect::<Vec<_>>());
            next += 1;
        }
        let busy = doomed.iter().filter_map(|d| state.datasets.get(d));
        if let Some(busy) = busy
            .map(|k| &k.dataset)
            .find(|d| d.state == DatasetState::Writing)
        {
            return Err(Error::busy(format!("dataset {} is being written", busy.id)));
        }
        for d in doomed.iter().rev() {
            if let Some(kept) = state.datasets.remove(d) {
                state.tell(Change::of(What::Deleted, &kept.dataset));
            }
        }
        Ok(())
    }

    fn subscribe(&self) -> Receiver<Change> {
        let (tx, rx) = channel();
        self.shared.state().listeners.push(tx);
        rx
    }
}

/// Writes one dataset of a [`MemoryStore`].
struct MemoryWriter {
    shared: Arc<Shared>,
    id: Id<Dataset>,
    /// Until it finishes, is abandoned or is dropped.
    open: bool,
    written: u64,
}

impl MemoryWriter {
    fn check_open(&self) -> Result<()> {
        if self.open {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "dataset {}'s writer has ended",
            self.id
        )))
    }

    /// Ends it in `state`, for `reason`: refused, and still open, if `check` refuses.
    fn end(
        &mut self,
        state: DatasetState,
        reason: Option<String>,
        check: impl FnOnce(&Dataset) -> Result<()>,
    ) -> Result<Dataset> {
        self.check_open()?;
        let now = self.shared.clock.utc();
        let mut all = self.shared.state();
        let kept = all.kept_mut(self.id)?;
        check(&kept.dataset)?;
        let dataset = &mut kept.dataset;
        dataset.state = state;
        dataset.reason = reason;
        dataset.finished = Some(now);
        let dataset = dataset.clone();
        all.tell(Change::of(What::Finished, &dataset));
        self.open = false;
        Ok(dataset)
    }
}

impl DatasetWriter for MemoryWriter {
    fn id(&self) -> Id<Dataset> {
        self.id
    }

    fn written(&self) -> u64 {
        self.written
    }

    fn write(&mut self, frame: &Frame, record: FrameRecord) -> Result<u64> {
        self.check_open()?;
        record.check()?;
        let mut all = self.shared.state();
        let kept = all.kept_mut(self.id)?;
        let dataset = &kept.dataset;
        let shape = dataset.shape.ok_or_else(|| {
            Error::invalid_argument(format!("dataset {} holds no frames", self.id))
        })?;
        let pixels = shape.pack(frame)?;
        dataset.kind.check_place(&record.place)?;
        let most = dataset
            .kind
            .most_frames()
            .into_iter()
            .chain(dataset.planned);
        if let Some(most) = most.min()
            && dataset.frames >= most
        {
            return Err(Error::invalid_argument(format!(
                "dataset {} holds the {most} frames it may",
                self.id
            )));
        }
        let key = record.place.key();
        if key != [None; 4] && kept.places.contains(&key) {
            return Err(Error::invalid_argument(format!(
                "another frame of dataset {} is at {:?}",
                self.id, record.place
            )));
        }
        let index = dataset.frames;
        let entry = FrameEntry {
            index,
            meta: frame.meta().clone(),
            record,
        };
        kept.places.insert(key);
        let dataset = &mut kept.dataset;
        dataset.frames += 1;
        dataset.bytes += pixels.len() as u64;
        dataset.first.get_or_insert_with(|| entry.clone());
        let change = Change::of(What::Updated, dataset);
        kept.frames.push(Arc::new(StoredFrame { entry, pixels }));
        all.tell(change);
        self.written += 1;
        Ok(index)
    }

    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact> {
        self.check_open()?;
        artifact.check()?;
        let now = self.shared.clock.utc();
        let mut all = self.shared.state();
        let kept = all.kept_mut(self.id)?;
        let refuse = |why: &str| {
            Err(Error::invalid_argument(format!(
                "artifact {:?} of dataset {}: {why}",
                artifact.name, self.id
            )))
        };
        if kept
            .artifacts
            .iter()
            .any(|a| same_name(&a.artifact.name, &artifact.name))
        {
            return refuse("another of its artifacts has that name");
        }
        let thumbnail = artifact.kind == ArtifactKind::Thumbnail;
        if thumbnail && kept.dataset.thumbnail.is_some() {
            return refuse("it has a thumbnail");
        }
        if let Some(frame) = artifact.frame
            && frame >= kept.dataset.frames
        {
            return refuse("it is of a frame not yet written");
        }
        let info = Artifact::of(&artifact, self.id, bytes, now);
        let dataset = &mut kept.dataset;
        if thumbnail {
            dataset.thumbnail = Some(info.id);
        }
        dataset.artifacts += 1;
        dataset.bytes += info.bytes;
        let change = Change::of(What::Updated, dataset);
        kept.artifacts.push(Arc::new(StoredArtifact {
            artifact: info.clone(),
            bytes: bytes.to_vec(),
        }));
        all.tell(change);
        Ok(info)
    }

    fn finish(&mut self) -> Result<Dataset> {
        self.end(DatasetState::Complete, None, |dataset| {
            if dataset.kind == DatasetKind::Capture && dataset.frames == 0 {
                return Err(Error::invalid_argument(format!(
                    "capture {} has no frame yet",
                    dataset.id
                )));
            }
            if dataset.frames == 0 && dataset.artifacts == 0 {
                return Err(Error::invalid_argument(format!(
                    "dataset {} holds nothing: abandon it instead",
                    dataset.id
                )));
            }
            Ok(())
        })
    }

    fn abandon(&mut self, reason: &str) -> Result<Dataset> {
        let reason = match reason.trim() {
            "" => "it was abandoned",
            reason => reason,
        };
        self.end(DatasetState::Incomplete, Some(reason.to_string()), |_| {
            Ok(())
        })
    }
}

impl Drop for MemoryWriter {
    fn drop(&mut self) {
        if self.open {
            let reason = Some("its writer was dropped before it finished".to_string());
            let _ = self.end(DatasetState::Incomplete, reason, |_| Ok(()));
        }
    }
}

/// A dataset of a [`MemoryStore`], as it was when it was opened.
struct MemoryReader {
    dataset: Dataset,
    spec: DatasetSpec,
    frames: Vec<Arc<StoredFrame>>,
    artifacts: Vec<Arc<StoredArtifact>>,
}

impl DatasetReader for MemoryReader {
    fn dataset(&self) -> &Dataset {
        &self.dataset
    }

    fn spec(&self) -> &DatasetSpec {
        &self.spec
    }

    fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>> {
        let from = usize::try_from(from).unwrap_or(usize::MAX);
        let page = self.frames.iter().skip(from).take(count);
        Ok(page.map(|f| f.entry.clone()).collect())
    }

    fn pixels(&self, index: u64) -> Result<Vec<u8>> {
        let frame = usize::try_from(index).ok().and_then(|i| self.frames.get(i));
        frame.map(|f| f.pixels.clone()).ok_or_else(|| {
            Error::not_found(format!(
                "dataset {} holds {} frames, not frame {index}",
                self.dataset.id,
                self.frames.len()
            ))
        })
    }

    fn artifacts(&self) -> Result<Vec<Artifact>> {
        Ok(self.artifacts.iter().map(|a| a.artifact.clone()).collect())
    }

    fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>> {
        let artifact = self.artifacts.iter().find(|a| a.artifact.id == id);
        artifact.map(|a| a.bytes.clone()).ok_or_else(|| {
            Error::not_found(format!("dataset {} has no artifact {id}", self.dataset.id))
        })
    }
}
