//! A dataset's writer on disk. Each frame is written to the image and its entry appended to
//! `frames.jsonl`, each artifact's bytes to a file of its own and its record appended to
//! `artifacts.jsonl`, all synced; then the dataset's record is committed to the index and the
//! change told, under the store's lock. What is refused, or fails part way, is taken away again,
//! so that it changes nothing. The writer ends once: finished, abandoned, or dropped, when it
//! leaves its dataset incomplete; its record is written to `metadata.json` then.

use crate::folder::{Lines, Metadata, write_json, write_new};
use crate::image::Image;
use crate::layout::{ARTIFACTS, FILES, FORMAT, FRAMES, METADATA, check_device, io, json};
use crate::store::Shared;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tetera_core::{Error, Frame, Id, Result};
use tetera_data_api::name::same_name;
use tetera_data_api::{
    Artifact, ArtifactKind, Change, Dataset, DatasetKind, DatasetSpec, DatasetState, DatasetWriter,
    FrameEntry, FrameRecord, NewArtifact, What,
};

/// Why a dataset whose writer was dropped is incomplete.
pub(crate) const DROPPED: &str = "its writer was dropped before it finished";

/// Writes one dataset of a [`DiskStore`](crate::store::DiskStore).
pub(crate) struct DiskWriter {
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
    /// Until it finishes, is abandoned or is dropped.
    open: bool,
    /// From when an end writes its `metadata.json`, which a store opened after a crash takes as
    /// the truth: it may be ended again, but takes nothing more, as that wouldn't be counted.
    ending: bool,
}

impl DiskWriter {
    pub(crate) fn new(
        shared: Arc<Shared>,
        dataset: Dataset,
        spec: DatasetSpec,
        folder: PathBuf,
        image: Option<Image>,
    ) -> Self {
        Self {
            shared,
            dataset,
            spec,
            folder,
            image,
            frames: None,
            artifacts: None,
            places: HashSet::new(),
            names: Vec::new(),
            open: true,
            ending: false,
        }
    }

    fn check_open(&self) -> Result<()> {
        if self.open {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "dataset {}'s writer has ended",
            self.dataset.id
        )))
    }

    /// Refuses a frame or an artifact once it has ended, or begun to: once an end has written
    /// its `metadata.json`, though the end then failed.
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
    fn lines<'a>(
        folder: &std::path::Path,
        lines: &'a mut Option<Lines>,
        name: &str,
    ) -> Result<&'a mut Lines> {
        if lines.is_none() {
            *lines = Some(Lines::open(&folder.join(name))?);
        }
        Ok(lines.as_mut().expect("opened"))
    }

    /// Ends it in `state`, for `reason`: refused, and still open, if `check` refuses.
    fn end(
        &mut self,
        state: DatasetState,
        reason: Option<String>,
        check: impl FnOnce(&Dataset) -> Result<()>,
    ) -> Result<Dataset> {
        self.check_open()?;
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
        Ok(self.dataset.clone())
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
        self.dataset.id
    }

    fn written(&self) -> u64 {
        self.dataset.frames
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
        check_device("an artifact", &artifact.name)?;
        let id = self.dataset.id;
        let refuse = |why: &str| {
            Err(Error::invalid_argument(format!(
                "artifact {:?} of dataset {id}: {why}",
                artifact.name
            )))
        };
        if self.names.iter().any(|n| same_name(n, &artifact.name)) {
            return refuse("another of its artifacts has that name");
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
        let line = serde_json::to_string(&info).map_err(|e| json(e, "an artifact's record"))?;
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

#[cfg(test)]
impl DiskWriter {
    /// Ends it as the service stopping would: its dataset left being written, in the index
    /// and in its folder.
    pub(crate) fn crash(mut self) {
        self.open = false;
    }
}

impl Drop for DiskWriter {
    fn drop(&mut self) {
        if self.open {
            let ended = self.end(DatasetState::Incomplete, Some(DROPPED.into()), |_| Ok(()));
            if let Err(e) = ended {
                tracing::warn!(
                    "dataset {}'s writer was dropped, and its dataset couldn't be marked \
                     incomplete: it will be when the store next opens: {e}",
                    self.dataset.id
                );
            }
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
        fn refuse_changes(&self, refuse: bool) {
            self.shared.state().index.refuse_changes(refuse);
        }

        fn chunk(&self, t: u64) -> PathBuf {
            let frames = self.folder.join(IMAGE).join("0").join("c");
            frames.join(t.to_string()).join("0").join("0").join("0")
        }

        fn count(&self, name: &str) -> usize {
            let text = std::fs::read_to_string(self.folder.join(name)).unwrap_or_default();
            text.lines().count()
        }

        fn burst(&mut self, n: u32) -> Result<u64> {
            self.write(&frame(shape(), n), record(Place::burst(n)))
        }
    }

    fn table() -> NewArtifact {
        NewArtifact::new("cells.csv", ArtifactKind::Table, "text/csv")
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
        let entries = writer.folder.join(FRAMES);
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
        assert!(!writer.folder.join(FILES).join("cells.csv").exists());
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
        let records = writer.folder.join(ARTIFACTS);
        std::fs::write(&records, b"").unwrap();
        read_only(&records, true);
        assert!(writer.attach(table(), b"n\n").is_err());
        assert!(!writer.folder.join(FILES).join("cells.csv").exists());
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
}
