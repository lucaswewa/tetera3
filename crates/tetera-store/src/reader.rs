//! A dataset's reader on disk: the dataset as it was when it was opened. Its record is the
//! index's then; of its files it reads only what that record counts, the first frames'
//! entries and chunks and the first artifacts' records, which a writer never changes, as it
//! only appends. A dataset deleted since is gone, and what is read of it then is not found.

use crate::folder::{offsets, read_lines};
use crate::image::Image;
use crate::layout::{ARTIFACTS, FILES, FRAMES, IMAGE, io};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use tetera_core::{Error, Id, Result};
use tetera_data_api::{Artifact, Dataset, DatasetReader, DatasetSpec, FrameEntry};

/// Reads one dataset of a [`DiskStore`](crate::store::DiskStore).
pub(crate) struct DiskReader {
    dataset: Dataset,
    spec: DatasetSpec,
    folder: PathBuf,
    /// Where its frames' entries begin, read once it is asked for them.
    offsets: Mutex<Option<Arc<Vec<u64>>>>,
    /// Its image, opened once it is asked for pixels.
    image: Mutex<Option<Arc<Image>>>,
}

impl DiskReader {
    pub(crate) fn new(dataset: Dataset, spec: DatasetSpec, folder: PathBuf) -> Self {
        Self {
            dataset,
            spec,
            folder,
            offsets: Mutex::new(None),
            image: Mutex::new(None),
        }
    }

    /// Its frames' entries' offsets: as many as it holds frames, and where the last ends.
    fn offsets(&self) -> Result<Arc<Vec<u64>>> {
        let mut offsets = self.offsets.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(offsets) = &*offsets {
            return Ok(Arc::clone(offsets));
        }
        let path = self.folder.join(FRAMES);
        let read = offsets_of(&path, self.dataset.frames).map_err(|e| self.gone(e))?;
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

/// The offsets of the first `frames` entries in `path`, which must hold them.
fn offsets_of(path: &std::path::Path, frames: u64) -> Result<Vec<u64>> {
    let found = offsets(path, frames)?;
    if (found.len() as u64) < frames + 1 {
        return Err(Error::internal(format!(
            "{} holds {} frames' entries, not the {frames} written",
            path.display(),
            found.len() - 1
        )));
    }
    Ok(found)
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
        let artifacts = self.dataset.artifacts;
        if artifacts == 0 {
            return Ok(Vec::new());
        }
        let path = self.folder.join(ARTIFACTS);
        let offsets = offsets(&path, artifacts).map_err(|e| self.gone(e))?;
        if (offsets.len() as u64) < artifacts + 1 {
            return Err(self.gone(Error::internal(format!(
                "{} holds {} artifacts' records, not the {artifacts} attached",
                path.display(),
                offsets.len() - 1
            ))));
        }
        read_lines(&path, &offsets, 0, artifacts as usize).map_err(|e| self.gone(e))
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
}
