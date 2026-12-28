//! The dataset store (ADR-0010, ADR-0019): `tetera-data-api`'s [`Store`], its writer and its
//! reader, keeping the instrument's datasets in a folder on disk.
//!
//! - **Each project is a folder,** named as the project is, and **each dataset a folder** in
//!   its project's, named by its ID. A dataset's frames are in OME-Zarr v3 with OME-NGFF 0.5's
//!   metadata, each frame a chunk, compressed with zstd; a raw mosaic is kept as the camera
//!   gave it, its Bayer pattern recorded. Beside them are its `metadata.json`, each frame's
//!   entry and each artifact's record, a line of JSON each, and the artifacts' bytes, its
//!   thumbnail among them as its writer gave it.
//! - **An index in SQLite** lists the projects and the datasets without reading their folders.
//! - **Each change is told** to the store's subscribers, in order, before the call that made it
//!   returns.
//! - **A dataset stopped before it finished is kept, incomplete:** abandoned, or its writer
//!   dropped, with what was written; and one the service was writing when it stopped is marked
//!   so when the store next opens, with what its folder holds whole.
//! - **Names Windows can't hold are refused,** and **paths may be long:** every file is opened
//!   by a path Windows takes past 260 characters, whether or not its long paths are on.
//!
//! A folder is opened by one store at a time. Its layout, as ADR-0019 sets it out:
//!
//! ```text
//! <root>\                         the store's folder: the data root's `datasets`
//!   .tetera\                      the store's own, which no project can be called
//!     store.lock                  locked while a store has the folder open
//!     index.db                    the index, in SQLite
//!     trash\                      datasets being deleted
//!   <project>\                    a project, named as it is
//!     project.json                its record
//!     <dataset ID>\               a dataset, named by its ID
//!       metadata.json             its record, and what it was begun with
//!       frames.jsonl              each frame's entry, a line each, in order
//!       artifacts.jsonl           each artifact's record, a line each, in order
//!       artifacts\<name>          each artifact's bytes
//!       image.ome.zarr\           its frames, in OME-Zarr v3
//! ```
//!
//! ```
//! use std::sync::Arc;
//! use tetera_core::frame::{FrameLayout, FramePool, HostAllocator};
//! use tetera_core::{ManualClock, PixelFormat};
//! use tetera_data_api::{DatasetKind, DatasetSpec, DatasetState, FrameRecord, FrameShape};
//!
//! let folder = std::env::temp_dir().join(format!("tetera-store-doc-{}", std::process::id()));
//! let store = tetera_store::open(&folder, Arc::new(ManualClock::default()))?;
//! let project = store.ensure_project("Slides")?;
//! let layout = FrameLayout::new(PixelFormat::Mono8, 64, 48)?;
//! let spec = DatasetSpec::new("Kidney", DatasetKind::Capture).with_shape(FrameShape::of(&layout));
//! let mut writer = store.begin(project.id, spec)?;
//! let frame = FramePool::new(layout, 1, &HostAllocator)?.take()?.freeze();
//! writer.write(&frame, FrameRecord::default())?;
//! let dataset = writer.finish()?;
//! assert_eq!((dataset.state, dataset.frames), (DatasetState::Complete, 1));
//! assert_eq!(store.read(dataset.id)?.pixels(0)?.len(), 64 * 48);
//! // A writer keeps the store open, finished or not, so the folder goes once both have.
//! drop((writer, store));
//! std::fs::remove_dir_all(&folder).ok();
//! # Ok::<(), tetera_core::Error>(())
//! ```

// The calibration sets (ADR-0039), declared here by M3's kickoff for P3.06, whose folder it is.
pub mod calibration;

mod folder;
mod image;
mod index;
mod layout;
mod reader;
mod recover;
mod store;
mod writer;

use std::path::Path;
use std::sync::Arc;
use tetera_core::{Clock, Result};
use tetera_data_api::Store;

/// The instrument's datasets, kept in the folder `root`, made if it isn't there, their times
/// from `clock`: the assembly's entry point (ADR-0015), called once, at start. Refused as busy
/// while another store has the folder open. A dataset that was being written when the last
/// store to open it stopped is marked incomplete, with what its folder holds.
pub fn open(root: &Path, clock: Arc<dyn Clock>) -> Result<Arc<dyn Store>> {
    Ok(Arc::new(store::DiskStore::open(root, clock)?))
}

#[cfg(test)]
pub(crate) mod tests {
    //! What the crate's tests share.

    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A folder of the test's own, under the system's temporary folder, removed when it drops
    /// (Tetera's).
    pub(crate) struct Scratch(PathBuf);

    impl Scratch {
        pub(crate) fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("tetera-store-unit-{}-{n}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&dir).expect("a scratch folder");
            Self(dir)
        }

        pub(crate) fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
