//! What the store does as it opens (ADR-0019): it empties the trash, of datasets whose deleting
//! was cut short, and marks incomplete each dataset that was being written when the last store
//! to open the folder stopped without its writer ending it, with what its folder holds.
//!
//! A dataset's folder is the truth. A frame is kept if its entry is a whole line, in its place,
//! and its chunk is there; the first that isn't ends what is kept, and what comes after it is
//! taken away: a line cut short, a chunk without its line. An artifact is kept if its record is
//! a whole line and its file is there, of the size it records, each on its own, as none depends
//! on another; a file without its record is taken away. The dataset's record is made
//! again from what is kept: the index's may have missed the last of it, as its last commits
//! before a power cut may be lost, while each frame was synced to the folder before the writer
//! returned.

use crate::folder::{Lines, Metadata, read_json, replace, scan, write_json};
use crate::image::Image;
use crate::index::Entry;
use crate::layout::{ARTIFACTS, FILES, FORMAT, FRAMES, IMAGE, METADATA, io, json};
use crate::store::Shared;
use std::path::Path;
use tetera_core::Result;
use tetera_data_api::name::{check_file_name, same_name};
use tetera_data_api::{Artifact, ArtifactKind, Dataset, DatasetState, FrameEntry};

/// Why a dataset that was being written when the service stopped is incomplete.
pub(crate) const STOPPED: &str = "the service stopped while it was being written";

/// Why one whose folder was gone then is: nothing of it is left but its record.
pub(crate) const GONE: &str = "the service stopped while it was being written, and its folder was gone when the store next opened";

/// Empties the trash, and marks incomplete each dataset left being written.
pub(crate) fn recover(shared: &Shared) -> Result<()> {
    let trash = shared.layout.trash();
    match std::fs::remove_dir_all(&trash) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!("the trash, {}, can't be emptied: {e}", trash.display()),
    }
    let state = shared.state();
    for entry in state.index.writing()? {
        let folder = shared.layout.dataset(&entry.project, entry.dataset.id);
        let dataset = match settle(&folder, &entry) {
            Ok(dataset) => dataset,
            Err(e) => {
                // Its record, as the index has it, counts only what its folder held when it
                // was committed: it is kept, incomplete, as the index has it.
                tracing::warn!(
                    "dataset {}, left being written, can't be read back from {}: it is kept as \
                     the index has it: {e}",
                    entry.dataset.id,
                    folder.display()
                );
                stopped(entry.dataset.clone(), &entry, STOPPED)
            }
        };
        state.index.put_dataset(&dataset, entry.updated)?;
        tracing::info!(
            "dataset {} was being written when the service stopped: it is kept, incomplete, \
             with {} frames and {} artifacts",
            dataset.id,
            dataset.frames,
            dataset.artifacts
        );
    }
    Ok(())
}

/// `dataset`, stopped for `reason` when `entry` last changed.
fn stopped(mut dataset: Dataset, entry: &Entry, reason: &str) -> Dataset {
    dataset.state = DatasetState::Incomplete;
    dataset.reason = Some(reason.to_string());
    dataset.finished = Some(entry.updated);
    dataset
}

/// Makes dataset `entry`'s folder, `folder`, hold only what was written whole, and its record
/// say so: the record, incomplete.
pub(crate) fn settle(folder: &Path, entry: &Entry) -> Result<Dataset> {
    let begun = &entry.dataset;
    if !folder.is_dir() {
        // Made again, holding nothing, so that it reads back as its record says.
        std::fs::create_dir_all(folder)
            .map_err(|e| io(e, format!("making {}", folder.display())))?;
        let mut dataset = stopped(begun.clone(), entry, GONE);
        (dataset.frames, dataset.artifacts, dataset.bytes) = (0, 0, 0);
        (dataset.first, dataset.thumbnail) = (None, None);
        if let Some(shape) = begun.shape {
            Image::create(&folder.join(IMAGE), &entry.spec, shape)?;
        }
        write_metadata(folder, &dataset, entry)?;
        return Ok(dataset);
    }
    // Ended, but not committed: its metadata is the truth, written when everything else was.
    if let Ok(metadata) = read_json::<Metadata>(&folder.join(METADATA))
        && metadata.dataset.id == begun.id
        && metadata.dataset.state != DatasetState::Writing
    {
        return Ok(metadata.dataset);
    }
    let mut dataset = stopped(begun.clone(), entry, STOPPED);
    let (frames, first) = match begun.shape {
        Some(shape) => settle_frames(folder, entry, shape)?,
        None => (0, None),
    };
    let artifacts = settle_artifacts(folder, begun.id, frames)?;
    let pixels = begun.shape.map_or(0, |s| s.bytes() as u64);
    dataset.frames = frames;
    dataset.first = first;
    dataset.artifacts = artifacts.len() as u64;
    dataset.thumbnail = artifacts
        .iter()
        .find(|a| a.kind == ArtifactKind::Thumbnail)
        .map(|a| a.id);
    dataset.bytes = frames * pixels + artifacts.iter().map(|a| a.bytes).sum::<u64>();
    write_metadata(folder, &dataset, entry)?;
    Ok(dataset)
}

fn write_metadata(folder: &Path, dataset: &Dataset, entry: &Entry) -> Result<()> {
    let metadata = Metadata {
        format: FORMAT,
        dataset: dataset.clone(),
        spec: entry.spec.clone(),
    };
    write_json(&folder.join(METADATA), &metadata)
}

/// The frames kept, and the first's entry: each whose entry is a whole line in its place and
/// whose chunk is there, up to the first that isn't. The lines and chunks after are taken
/// away, and the image cut to those kept.
fn settle_frames(
    folder: &Path,
    entry: &Entry,
    shape: tetera_data_api::FrameShape,
) -> Result<(u64, Option<FrameEntry>)> {
    let path = folder.join(IMAGE);
    // An image whose metadata is lost is made again: its chunks are files of their own.
    let mut image = match Image::open(&path, shape) {
        Ok(image) => image,
        Err(e) => {
            tracing::warn!("{}'s image is made again: {e}", folder.display());
            Image::create(&path, &entry.spec, shape)?
        }
    };
    let lines = folder.join(FRAMES);
    let mut first = None;
    let (frames, end) = scan(&lines, |i, frame: FrameEntry| {
        let whole = frame.index == i && image.has(i);
        if whole && i == 0 {
            first = Some(frame);
        }
        whole
    })?;
    if std::fs::metadata(&lines).is_ok_and(|m| m.len() > end) {
        Lines::open(&lines)?.cut(end)?;
    }
    image.settle(frames)?;
    Ok((frames, first))
}

/// The artifacts kept: each whose record is a whole line, of this dataset, of a frame kept if
/// of one, and whose file is there of its size. Each is kept or not on its own, as none
/// depends on another; the records are written again if any is not, and every file not kept is
/// taken away.
fn settle_artifacts(
    folder: &Path,
    dataset: tetera_core::Id<Dataset>,
    frames: u64,
) -> Result<Vec<Artifact>> {
    let lines = folder.join(ARTIFACTS);
    let files = folder.join(FILES);
    let mut kept: Vec<Artifact> = Vec::new();
    let mut dropped = false;
    let (_, end) = scan(&lines, |_, artifact: Artifact| {
        let file = files.join(&artifact.name);
        let whole = artifact.dataset == dataset
            && check_file_name("an artifact", &artifact.name).is_ok()
            && !kept.iter().any(|a| same_name(&a.name, &artifact.name))
            && artifact.frame.is_none_or(|f| f < frames)
            && std::fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() == artifact.bytes);
        if whole {
            kept.push(artifact);
        } else {
            dropped = true;
        }
        true
    })?;
    if dropped {
        let mut records = String::new();
        for artifact in &kept {
            let line =
                serde_json::to_string(artifact).map_err(|e| json(e, "an artifact's record"))?;
            records.push_str(&line);
            records.push('\n');
        }
        replace(&lines, records.as_bytes())?;
    } else if std::fs::metadata(&lines).is_ok_and(|m| m.len() > end) {
        Lines::open(&lines)?.cut(end)?;
    }
    if let Ok(entries) = std::fs::read_dir(&files) {
        for file in entries.flatten() {
            let name = file.file_name();
            let known = name
                .to_str()
                .is_some_and(|n| kept.iter().any(|a| a.name == n));
            if !known {
                let path = file.path();
                let removed = if path.is_dir() {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                };
                if let Err(e) = removed {
                    tracing::warn!("{} is left: {e}", path.display());
                }
            }
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Index;
    use crate::layout::{Layout, OWN, TRASH};
    use crate::store::DiskStore;
    use crate::tests::Scratch;
    use serde_json::Value;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;
    use tetera_core::{Clock, Id, ManualClock, UtcTime};
    use tetera_data_api::contract::{ORIGIN, frame, record, shape};
    use tetera_data_api::{DatasetKind, DatasetSpec, DatasetWriter, NewArtifact, Place, Store};

    /// A burst of frames and a table, left being written, as the service stopping leaves it.
    struct Left {
        scratch: Scratch,
        clock: ManualClock,
        id: Id<Dataset>,
        /// When it last changed.
        last: UtcTime,
    }

    fn left(frames: u32) -> Left {
        let scratch = Scratch::new();
        let clock = ManualClock::new(ORIGIN);
        let store = DiskStore::open(scratch.path(), Arc::new(clock.clone())).unwrap();
        let project = store.ensure_project("Slides").unwrap();
        let spec = DatasetSpec::new("burst", DatasetKind::Burst).with_shape(shape());
        let mut writer = store.writer(project.id, spec).unwrap();
        for n in 0..frames {
            clock.advance(Duration::from_secs(1));
            writer
                .write(&frame(shape(), n), record(Place::burst(n)))
                .unwrap();
        }
        clock.advance(Duration::from_secs(1));
        let table = NewArtifact::new("notes.csv", ArtifactKind::Table, "text/csv");
        writer.attach(table, b"a,b\n").unwrap();
        let last = clock.utc();
        let id = writer.id();
        writer.crash();
        drop(store);
        Left {
            scratch,
            clock,
            id,
            last,
        }
    }

    impl Left {
        fn folder(&self) -> PathBuf {
            self.scratch.path().join("Slides").join(self.id.to_string())
        }

        fn chunk(&self, t: u64) -> PathBuf {
            let folder = self.folder().join(IMAGE).join("0").join("c");
            folder.join(t.to_string()).join("0").join("0").join("0")
        }

        /// The store opened again, an hour on.
        fn reopen(&self) -> DiskStore {
            self.clock.advance(Duration::from_secs(3_600));
            DiskStore::open(self.scratch.path(), Arc::new(self.clock.clone())).unwrap()
        }

        fn frames_lines(&self) -> String {
            std::fs::read_to_string(self.folder().join(FRAMES)).unwrap()
        }
    }

    fn json(path: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn a_dataset_left_being_written_keeps_what_its_folder_holds() {
        let left = left(3);
        let store = left.reopen();
        let got = store.get(left.id).unwrap();
        assert_eq!(got.state, DatasetState::Incomplete);
        assert_eq!(got.reason.as_deref(), Some(STOPPED));
        assert_eq!(got.finished, Some(left.last), "when it last changed");
        assert_eq!((got.frames, got.artifacts), (3, 1));
        assert_eq!(got.bytes, 3 * shape().bytes() as u64 + 4);
        let reader = store.read(left.id).unwrap();
        let frames = reader.frames(0, 9).unwrap();
        assert_eq!(frames.len(), 3);
        assert_eq!(got.first.as_ref(), Some(&frames[0]));
        let packed = shape().pack(&frame(shape(), 2)).unwrap();
        assert_eq!(reader.pixels(2).unwrap(), packed);
        let artifacts = reader.artifacts().unwrap();
        assert_eq!(reader.artifact_bytes(artifacts[0].id).unwrap(), b"a,b\n");
        let metadata: Metadata = read_json(&left.folder().join(METADATA)).unwrap();
        assert_eq!(metadata.dataset, got, "its metadata says so too");
        let array = json(&left.folder().join(IMAGE).join("0").join("zarr.json"));
        assert_eq!(array["shape"][0], 3, "the image is cut to the frames kept");
        assert!(store.delete(left.id).is_ok(), "it isn't busy");
    }

    #[test]
    fn opening_again_changes_nothing_more() {
        let left = left(3);
        let once = left.reopen().get(left.id).unwrap();
        let twice = left.reopen().get(left.id).unwrap();
        assert_eq!(once, twice);
    }

    #[test]
    fn a_line_cut_short_is_taken_away() {
        let left = left(3);
        let whole = left.frames_lines();
        let torn = format!("{whole}{{\"index\":3,\"meta\":{{\"seq\"");
        std::fs::write(left.folder().join(FRAMES), torn).unwrap();
        let got = left.reopen().get(left.id).unwrap();
        assert_eq!(got.frames, 3);
        assert_eq!(left.frames_lines(), whole);
    }

    #[test]
    fn a_chunk_without_its_line_is_taken_away() {
        let left = left(3);
        let extra = left.chunk(3);
        std::fs::create_dir_all(extra.parent().unwrap()).unwrap();
        std::fs::copy(left.chunk(2), &extra).unwrap();
        let got = left.reopen().get(left.id).unwrap();
        assert_eq!(got.frames, 3);
        assert!(!extra.exists());
        assert!(!left.chunk(3).parent().unwrap().exists(), "nor its folders");
    }

    #[test]
    fn a_frame_without_its_chunk_ends_what_is_kept() {
        let left = left(3);
        std::fs::remove_file(left.chunk(1)).unwrap();
        let store = left.reopen();
        let got = store.get(left.id).unwrap();
        assert_eq!(got.frames, 1);
        assert_eq!(got.bytes, shape().bytes() as u64 + 4);
        assert_eq!(left.frames_lines().lines().count(), 1);
        assert!(!left.chunk(2).exists(), "what came after it is taken away");
        let reader = store.read(left.id).unwrap();
        assert_eq!(reader.frames(0, 9).unwrap().len(), 1);
        assert!(reader.pixels(1).is_err());
    }

    #[test]
    fn a_line_out_of_place_ends_what_is_kept() {
        let left = left(3);
        let lines: Vec<String> = left.frames_lines().lines().map(String::from).collect();
        let swapped = format!("{}\n{}\n{}\n", lines[0], lines[2], lines[1]);
        std::fs::write(left.folder().join(FRAMES), swapped).unwrap();
        assert_eq!(left.reopen().get(left.id).unwrap().frames, 1);
    }

    #[test]
    fn an_artifact_without_its_file_is_dropped_and_a_file_without_its_record_removed() {
        let left = left(2);
        let files = left.folder().join(FILES);
        std::fs::remove_file(files.join("notes.csv")).unwrap();
        std::fs::write(files.join("stray.bin"), b"half written").unwrap();
        let store = left.reopen();
        let got = store.get(left.id).unwrap();
        assert_eq!((got.frames, got.artifacts), (2, 0));
        assert_eq!(got.bytes, 2 * shape().bytes() as u64);
        assert!(!files.join("stray.bin").exists());
        let records = std::fs::read(left.folder().join(ARTIFACTS)).unwrap();
        assert!(records.is_empty(), "its record is taken away");
        assert!(store.read(left.id).unwrap().artifacts().unwrap().is_empty());
    }

    #[test]
    fn an_artifact_after_one_dropped_is_kept() {
        let left = left(1);
        // A second artifact, its record after the first's.
        let new = NewArtifact::new("focus.csv", ArtifactKind::Table, "text/csv");
        let second = Artifact::of(&new, left.id, b"z,f\n", left.last);
        let mut records = std::fs::read_to_string(left.folder().join(ARTIFACTS)).unwrap();
        records.push_str(&serde_json::to_string(&second).unwrap());
        records.push('\n');
        std::fs::write(left.folder().join(ARTIFACTS), records).unwrap();
        std::fs::write(left.folder().join(FILES).join("focus.csv"), b"z,f\n").unwrap();
        std::fs::remove_file(left.folder().join(FILES).join("notes.csv")).unwrap();
        let store = left.reopen();
        let got = store.get(left.id).unwrap();
        assert_eq!(got.artifacts, 1);
        assert_eq!(got.bytes, shape().bytes() as u64 + 4);
        let reader = store.read(left.id).unwrap();
        let artifacts = reader.artifacts().unwrap();
        assert_eq!(artifacts, std::slice::from_ref(&second));
        assert_eq!(reader.artifact_bytes(second.id).unwrap(), b"z,f\n");
    }

    #[test]
    fn an_artifact_whose_file_is_of_another_size_is_dropped() {
        let left = left(1);
        std::fs::write(left.folder().join(FILES).join("notes.csv"), b"a,").unwrap();
        let got = left.reopen().get(left.id).unwrap();
        assert_eq!(got.artifacts, 0);
        assert!(!left.folder().join(FILES).join("notes.csv").exists());
    }

    #[test]
    fn an_index_behind_its_folder_catches_up() {
        // The last commits before a power cut may be lost; the frames, synced, are not.
        let left = left(3);
        let layout = Layout::new(left.scratch.path()).unwrap();
        let index = Index::open(&layout.index()).unwrap();
        let mut behind = index.entry(left.id).unwrap().unwrap().dataset;
        (behind.frames, behind.artifacts) = (1, 0);
        index.put_dataset(&behind, ORIGIN).unwrap();
        drop(index);
        let got = left.reopen().get(left.id).unwrap();
        assert_eq!((got.frames, got.artifacts), (3, 1));
    }

    #[test]
    fn a_dataset_ended_but_not_committed_is_as_its_metadata_says() {
        let left = left(2);
        let path = left.folder().join(METADATA);
        let mut metadata: Metadata = read_json(&path).unwrap();
        metadata.dataset.state = DatasetState::Complete;
        metadata.dataset.frames = 2;
        metadata.dataset.finished = Some(left.last);
        write_json(&path, &metadata).unwrap();
        let got = left.reopen().get(left.id).unwrap();
        assert_eq!(got, metadata.dataset);
    }

    #[test]
    fn a_dataset_whose_folder_is_gone_is_kept_with_nothing() {
        let left = left(2);
        std::fs::remove_dir_all(left.folder()).unwrap();
        let store = left.reopen();
        let got = store.get(left.id).unwrap();
        assert_eq!(
            (got.state, got.reason.as_deref()),
            (DatasetState::Incomplete, Some(GONE))
        );
        assert_eq!((got.frames, got.artifacts, got.bytes), (0, 0, 0));
        let reader = store.read(left.id).unwrap();
        assert!(reader.frames(0, 9).unwrap().is_empty());
        assert!(reader.artifacts().unwrap().is_empty());
        assert!(left.folder().join(METADATA).is_file());
    }

    #[test]
    fn a_dataset_of_artifacts_alone_keeps_them() {
        let scratch = Scratch::new();
        let clock = ManualClock::new(ORIGIN);
        let store = DiskStore::open(scratch.path(), Arc::new(clock.clone())).unwrap();
        let project = store.ensure_project("Slides").unwrap();
        let spec = DatasetSpec::new("table", DatasetKind::Burst);
        let mut writer = store.writer(project.id, spec).unwrap();
        let table = NewArtifact::new("a.csv", ArtifactKind::Table, "text/csv");
        writer.attach(table, b"x").unwrap();
        let id = writer.id();
        writer.crash();
        drop(store);
        let store = DiskStore::open(scratch.path(), Arc::new(clock)).unwrap();
        let got = store.get(id).unwrap();
        assert_eq!(
            (got.state, got.frames, got.artifacts),
            (DatasetState::Incomplete, 0, 1)
        );
    }

    #[test]
    fn the_trash_is_emptied_when_the_store_opens() {
        let scratch = Scratch::new();
        let binned = scratch.path().join(OWN).join(TRASH).join("x");
        std::fs::create_dir_all(&binned).unwrap();
        std::fs::write(binned.join("y.bin"), b"y").unwrap();
        DiskStore::open(scratch.path(), Arc::new(ManualClock::default())).unwrap();
        assert!(!scratch.path().join(OWN).join(TRASH).exists());
    }
}
