//! A dataset's reader on disk: the dataset as it was when it was opened. Its record is the
//! index's then; of its files it reads only what that record counts, the first frames'
//! entries and chunks and the first artifacts' records, which a writer never changes, as it
//! only appends. A dataset deleted since is gone, and what is read of it then is not found.
//!
//! An artifact in parts (ADR-0047) is read by its record: its parts' list from the
//! `.parts.jsonl` in its folder, paged as frames are, and a part from its file, found by its
//! name once that is checked, without reading the list.

use crate::folder::{ArtifactLine, offsets, read_lines};
use crate::image::Image;
use crate::layout::{ARTIFACTS, FILES, FRAMES, IMAGE, PARTS, io};
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use tetera_core::{Error, Id, Result};
use tetera_data_api::name::{check_part_name, same_name};
use tetera_data_api::{Artifact, Dataset, DatasetReader, DatasetSpec, FrameEntry, Part, Parts};

/// Reads one dataset of a [`DiskStore`](crate::store::DiskStore).
pub(crate) struct DiskReader {
    dataset: Dataset,
    spec: DatasetSpec,
    folder: PathBuf,
    /// Where its frames' entries begin, read once it is asked for them.
    offsets: Mutex<Option<Arc<Vec<u64>>>>,
    /// Its image, opened once it is asked for pixels.
    image: Mutex<Option<Arc<Image>>>,
    /// Where each line of an artifact's parts' list begins, read once it is asked for them.
    lists: Mutex<HashMap<Id<Artifact>, Arc<Vec<u64>>>>,
}

impl DiskReader {
    pub(crate) fn new(dataset: Dataset, spec: DatasetSpec, folder: PathBuf) -> Self {
        Self {
            dataset,
            spec,
            folder,
            offsets: Mutex::new(None),
            image: Mutex::new(None),
            lists: Mutex::new(HashMap::new()),
        }
    }

    /// Its artifacts' records, as many as it holds.
    fn records(&self) -> Result<Vec<ArtifactLine>> {
        let artifacts = self.dataset.artifacts;
        if artifacts == 0 {
            return Ok(Vec::new());
        }
        let path = self.folder.join(ARTIFACTS);
        let offsets = offsets(&path, artifacts).map_err(|e| self.gone(e))?;
        read_lines(&path, &offsets, 0, artifacts as usize).map_err(|e| self.gone(e))
    }

    /// Artifact `id`'s record, or not found.
    fn record(&self, id: Id<Artifact>) -> Result<ArtifactLine> {
        let found = self.records()?.into_iter().find(|r| r.artifact.id == id);
        found.ok_or_else(|| {
            Error::not_found(format!("dataset {} has no artifact {id}", self.dataset.id))
        })
    }

    /// The `.parts.jsonl` of the artifact whose parts are in `folder`.
    fn list(&self, folder: &str) -> PathBuf {
        self.folder.join(FILES).join(folder).join(PARTS)
    }

    /// Where each of artifact `id`'s parts' lines begins in `list`, its `count` parts', and
    /// where the last ends.
    fn list_offsets(&self, id: Id<Artifact>, list: &Path, count: u64) -> Result<Arc<Vec<u64>>> {
        let mut lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(offsets) = lists.get(&id) {
            return Ok(Arc::clone(offsets));
        }
        let read = Arc::new(offsets(list, count).map_err(|e| self.gone(e))?);
        lists.insert(id, Arc::clone(&read));
        Ok(read)
    }

    /// Its frames' entries' offsets: as many as it holds frames, and where the last ends, of
    /// those its file holds. Reading what the file doesn't hold is refused then.
    fn offsets(&self) -> Result<Arc<Vec<u64>>> {
        let mut offsets = self.offsets.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(offsets) = &*offsets {
            return Ok(Arc::clone(offsets));
        }
        let path = self.folder.join(FRAMES);
        let read = crate::folder::offsets(&path, self.dataset.frames).map_err(|e| self.gone(e))?;
        let read = Arc::new(read);
        *offsets = Some(Arc::clone(&read));
        Ok(read)
    }

    /// Its image.
    fn image(&self) -> Result<Arc<Image>> {
        let mut image = self.image.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(image) = &*image {
            return Ok(Arc::clone(image));
        }
        let shape = self.dataset.shape.ok_or_else(|| {
            Error::not_found(format!("dataset {} holds no frames", self.dataset.id))
        })?;
        let opened = Image::open(&self.folder.join(IMAGE), shape).map_err(|e| self.gone(e))?;
        let opened = Arc::new(opened);
        *image = Some(Arc::clone(&opened));
        Ok(opened)
    }

    /// `e`, or not found if the dataset's folder is gone: it was deleted since.
    fn gone(&self, e: Error) -> Error {
        if self.folder.is_dir() {
            return e;
        }
        Error::not_found(format!(
            "dataset {} was deleted after it was opened",
            self.dataset.id
        ))
    }
}

impl DatasetReader for DiskReader {
    fn dataset(&self) -> &Dataset {
        &self.dataset
    }

    fn spec(&self) -> &DatasetSpec {
        &self.spec
    }

    fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>> {
        let frames = self.dataset.frames;
        if from >= frames || count == 0 {
            return Ok(Vec::new());
        }
        let offsets = self.offsets()?;
        let to = from.saturating_add(count as u64).min(frames);
        let (from, to) = (from as usize, to as usize);
        let path = self.folder.join(FRAMES);
        read_lines(&path, &offsets, from, to).map_err(|e| self.gone(e))
    }

    fn pixels(&self, index: u64) -> Result<Vec<u8>> {
        let frames = self.dataset.frames;
        if index >= frames {
            return Err(Error::not_found(format!(
                "dataset {} holds {frames} frames, not frame {index}",
                self.dataset.id
            )));
        }
        let read = self.image()?.read(index).map_err(|e| self.gone(e))?;
        read.ok_or_else(|| {
            self.gone(Error::internal(format!(
                "frame {index} of dataset {} is missing from its image",
                self.dataset.id
            )))
        })
    }

    fn artifacts(&self) -> Result<Vec<Artifact>> {
        Ok(self.records()?.into_iter().map(|r| r.artifact).collect())
    }

    fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>> {
        let artifacts = self.artifacts()?;
        let Some(artifact) = artifacts.iter().find(|a| a.id == id) else {
            return Err(Error::not_found(format!(
                "dataset {} has no artifact {id}",
                self.dataset.id
            )));
        };
        let path = self.folder.join(FILES).join(&artifact.name);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let lost = Error::internal(format!("{} is missing", path.display()));
                return Err(self.gone(lost));
            }
            Err(e) => return Err(io(e, format!("reading {}", path.display()))),
        };
        if bytes.len() as u64 != artifact.bytes {
            return Err(Error::internal(format!(
                "{} holds {} bytes, not the {} attached",
                path.display(),
                bytes.len(),
                artifact.bytes
            )));
        }
        Ok(bytes)
    }

    fn parts(&self) -> Result<Vec<Parts>> {
        Ok(self
            .records()?
            .iter()
            .filter_map(ArtifactLine::parts)
            .collect())
    }

    fn artifact_parts(&self, id: Id<Artifact>, from: u64, count: usize) -> Result<Vec<Part>> {
        let record = self.record(id)?;
        let Some(parts) = &record.parts else {
            return Ok(Vec::new());
        };
        if from >= parts.count || count == 0 {
            return Ok(Vec::new());
        }
        let list = self.list(&parts.folder);
        let offsets = self.list_offsets(id, &list, parts.count)?;
        let to = from.saturating_add(count as u64).min(parts.count);
        read_lines(&list, &offsets, from as usize, to as usize).map_err(|e| self.gone(e))
    }

    fn artifact_part(&self, id: Id<Artifact>, name: &str) -> Result<Vec<u8>> {
        let record = self.record(id)?;
        let no_part = || {
            Error::not_found(format!(
                "artifact {:?} of dataset {} has no part {name:?}",
                record.artifact.name, self.dataset.id
            ))
        };
        let Some(parts) = &record.parts else {
            return Err(no_part());
        };
        // A name that isn't a part's, or isn't in the artifact's folder, names none of its
        // parts: so it never climbs out of the folder.
        let mut files = name.split('/');
        let folder = files.next().unwrap_or_default();
        if check_part_name(name).is_err() || !same_name(folder, &parts.folder) {
            return Err(no_part());
        }
        let mut path = self.folder.join(FILES).join(&parts.folder);
        path.extend(files);
        match std::fs::read(&path) {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.kind() == ErrorKind::NotFound || path.is_dir() => Err(self.gone(no_part())),
            Err(e) => Err(io(e, format!("reading {}", path.display()))),
        }
    }
}
