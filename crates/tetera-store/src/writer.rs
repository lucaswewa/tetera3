//! A dataset's writer on disk. Each frame is written to the image and its entry appended to
//! `frames.jsonl`, each artifact's bytes to a file of its own and its record appended to
//! `artifacts.jsonl`, all synced; then the dataset's record is committed to the index and the
//! change told, under the store's lock. What is refused, or fails part way, is taken away again,
//! so that it changes nothing. The writer ends once: finished, abandoned, or dropped, when it
//! leaves its dataset incomplete; its record is written to `metadata.json` then.
//!
//! An artifact in parts (ADR-0047) is written into a folder of its own in the dataset's
//! `artifacts`, `.partial-<ID>`: each part a file at its name, not synced, as a pyramid's tiles
//! are many. At its finish its list of parts, `.parts.jsonl`, is written beside them and synced,
//! the folder renamed as its parts name it, its own bytes written and synced, and its record
//! appended, as an artifact attached whole is. Abandoned, or left as its dataset's writer ends,
//! its folder is taken away. The dataset's writer and the writers of its artifacts in parts
//! share what they write under one lock, [`Writing`]'s, which is taken before the store's.

use crate::folder::{ArtifactLine, Lines, Metadata, PartsLine, write_json, write_new};
use crate::image::Image;
use crate::layout::{ARTIFACTS, FILES, FORMAT, FRAMES, METADATA, PARTIAL, PARTS, io, json};
use crate::store::Shared;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_core::{Error, Frame, Id, Result};
use tetera_data_api::name::same_name;
use tetera_data_api::parts::PartNames;
use tetera_data_api::{
    Artifact, ArtifactKind, Change, Dataset, DatasetKind, DatasetSpec, DatasetState, DatasetWriter,
    FrameEntry, FrameRecord, NewArtifact, Part, Parts, PartsWriter, What,
};

/// Why a dataset whose writer was dropped is incomplete.
pub(crate) const DROPPED: &str = "its writer was dropped before it finished";

/// Writes one dataset of a [`DiskStore`](crate::store::DiskStore).
pub(crate) struct DiskWriter {
    writing: Arc<Mutex<Writing>>,
}

/// A dataset being written: what its writer and the writers of its artifacts in parts share.
struct Writing {
    shared: Arc<Shared>,
    /// Its record, as the index has it.
    dataset: Dataset,
    spec: DatasetSpec,
    folder: PathBuf,
    image: Option<Image>,
    /// Its frames' entries, once one is written.
    frames: Option<Lines>,
    /// Its artifacts' records, once one is attached.
    artifacts: Option<Lines>,
    /// The places of the frames written, by [`Place::key`](tetera_data_api::Place::key).
    places: HashSet<[Option<u32>; 4]>,
    /// The names of its artifacts.
    names: Vec<String>,
    /// The folders of its artifacts in parts.
    folders: Vec<String>,
    /// Its artifacts being written in parts.
    parting: Vec<Parting>,
    /// Until it finishes, is abandoned or is dropped.
    open: bool,
    /// From when an end writes its `metadata.json`, which a store opened after a crash takes as
    /// the truth: it may be ended again, but takes nothing more, as that wouldn't be counted.
    ending: bool,
}

/// An artifact being written in parts: the names it holds, which no other may take meanwhile.
struct Parting {
    id: Id<Artifact>,
    name: String,
    /// Its parts' folder, once its first part names it.
    folder: Option<String>,
}

/// `writing`, locked, whatever a thread that panicked holding it left: each change it holds is
/// made whole or taken away before its lock is let go.
fn lock(writing: &Mutex<Writing>) -> MutexGuard<'_, Writing> {
    writing.lock().unwrap_or_else(PoisonError::into_inner)
}

impl DiskWriter {
    pub(crate) fn new(
        shared: Arc<Shared>,
        dataset: Dataset,
        spec: DatasetSpec,
        folder: PathBuf,
        image: Option<Image>,
    ) -> Self {
        let writing = Writing {
            shared,
            dataset,
            spec,
            folder,
            image,
            frames: None,
            artifacts: None,
            places: HashSet::new(),
            names: Vec::new(),
            folders: Vec::new(),
            parting: Vec::new(),
            open: true,
            ending: false,
        };
        Self {
            writing: Arc::new(Mutex::new(writing)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Writing> {
        lock(&self.writing)
    }
}

impl Writing {
    fn check_open(&self) -> Result<()> {
        if self.open {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "dataset {}'s writer has ended",
            self.dataset.id
        )))
    }

    /// Refuses a frame, an artifact or a part once it has ended, or begun to: once an end has
    /// written its `metadata.json`, though the end then failed.
    fn check_taking(&self) -> Result<()> {
        self.check_open()?;
        if self.ending {
            return Err(Error::invalid_argument(format!(
                "dataset {}'s writer has begun to end, and takes nothing more: finish or abandon it again",
                self.dataset.id
            )));
        }
        Ok(())
    }

    /// Why an artifact, or an artifact's folder of parts, can't be named `name`: if an artifact
    /// of the dataset has the name, or has it as its parts' folder, whatever its case, whether
    /// it is kept or being written in parts.
    fn taken(&self, name: &str) -> Option<&'static str> {
        let writing = self.parting.iter().map(|p| &p.name);
        if self.names.iter().chain(writing).any(|n| same_name(n, name)) {
            return Some("another of its artifacts has that name");
        }
        let writing = self.parting.iter().filter_map(|p| p.folder.as_ref());
        if self
            .folders
            .iter()
            .chain(writing)
            .any(|f| same_name(f, name))
        {
            return Some("an artifact's parts are in a folder of that name");
        }
        None
    }

    /// Where artifact `id`, being written in parts, is in `parting`, while the dataset's writer
    /// lasts: refused once that has ended, and abandoned it.
    fn parting(&self, id: Id<Artifact>, name: &str) -> Result<usize> {
        let at = self.parting.iter().position(|p| p.id == id);
        at.ok_or_else(|| {
            Error::invalid_argument(format!(
                "artifact {name:?} of dataset {}: the dataset's writer has ended, and it was \
                 abandoned",
                self.dataset.id
            ))
        })
    }

    /// The folder artifact `id` is written in while it is in parts.
    fn partial(&self, id: Id<Artifact>) -> PathBuf {
        self.folder.join(FILES).join(format!("{PARTIAL}{id}"))
    }

    /// Commits `dataset`, its record changed, to the index, and tells of it as `what`: its
    /// record then, or the index's error, when nothing has changed.
    fn commit(&mut self, dataset: Dataset, what: What) -> Result<()> {
        let now = self.shared.clock.utc();
        let mut state = self.shared.state();
        state.index.put_dataset(&dataset, now)?;
        state.tell(Change::of(what, &dataset));
        drop(state);
        self.dataset = dataset;
        Ok(())
    }

    /// The file of lines `name` in its folder, opened once.
    fn lines<'a>(folder: &Path, lines: &'a mut Option<Lines>, name: &str) -> Result<&'a mut Lines> {
        if lines.is_none() {
            *lines = Some(Lines::open(&folder.join(name))?);
        }
        Ok(lines.as_mut().expect("opened"))
    }

    /// Ends it in `state`, for `reason`: refused, and still open, if `check` refuses, or if it
    /// would finish while an artifact of it is being written in parts. Ended otherwise, its
    /// artifacts being written in parts are abandoned, and their folders taken away.
    fn end(
        &mut self,
        state: DatasetState,
        reason: Option<String>,
        check: impl FnOnce(&Dataset) -> Result<()>,
    ) -> Result<Dataset> {
        self.check_open()?;
        if state == DatasetState::Complete
            && let Some(parting) = self.parting.first()
        {
            return Err(Error::invalid_argument(format!(
                "dataset {}'s artifact {:?} is being written in parts: finish it or abandon it \
                 first",
                self.dataset.id, parting.name
            )));
        }
        check(&self.dataset)?;
        let mut dataset = self.dataset.clone();
        dataset.state = state;
        dataset.reason = reason;
        dataset.finished = Some(self.shared.clock.utc());
        if let Some(image) = &mut self.image {
            image.settle(dataset.frames)?;
        }
        let metadata = Metadata {
            format: FORMAT,
            dataset: dataset.clone(),
            spec: self.spec.clone(),
        };
        // From here a store opened after a crash would take the dataset as `metadata.json` says.
        self.ending = true;
        write_json(&self.folder.join(METADATA), &metadata)?;
        self.commit(dataset, What::Finished)?;
        self.open = false;
        // Its files let go: Windows moves no folder with a file open in it, as deleting does.
        (self.frames, self.artifacts, self.image) = (None, None, None);
        self.parting.clear();
        self.sweep();
        Ok(self.dataset.clone())
    }

    /// Takes away every folder of an artifact that was being written in parts: those its
    /// writers left as the dataset ended, and any whose taking away failed before.
    fn sweep(&self) {
        let files = self.folder.join(FILES);
        let Ok(entries) = std::fs::read_dir(&files) else {
            return;
        };
        for entry in entries.flatten() {
            let partial = entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with(PARTIAL));
            if partial && let Err(e) = std::fs::remove_dir_all(entry.path()) {
                tracing::warn!(
                    "{}, an artifact abandoned in parts, is left: {e}",
                    entry.path().display()
                );
            }
        }
    }

    fn write(&mut self, frame: &Frame, record: FrameRecord) -> Result<u64> {
        self.check_taking()?;
        record.check()?;
        let id = self.dataset.id;
        let shape = self
            .dataset
            .shape
            .ok_or_else(|| Error::invalid_argument(format!("dataset {id} holds no frames")))?;
        let pixels = shape.pack(frame)?;
        self.dataset.kind.check_place(&record.place)?;
        let most = self
            .dataset
            .kind
            .most_frames()
            .into_iter()
            .chain(self.dataset.planned);
        if let Some(most) = most.min()
            && self.dataset.frames >= most
        {
            return Err(Error::invalid_argument(format!(
                "dataset {id} holds the {most} frames it may"
            )));
        }
        let key = record.place.key();
        if key != [None; 4] && self.places.contains(&key) {
            return Err(Error::invalid_argument(format!(
                "another frame of dataset {id} is at {:?}",
                record.place
            )));
        }
        let index = self.dataset.frames;
        let entry = FrameEntry {
            index,
            meta: frame.meta().clone(),
            record,
        };
        let (line, kept) = line_of(&entry)?;
        let image = self.image.as_mut().ok_or_else(|| {
            Error::internal(format!("dataset {id} holds frames, but has no image"))
        })?;
        image.write(index, &pixels)?;
        let appended = Self::lines(&self.folder, &mut self.frames, FRAMES)
            .and_then(|lines| lines.append(&line));
        let at = match appended {
            Ok(at) => at,
            Err(e) => {
                let _ = image.unwrite(index);
                return Err(e);
            }
        };
        let mut dataset = self.dataset.clone();
        dataset.frames += 1;
        dataset.bytes += pixels.len() as u64;
        dataset.first.get_or_insert(kept);
        if let Err(e) = self.commit(dataset, What::Updated) {
            if let Some(lines) = &mut self.frames {
                let _ = lines.cut(at);
            }
            if let Some(image) = &self.image {
                let _ = image.unwrite(index);
            }
            return Err(e);
        }
        self.places.insert(key);
        Ok(index)
    }

    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact> {
        self.check_taking()?;
        artifact.check()?;
        let id = self.dataset.id;
        let refuse = |why: &str| {
            Err(Error::invalid_argument(format!(
                "artifact {:?} of dataset {id}: {why}",
                artifact.name
            )))
        };
        if let Some(why) = self.taken(&artifact.name) {
            return refuse(why);
        }
        let thumbnail = artifact.kind == ArtifactKind::Thumbnail;
        if thumbnail && self.dataset.thumbnail.is_some() {
            return refuse("it has a thumbnail");
        }
        if let Some(frame) = artifact.frame
            && frame >= self.dataset.frames
        {
            return refuse("it is of a frame not yet written");
        }
        let info = Artifact::of(&artifact, id, bytes, self.shared.clock.utc());
        let line = ArtifactLine::whole(info.clone()).line()?;
        let files = self.folder.join(FILES);
        std::fs::create_dir_all(&files)
            .map_err(|e| io(e, format!("making {}", files.display())))?;
        let file = files.join(&info.name);
        write_new(&file, bytes)?;
        let appended = Self::lines(&self.folder, &mut self.artifacts, ARTIFACTS)
            .and_then(|lines| lines.append(&line));
        let at = match appended {
            Ok(at) => at,
            Err(e) => {
                let _ = std::fs::remove_file(&file);
                return Err(e);
            }
        };
        let mut dataset = self.dataset.clone();
        if thumbnail {
            dataset.thumbnail = Some(info.id);
        }
        dataset.artifacts += 1;
        dataset.bytes += info.bytes;
        if let Err(e) = self.commit(dataset, What::Updated) {
            if let Some(lines) = &mut self.artifacts {
                let _ = lines.cut(at);
            }
            let _ = std::fs::remove_file(&file);
            return Err(e);
        }
        self.names.push(info.name.clone());
        Ok(info)
    }

    /// Begins `artifact` in parts, as [`DatasetWriter::attach_parts`] says: its ID.
    fn begin_parts(&mut self, artifact: &NewArtifact) -> Result<Id<Artifact>> {
        self.check_taking()?;
        artifact.check()?;
        let refuse = |why: &str| {
            Err(Error::invalid_argument(format!(
                "artifact {:?} of dataset {}: {why}",
                artifact.name, self.dataset.id
            )))
        };
        if artifact.kind == ArtifactKind::Thumbnail {
            return refuse("a thumbnail is attached whole, not in parts");
        }
        if let Some(why) = self.taken(&artifact.name) {
            return refuse(why);
        }
        if let Some(frame) = artifact.frame
            && frame >= self.dataset.frames
        {
            return refuse("it is of a frame not yet written");
        }
        let id = Id::new();
        self.parting.push(Parting {
            id,
            name: artifact.name.clone(),
            folder: None,
        });
        Ok(id)
    }
}

/// `entry` as a line of JSON, and the entry as it reads back from it, as the store keeps it: a
/// number JSON can't hold, such as one that isn't finite, is refused.
fn line_of(entry: &FrameEntry) -> Result<(String, FrameEntry)> {
    let what = |e| json(e, format!("frame {}'s entry", entry.index));
    let line = serde_json::to_string(entry).map_err(what)?;
    match serde_json::from_str::<FrameEntry>(&line) {
        Ok(kept) => Ok((line, kept)),
        Err(e) => Err(Error::invalid_argument(format!(
            "frame {}'s record can't be kept as JSON, which holds no number that isn't finite: {e}",
            entry.index
        ))),
    }
}

impl DatasetWriter for DiskWriter {
    fn id(&self) -> Id<Dataset> {
        self.lock().dataset.id
    }

    fn written(&self) -> u64 {
        self.lock().dataset.frames
    }

    fn write(&mut self, frame: &Frame, record: FrameRecord) -> Result<u64> {
        self.lock().write(frame, record)
    }

    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact> {
        self.lock().attach(artifact, bytes)
    }

    fn finish(&mut self) -> Result<Dataset> {
        self.lock().end(DatasetState::Complete, None, |dataset| {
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
        let reason = Some(reason.to_string());
        self.lock()
            .end(DatasetState::Incomplete, reason, |_| Ok(()))
    }

    fn attach_parts<'w>(&mut self, artifact: NewArtifact) -> Result<Box<dyn PartsWriter + 'w>>
    where
        Self: 'w,
    {
        let id = self.lock().begin_parts(&artifact)?;
        Ok(Box::new(DiskParts {
            writing: Arc::clone(&self.writing),
            id,
            artifact,
            names: PartNames::new(),
            list: String::new(),
            written: 0,
            bytes: 0,
            ended: false,
        }))
    }
}

#[cfg(test)]
impl DiskWriter {
    /// Ends it as the service stopping would: its dataset left being written, in the index
    /// and in its folder, and its artifacts in parts left as they are.
    pub(crate) fn crash(self) {
        let mut writing = self.lock();
        writing.open = false;
        writing.parting.clear();
    }
}

impl Drop for DiskWriter {
    fn drop(&mut self) {
        let mut writing = self.lock();
        if writing.open {
            let ended = writing.end(DatasetState::Incomplete, Some(DROPPED.into()), |_| Ok(()));
            if let Err(e) = ended {
                tracing::warn!(
                    "dataset {}'s writer was dropped, and its dataset couldn't be marked \
                     incomplete: it will be when the store next opens: {e}",
                    writing.dataset.id
                );
            }
        }
    }
}

/// Writes one artifact of a [`DiskStore`](crate::store::DiskStore)'s dataset in parts, into
/// its folder, `.partial-<ID>`, until it finishes.
struct DiskParts {
    writing: Arc<Mutex<Writing>>,
    /// The artifact's ID, as it will be kept.
    id: Id<Artifact>,
    artifact: NewArtifact,
    names: PartNames,
    /// Its parts' list, a line each, as `.parts.jsonl` will hold it.
    list: String,
    /// How many parts it wrote.
    written: u64,
    /// Their bytes, all told.
    bytes: u64,
    /// Once it finishes, is abandoned or is dropped.
    ended: bool,
}

impl DiskParts {
    fn check_open(&self) -> Result<()> {
        if self.ended {
            return Err(Error::invalid_argument(format!(
                "artifact {:?}: its writer of parts has ended",
                self.artifact.name
            )));
        }
        Ok(())
    }
}

/// Writes part `bytes` to a new file at `path`, not synced: refused if a file is there, as
/// Windows names it, whatever its case. If that fails, what was written is taken away.
fn write_part(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| io(e, format!("making {}", path.display())))?;
    if let Err(e) = file.write_all(bytes) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(io(e, format!("writing {}", path.display())));
    }
    Ok(())
}

impl PartsWriter for DiskParts {
    fn written(&self) -> u64 {
        self.written
    }

    fn part(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.check_open()?;
        self.names.check(name)?;
        let mut writing = lock(&self.writing);
        writing.check_taking()?;
        let at = writing.parting(self.id, &self.artifact.name)?;
        let partial = writing.partial(self.id);
        let mut files = name.split('/');
        let folder = files.next().expect("a part's name has its folder");
        let first = self.names.is_empty();
        if first {
            if let Some(why) = writing.taken(folder) {
                return Err(Error::invalid_argument(format!(
                    "part {name:?} of artifact {:?}: its folder, `{folder}`, can't be taken: {why}",
                    self.artifact.name
                )));
            }
            std::fs::create_dir_all(&partial)
                .map_err(|e| io(e, format!("making {}", partial.display())))?;
        }
        let mut path = partial;
        path.extend(files);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| io(e, format!("making {}", parent.display())))?;
        }
        write_part(&path, bytes)?;
        let line = serde_json::to_string(&Part::new(name, bytes.len() as u64));
        let taken = line
            .map_err(|e| json(e, format!("part {name:?}'s record")))
            .and_then(|line| self.names.take(name).map(|()| line));
        let line = match taken {
            Ok(line) => line,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        };
        if first {
            writing.parting[at].folder = Some(folder.to_owned());
        }
        self.list.push_str(&line);
        self.list.push('\n');
        self.written += 1;
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    fn finish(&mut self, bytes: &[u8]) -> Result<Parts> {
        self.check_open()?;
        let mut guard = lock(&self.writing);
        let writing = &mut *guard;
        writing.check_taking()?;
        let at = writing.parting(self.id, &self.artifact.name)?;
        let dataset = writing.dataset.id;
        let Some(folder) = writing.parting[at].folder.clone() else {
            return Err(Error::invalid_argument(format!(
                "artifact {:?} of dataset {dataset} has no part yet: attach it whole instead",
                self.artifact.name
            )));
        };
        let artifact = Artifact {
            id: self.id,
            ..Artifact::of(&self.artifact, dataset, bytes, writing.shared.clock.utc())
        };
        let record = ArtifactLine {
            artifact,
            parts: Some(PartsLine {
                folder: folder.clone(),
                count: self.written,
                bytes: self.bytes,
            }),
        };
        let line = record.line()?;
        let files = writing.folder.join(FILES);
        let partial = writing.partial(self.id);
        let list = partial.join(PARTS);
        write_new(&list, self.list.as_bytes())?;
        let kept = files.join(&folder);
        if let Err(e) = std::fs::rename(&partial, &kept) {
            let _ = std::fs::remove_file(&list);
            let moving = format!("moving {} to {}", partial.display(), kept.display());
            return Err(io(e, moving));
        }
        let own = files.join(&record.artifact.name);
        // What the finish did, taken away again in turn, so that it may be finished again.
        let undo = |own: Option<&Path>| {
            if let Some(own) = own {
                let _ = std::fs::remove_file(own);
            }
            let _ = std::fs::rename(&kept, &partial);
            let _ = std::fs::remove_file(&list);
        };
        if let Err(e) = write_new(&own, bytes) {
            undo(None);
            return Err(e);
        }
        let appended = Writing::lines(&writing.folder, &mut writing.artifacts, ARTIFACTS)
            .and_then(|lines| lines.append(&line));
        let end = match appended {
            Ok(end) => end,
            Err(e) => {
                undo(Some(&own));
                return Err(e);
            }
        };
        let mut changed = writing.dataset.clone();
        changed.artifacts += 1;
        changed.bytes += record.bytes();
        if let Err(e) = writing.commit(changed, What::Updated) {
            if let Some(lines) = &mut writing.artifacts {
                let _ = lines.cut(end);
            }
            undo(Some(&own));
            return Err(e);
        }
        writing.parting.remove(at);
        writing.names.push(record.artifact.name.clone());
        writing.folders.push(folder);
        self.ended = true;
        self.list = String::new();
        Ok(record.parts().expect("an artifact in parts"))
    }

    fn abandon(&mut self) -> Result<()> {
        self.check_open()?;
        self.ended = true;
        self.list = String::new();
        let mut writing = lock(&self.writing);
        let at = writing.parting(self.id, &self.artifact.name)?;
        writing.parting.remove(at);
        let partial = writing.partial(self.id);
        match std::fs::remove_dir_all(&partial) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(
                "{}, an artifact abandoned in parts, is left, to be taken away as its dataset \
                 ends: {e}",
                partial.display()
            ),
        }
        Ok(())
    }
}

impl Drop for DiskParts {
    fn drop(&mut self) {
        if !self.ended {
            let _ = self.abandon();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::IMAGE;
    use crate::store::DiskStore;
    use crate::tests::Scratch;
    use tetera_core::ManualClock;
    use tetera_data_api::contract::{ORIGIN, frame, record, shape};
    use tetera_data_api::{Place, Store};

    fn begun(scratch: &Scratch) -> (DiskStore, DiskWriter) {
        let clock = Arc::new(ManualClock::new(ORIGIN));
        let store = DiskStore::open(scratch.path(), clock).unwrap();
        let project = store.ensure_project("Slides").unwrap();
        let spec = DatasetSpec::new("burst", DatasetKind::Burst).with_shape(shape());
        let writer = store.writer(project.id, spec).unwrap();
        (store, writer)
    }

    impl DiskWriter {
        fn folder(&self) -> PathBuf {
            self.lock().folder.clone()
        }

        fn refuse_changes(&self, refuse: bool) {
            self.lock().shared.state().index.refuse_changes(refuse);
        }

        fn chunk(&self, t: u64) -> PathBuf {
            let frames = self.folder().join(IMAGE).join("0").join("c");
            frames.join(t.to_string()).join("0").join("0").join("0")
        }

        fn count(&self, name: &str) -> usize {
            let text = std::fs::read_to_string(self.folder().join(name)).unwrap_or_default();
            text.lines().count()
        }

        fn burst(&mut self, n: u32) -> Result<u64> {
            self.write(&frame(shape(), n), record(Place::burst(n)))
        }
    }

    fn table() -> NewArtifact {
        NewArtifact::new("cells.csv", ArtifactKind::Table, "text/csv")
    }

    fn pyramid() -> NewArtifact {
        NewArtifact::new("mosaic.dzi", ArtifactKind::Pyramid, "application/xml")
    }

    /// What `folder` holds, each path relative to it with `/` between its names, sorted.
    fn holds(folder: &Path) -> Vec<String> {
        fn walk(folder: &Path, at: &str, into: &mut Vec<String>) {
            for entry in std::fs::read_dir(folder).unwrap() {
                let entry = entry.unwrap();
                let name = entry.file_name().into_string().unwrap();
                let path = if at.is_empty() {
                    name
                } else {
                    format!("{at}/{name}")
                };
                if entry.file_type().unwrap().is_dir() {
                    walk(&entry.path(), &path, into);
                } else {
                    into.push(path);
                }
            }
        }
        let mut all = Vec::new();
        if folder.is_dir() {
            walk(folder, "", &mut all);
        }
        all.sort();
        all
    }

    /// Sets `path`'s read-only attribute, to make writing it fail.
    #[allow(
        clippy::permissions_set_readonly_false,
        reason = "Windows' read-only attribute, set and taken away again"
    )]
    fn read_only(path: &std::path::Path, read_only: bool) {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_readonly(read_only);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    #[test]
    fn a_frame_the_index_refuses_is_taken_away_again() {
        let scratch = Scratch::new();
        let (store, mut writer) = begun(&scratch);
        writer.burst(0).unwrap();
        writer.refuse_changes(true);
        assert!(writer.burst(1).is_err());
        assert!(!writer.chunk(1).exists(), "its chunk is taken away");
        assert_eq!(writer.count(FRAMES), 1, "and its entry");
        assert_eq!(writer.written(), 1);
        writer.refuse_changes(false);
        // Its place is free again, and its index.
        assert_eq!(writer.burst(1).unwrap(), 1);
        let done = writer.finish().unwrap();
        assert_eq!(done.frames, 2);
        assert_eq!(store.read(done.id).unwrap().frames(0, 9).unwrap().len(), 2);
    }

    #[test]
    fn a_frame_whose_entry_cant_be_kept_is_taken_away_again() {
        let scratch = Scratch::new();
        let (_store, mut writer) = begun(&scratch);
        let entries = writer.folder().join(FRAMES);
        std::fs::write(&entries, b"").unwrap();
        read_only(&entries, true);
        assert!(writer.burst(0).is_err());
        assert!(!writer.chunk(0).exists(), "its chunk is taken away");
        assert_eq!(writer.written(), 0);
        read_only(&entries, false);
        assert_eq!(writer.burst(0).unwrap(), 0);
    }

    #[test]
    fn an_artifact_the_index_refuses_is_taken_away_again() {
        let scratch = Scratch::new();
        let (_store, mut writer) = begun(&scratch);
        writer.refuse_changes(true);
        assert!(writer.attach(table(), b"n\n").is_err());
        assert!(!writer.folder().join(FILES).join("cells.csv").exists());
        assert_eq!(writer.count(ARTIFACTS), 0);
        writer.refuse_changes(false);
        // Its name is free again.
        writer.attach(table(), b"n\n").unwrap();
        assert_eq!(writer.count(ARTIFACTS), 1);
    }

    #[test]
    fn an_artifact_whose_record_cant_be_kept_is_taken_away_again() {
        let scratch = Scratch::new();
        let (_store, mut writer) = begun(&scratch);
        let records = writer.folder().join(ARTIFACTS);
        std::fs::write(&records, b"").unwrap();
        read_only(&records, true);
        assert!(writer.attach(table(), b"n\n").is_err());
        assert!(!writer.folder().join(FILES).join("cells.csv").exists());
        read_only(&records, false);
        writer.attach(table(), b"n\n").unwrap();
    }

    #[test]
    fn an_end_the_index_refuses_leaves_it_to_be_ended_again_taking_nothing_more() {
        let scratch = Scratch::new();
        let (store, mut writer) = begun(&scratch);
        writer.burst(0).unwrap();
        writer.refuse_changes(true);
        assert!(writer.finish().is_err());
        writer.refuse_changes(false);
        // Its metadata.json says it finished with one frame, as a store opened after a crash
        // would take it, counting nothing taken after.
        let refused = writer.burst(1).unwrap_err();
        assert_eq!(
            refused.kind(),
            tetera_core::ErrorKind::InvalidArgument,
            "{refused}"
        );
        assert!(writer.attach(table(), b"a,b\n").is_err());
        assert_eq!((writer.count(FRAMES), writer.count(ARTIFACTS)), (1, 0));
        let done = writer.finish().unwrap();
        assert_eq!((done.state, done.frames), (DatasetState::Complete, 1));
        assert_eq!(store.get(done.id).unwrap(), done);
    }

    #[test]
    fn a_writer_dropped_as_the_index_refuses_is_marked_when_the_store_next_opens() {
        let scratch = Scratch::new();
        let (store, mut writer) = begun(&scratch);
        writer.burst(0).unwrap();
        let id = writer.id();
        writer.refuse_changes(true);
        drop(writer);
        assert_eq!(store.get(id).unwrap().state, DatasetState::Writing);
        drop(store);
        let again = DiskStore::open(scratch.path(), Arc::new(ManualClock::new(ORIGIN))).unwrap();
        let got = again.get(id).unwrap();
        assert_eq!(got.state, DatasetState::Incomplete);
        assert_eq!(got.reason.as_deref(), Some(DROPPED), "as its metadata says");
        assert_eq!(got.frames, 1);
    }

    #[test]
    fn an_artifact_in_parts_is_written_aside_and_moved_into_place_as_it_finishes() {
        let scratch = Scratch::new();
        let (store, mut writer) = begun(&scratch);
        writer.burst(0).unwrap();
        let mut parts = writer.attach_parts(pyramid()).unwrap();
        parts.part("mosaic_files/0/0_0.jpeg", b"top").unwrap();
        parts.part("mosaic_files/1/0_0.jpeg", b"tile").unwrap();
        let files = writer.folder().join(FILES);
        let id = writer.lock().parting[0].id;
        let partial = format!("{PARTIAL}{id}");
        let want = [
            format!("{partial}/0/0_0.jpeg"),
            format!("{partial}/1/0_0.jpeg"),
        ];
        assert_eq!(holds(&files), want, "written aside");
        assert_eq!(writer.count(ARTIFACTS), 0, "with no record yet");
        writer.burst(1).unwrap();
        let finished = parts.finish(b"<Image/>").unwrap();
        assert_eq!(
            (finished.folder.as_str(), finished.count, finished.bytes),
            ("mosaic_files", 2, 7)
        );
        let want = [
            "mosaic.dzi",
            "mosaic_files/.parts.jsonl",
            "mosaic_files/0/0_0.jpeg",
            "mosaic_files/1/0_0.jpeg",
        ];
        assert_eq!(holds(&files), want, "moved into place");
        let list = std::fs::read_to_string(files.join("mosaic_files").join(PARTS)).unwrap();
        let want = "{\"name\":\"mosaic_files/0/0_0.jpeg\",\"bytes\":3}\n\
                    {\"name\":\"mosaic_files/1/0_0.jpeg\",\"bytes\":4}\n";
        assert_eq!(list, want, "in the order written");
        let record = std::fs::read_to_string(writer.folder().join(ARTIFACTS)).unwrap();
        let record: serde_json::Value = serde_json::from_str(record.trim_end()).unwrap();
        let want = serde_json::json!({"folder": "mosaic_files", "count": 2, "bytes": 7});
        assert_eq!(record["parts"], want);
        let done = writer.finish().unwrap();
        assert_eq!(done.bytes, 2 * shape().bytes() as u64 + 8 + 7);
        let reader = store.read(done.id).unwrap();
        assert_eq!(reader.parts().unwrap(), std::slice::from_ref(&finished));
        let id = finished.artifact.id;
        assert_eq!(
            reader.artifact_part(id, "mosaic_files/1/0_0.jpeg").unwrap(),
            b"tile"
        );
    }

    #[test]
    fn a_finish_that_fails_is_taken_away_again_and_may_be_tried_again() {
        let scratch = Scratch::new();
        let (store, mut writer) = begun(&scratch);
        let mut parts = writer.attach_parts(pyramid()).unwrap();
        parts.part("mosaic_files/0/0_0.jpeg", b"top").unwrap();
        let files = writer.folder().join(FILES);
        let before = holds(&files);
        // Its record can't be kept, as its file can't be opened to append to.
        let records = writer.folder().join(ARTIFACTS);
        std::fs::write(&records, b"").unwrap();
        read_only(&records, true);
        assert!(parts.finish(b"<Image/>").is_err());
        read_only(&records, false);
        assert_eq!(holds(&files), before, "its folder is put back as it was");
        // The index refuses its commit.
        writer.refuse_changes(true);
        assert!(parts.finish(b"<Image/>").is_err());
        writer.refuse_changes(false);
        assert_eq!(holds(&files), before, "its folder is put back as it was");
        assert_eq!(writer.count(ARTIFACTS), 0, "and its record taken away");
        // Its own file can't be made: a folder is in its place.
        std::fs::create_dir(files.join("mosaic.dzi")).unwrap();
        assert!(parts.finish(b"<Image/>").is_err());
        std::fs::remove_dir(files.join("mosaic.dzi")).unwrap();
        assert_eq!(holds(&files), before, "its folder is put back as it was");
        let finished = parts.finish(b"<Image/>").unwrap();
        assert_eq!(finished.count, 1);
        assert_eq!(store.get(writer.id()).unwrap().artifacts, 1);
        assert_eq!(writer.count(ARTIFACTS), 1);
    }

    #[test]
    fn a_part_that_cant_be_written_is_taken_away_and_changes_nothing() {
        let scratch = Scratch::new();
        let (_store, mut writer) = begun(&scratch);
        let mut parts = writer.attach_parts(pyramid()).unwrap();
        parts.part("mosaic_files/0/0_0.jpeg", b"top").unwrap();
        let id = writer.lock().parting[0].id;
        let partial = writer.folder().join(FILES).join(format!("{PARTIAL}{id}"));
        // A file is where its folder would be.
        std::fs::write(partial.join("1"), b"in the way").unwrap();
        assert!(parts.part("mosaic_files/1/0_0.jpeg", b"tile").is_err());
        std::fs::remove_file(partial.join("1")).unwrap();
        assert_eq!(parts.written(), 1);
        parts.part("mosaic_files/1/0_0.jpeg", b"tile").unwrap();
        let finished = parts.finish(b"<Image/>").unwrap();
        assert_eq!((finished.count, finished.bytes), (2, 7));
    }

    #[test]
    fn an_artifact_abandoned_in_parts_leaves_nothing_on_disk() {
        let scratch = Scratch::new();
        let (_store, mut writer) = begun(&scratch);
        writer.attach(table(), b"n\n").unwrap();
        let files = writer.folder().join(FILES);
        let mut parts = writer.attach_parts(pyramid()).unwrap();
        parts.part("mosaic_files/0/0_0.jpeg", b"top").unwrap();
        parts.abandon().unwrap();
        assert_eq!(holds(&files), ["cells.csv"], "abandoned");
        let mut parts = writer.attach_parts(pyramid()).unwrap();
        parts.part("mosaic_files/0/0_0.jpeg", b"top").unwrap();
        drop(parts);
        assert_eq!(holds(&files), ["cells.csv"], "dropped");
        let mut parts = writer.attach_parts(pyramid()).unwrap();
        parts.part("mosaic_files/0/0_0.jpeg", b"top").unwrap();
        let mut other = writer.attach_parts(NewArtifact {
            name: "other.dzi".into(),
            ..pyramid()
        });
        let other = other.as_mut().unwrap();
        other.part("other_files/0.jpeg", b"x").unwrap();
        writer.abandon("stopped").unwrap();
        assert_eq!(holds(&files), ["cells.csv"], "abandoned with its dataset");
        assert!(parts.finish(b"x").is_err());
        assert_eq!(holds(&files), ["cells.csv"]);
    }

    #[test]
    fn a_dataset_whose_artifact_is_in_parts_finishes_once_that_does() {
        let scratch = Scratch::new();
        let (_store, mut writer) = begun(&scratch);
        writer.burst(0).unwrap();
        let mut parts = writer.attach_parts(pyramid()).unwrap();
        let refused = writer.finish().unwrap_err();
        assert!(
            refused.message().contains("finish it or abandon it first"),
            "{refused}"
        );
        let metadata: Metadata = crate::folder::read_json(&writer.folder().join(METADATA)).unwrap();
        assert_eq!(
            metadata.dataset.state,
            DatasetState::Writing,
            "it is still open"
        );
        parts.part("mosaic_files/0/0_0.jpeg", b"top").unwrap();
        parts.finish(b"<Image/>").unwrap();
        assert_eq!(writer.finish().unwrap().artifacts, 1);
    }
}
