//! [`MemoryStore`]: a store in memory, for other phases' tests. It keeps every rule of
//! [`store`](crate::store), as the store on disk does (P1.07), and passes the same
//! [`contract`](crate::contract) suite; it forgets everything when its last clone drops. An
//! artifact in parts (ADR-0047) holds its parts in its writer until it finishes, and its
//! reader finds each by its name, folded, in a map of them.

use crate::artifact::{Artifact, ArtifactKind, NewArtifact};
use crate::change::{Change, What};
use crate::dataset::{Dataset, DatasetKind, DatasetSpec, DatasetState, Project};
use crate::name::{folded, same_name};
use crate::parts::{Part, PartNames, Parts};
use crate::record::{FrameEntry, FrameRecord};
use crate::store::{DatasetReader, DatasetWriter, Page, PartsWriter, Query, Store};
use std::collections::{BTreeMap, HashMap, HashSet};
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
    /// Its artifacts being written in parts: their names, which no other may take meanwhile.
    writing: Vec<Writing>,
}

struct StoredFrame {
    entry: FrameEntry,
    pixels: Vec<u8>,
}

struct StoredArtifact {
    artifact: Artifact,
    bytes: Vec<u8>,
    /// Its parts, if it was written in parts.
    parts: Option<StoredParts>,
}

/// An artifact's parts, kept.
struct StoredParts {
    record: Parts,
    /// Each part and its bytes, in the order written.
    parts: Vec<(Part, Vec<u8>)>,
    /// Where each is in `parts`, by its name, folded.
    by_name: HashMap<String, usize>,
}

/// An artifact being written in parts, by its writer: the names it holds.
struct Writing {
    id: Id<Artifact>,
    name: String,
    /// Its parts' folder, once its first part names it.
    folder: Option<String>,
}

impl Kept {
    /// Why an artifact, or an artifact's folder of parts, can't be named `name`: if an
    /// artifact of the dataset has the name, or has it as its parts' folder, whatever its
    /// case, whether it is kept or being written.
    fn taken(&self, name: &str) -> Option<&'static str> {
        let kept = self.artifacts.iter().map(|a| a.artifact.name.as_str());
        let writing = self.writing.iter().map(|w| w.name.as_str());
        if kept.chain(writing).any(|n| same_name(n, name)) {
            return Some("another of its artifacts has that name");
        }
        let kept = (self.artifacts.iter()).filter_map(|a| a.parts.as_ref());
        let writing = self.writing.iter().filter_map(|w| w.folder.as_deref());
        let mut folders = kept.map(|p| p.record.folder.as_str()).chain(writing);
        if folders.any(|f| same_name(f, name)) {
            return Some("an artifact's parts are in a folder of that name");
        }
        None
    }

    /// Where artifact `id`, being written in parts, is in `writing`, while its dataset's writer
    /// lasts: refused once that has ended, and abandoned it.
    fn parting(&self, id: Id<Artifact>, name: &str) -> Result<usize> {
        let at = self.writing.iter().position(|w| w.id == id);
        at.ok_or_else(|| {
            Error::invalid_argument(format!(
                "artifact {name:?} of dataset {}: the dataset's writer has ended, and it was \
                 abandoned",
                self.dataset.id
            ))
        })
    }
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
            writing: Vec::new(),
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

    /// Ends it in `state`, for `reason`: refused, and still open, if `check` refuses, or if
    /// it would finish while an artifact of it is being written in parts. Ended otherwise,
    /// its artifacts being written in parts are abandoned.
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
        if state == DatasetState::Complete
            && let Some(writing) = kept.writing.first()
        {
            return Err(Error::invalid_argument(format!(
                "dataset {}'s artifact {:?} is being written in parts: finish it or abandon it \
                 first",
                self.id, writing.name
            )));
        }
        check(&kept.dataset)?;
        kept.writing.clear();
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
        if let Some(why) = kept.taken(&artifact.name) {
            return refuse(why);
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
            parts: None,
        }));
        all.tell(change);
        Ok(info)
    }

    fn attach_parts<'w>(&mut self, artifact: NewArtifact) -> Result<Box<dyn PartsWriter + 'w>>
    where
        Self: 'w,
    {
        self.check_open()?;
        artifact.check()?;
        let mut all = self.shared.state();
        let kept = all.kept_mut(self.id)?;
        let refuse = |why: &str| {
            Err(Error::invalid_argument(format!(
                "artifact {:?} of dataset {}: {why}",
                artifact.name, self.id
            )))
        };
        if artifact.kind == ArtifactKind::Thumbnail {
            return refuse("a thumbnail is attached whole, not in parts");
        }
        if let Some(why) = kept.taken(&artifact.name) {
            return refuse(why);
        }
        if let Some(frame) = artifact.frame
            && frame >= kept.dataset.frames
        {
            return refuse("it is of a frame not yet written");
        }
        let id = Id::new();
        kept.writing.push(Writing {
            id,
            name: artifact.name.clone(),
            folder: None,
        });
        Ok(Box::new(MemoryParts {
            shared: Arc::clone(&self.shared),
            dataset: self.id,
            id,
            artifact,
            names: PartNames::new(),
            parts: Vec::new(),
            written: 0,
            bytes: 0,
            ended: false,
        }))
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

/// Writes one artifact of a [`MemoryStore`]'s dataset in parts, holding them until it
/// finishes.
struct MemoryParts {
    shared: Arc<Shared>,
    dataset: Id<Dataset>,
    /// The artifact's ID, as it will be kept.
    id: Id<Artifact>,
    artifact: NewArtifact,
    names: PartNames,
    /// Each part and its bytes, in the order written, until it finishes.
    parts: Vec<(Part, Vec<u8>)>,
    /// How many parts it wrote.
    written: u64,
    /// Their bytes, all told.
    bytes: u64,
    /// Once it finishes, is abandoned or is dropped.
    ended: bool,
}

impl MemoryParts {
    fn check_open(&self) -> Result<()> {
        if self.ended {
            return Err(Error::invalid_argument(format!(
                "artifact {:?} of dataset {}: its writer of parts has ended",
                self.artifact.name, self.dataset
            )));
        }
        Ok(())
    }
}

impl PartsWriter for MemoryParts {
    fn written(&self) -> u64 {
        self.written
    }

    fn part(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.check_open()?;
        self.names.check(name)?;
        let mut all = self.shared.state();
        let kept = all.kept_mut(self.dataset)?;
        let at = kept.parting(self.id, &self.artifact.name)?;
        if self.names.is_empty() {
            let (folder, _) = name.split_once('/').unwrap_or((name, ""));
            if let Some(why) = kept.taken(folder) {
                return Err(Error::invalid_argument(format!(
                    "part {name:?} of artifact {:?}: its folder, `{folder}`, can't be taken: {why}",
                    self.artifact.name
                )));
            }
            kept.writing[at].folder = Some(folder.to_owned());
        }
        self.names.take(name)?;
        let part = Part::new(name, bytes.len() as u64);
        self.parts.push((part, bytes.to_vec()));
        self.written += 1;
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    fn finish(&mut self, bytes: &[u8]) -> Result<Parts> {
        self.check_open()?;
        let now = self.shared.clock.utc();
        let mut all = self.shared.state();
        let kept = all.kept_mut(self.dataset)?;
        let at = kept.parting(self.id, &self.artifact.name)?;
        let Some(folder) = kept.writing[at].folder.clone() else {
            return Err(Error::invalid_argument(format!(
                "artifact {:?} of dataset {} has no part yet: attach it whole instead",
                self.artifact.name, self.dataset
            )));
        };
        let artifact = Artifact {
            id: self.id,
            ..Artifact::of(&self.artifact, self.dataset, bytes, now)
        };
        let record = Parts::new(artifact.clone(), folder, self.written(), self.bytes);
        kept.writing.remove(at);
        let dataset = &mut kept.dataset;
        dataset.artifacts += 1;
        dataset.bytes += artifact.bytes + self.bytes;
        let change = Change::of(What::Updated, dataset);
        let parts = std::mem::take(&mut self.parts);
        let by_name = (parts.iter().enumerate())
            .map(|(at, (part, _))| (folded(&part.name), at))
            .collect();
        kept.artifacts.push(Arc::new(StoredArtifact {
            artifact,
            bytes: bytes.to_vec(),
            parts: Some(StoredParts {
                record: record.clone(),
                parts,
                by_name,
            }),
        }));
        all.tell(change);
        self.ended = true;
        Ok(record)
    }

    fn abandon(&mut self) -> Result<()> {
        self.check_open()?;
        self.ended = true;
        self.parts = Vec::new();
        let mut all = self.shared.state();
        let kept = all.kept_mut(self.dataset)?;
        let at = kept.parting(self.id, &self.artifact.name)?;
        kept.writing.remove(at);
        Ok(())
    }
}

impl Drop for MemoryParts {
    fn drop(&mut self) {
        if !self.ended {
            let _ = self.abandon();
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
        Ok(self.artifact(id)?.bytes.clone())
    }

    fn parts(&self) -> Result<Vec<Parts>> {
        let parted = self.artifacts.iter().filter_map(|a| a.parts.as_ref());
        Ok(parted.map(|p| p.record.clone()).collect())
    }

    fn artifact_parts(&self, id: Id<Artifact>, from: u64, count: usize) -> Result<Vec<Part>> {
        let Some(parts) = &self.artifact(id)?.parts else {
            return Ok(Vec::new());
        };
        let from = usize::try_from(from).unwrap_or(usize::MAX);
        let page = parts.parts.iter().skip(from).take(count);
        Ok(page.map(|(part, _)| part.clone()).collect())
    }

    fn artifact_part(&self, id: Id<Artifact>, name: &str) -> Result<Vec<u8>> {
        let artifact = self.artifact(id)?;
        let parts = artifact.parts.as_ref();
        let found = parts.and_then(|p| Some(&p.parts[*p.by_name.get(&folded(name))?].1));
        found.cloned().ok_or_else(|| {
            Error::not_found(format!(
                "artifact {:?} of dataset {} has no part {name:?}",
                artifact.artifact.name, self.dataset.id
            ))
        })
    }
}

impl MemoryReader {
    /// Artifact `id`, as it was when the dataset was opened.
    fn artifact(&self, id: Id<Artifact>) -> Result<&StoredArtifact> {
        let artifact = self.artifacts.iter().find(|a| a.artifact.id == id);
        artifact.map(|a| &**a).ok_or_else(|| {
            Error::not_found(format!("dataset {} has no artifact {id}", self.dataset.id))
        })
    }
}
