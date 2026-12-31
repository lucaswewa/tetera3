//! Where the store keeps things (ADR-0019), the names it refuses, and the paths Windows takes
//! past 260 characters.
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
//!       artifacts.jsonl           each artifact's record, a line each, in order; one in
//!                                 parts with its parts', "parts" (ADR-0047)
//!       artifacts\<name>          each artifact's bytes: one in parts', its own
//!       artifacts\<folder>\       an artifact's parts, each at its name, and .parts.jsonl
//!       artifacts\.partial-<ID>\  an artifact being written in parts
//!       image.ome.zarr\           its frames, in OME-Zarr v3
//! ```

use std::ffi::OsString;
use std::fmt::Display;
use std::path::{Component, Path, PathBuf, Prefix};
use tetera_core::{Error, Id, Result};
use tetera_data_api::Dataset;

/// The store's own folder in its root. A project's name can't begin with a dot, so no project
/// is ever called this.
pub(crate) const OWN: &str = ".tetera";
/// The lock a store holds on its folder while it is open.
pub(crate) const LOCK: &str = "store.lock";
/// The index's file.
pub(crate) const INDEX: &str = "index.db";
/// Where a dataset goes while it is deleted.
pub(crate) const TRASH: &str = "trash";
/// A project's record, in its folder.
pub(crate) const PROJECT: &str = "project.json";
/// A dataset's record, in its folder.
pub(crate) const METADATA: &str = "metadata.json";
/// A dataset's frame entries, a line each.
pub(crate) const FRAMES: &str = "frames.jsonl";
/// A dataset's artifact records, a line each.
pub(crate) const ARTIFACTS: &str = "artifacts.jsonl";
/// The folder of a dataset's artifacts' bytes.
pub(crate) const FILES: &str = "artifacts";
/// A dataset's image: its frames, in OME-Zarr v3.
pub(crate) const IMAGE: &str = "image.ome.zarr";
/// The list of an artifact's parts, in its folder: each part's name and bytes, a line each, in
/// the order written. It begins with a dot, so no part is called this.
pub(crate) const PARTS: &str = ".parts.jsonl";
/// What the folder of an artifact being written in parts is called, before its ID, in the
/// dataset's [`FILES`]. It begins with a dot, so no artifact or folder of parts is called it.
pub(crate) const PARTIAL: &str = ".partial-";
/// The format of what this store writes, in `project.json` and `metadata.json`: a reader
/// refuses a format it doesn't know, and ignores fields it doesn't know.
pub(crate) const FORMAT: u32 = 1;

/// The paths of a store's folder.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    root: PathBuf,
}

impl Layout {
    /// The layout of the store in `root`, made absolute so that each path is one Windows
    /// takes whatever its length.
    pub(crate) fn new(root: &Path) -> Result<Self> {
        let root = std::path::absolute(root)
            .map_err(|e| io(e, format!("the store's folder, {}", root.display())))?;
        Ok(Self { root })
    }

    /// The store's folder.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The store's own folder.
    pub(crate) fn own(&self) -> PathBuf {
        self.root.join(OWN)
    }

    /// The lock's file.
    pub(crate) fn lock(&self) -> PathBuf {
        self.own().join(LOCK)
    }

    /// The index's file.
    pub(crate) fn index(&self) -> PathBuf {
        self.own().join(INDEX)
    }

    /// The trash's folder.
    pub(crate) fn trash(&self) -> PathBuf {
        self.own().join(TRASH)
    }

    /// Project `name`'s folder.
    pub(crate) fn project(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Dataset `id`'s folder, in project `project`'s.
    pub(crate) fn dataset(&self, project: &str, id: Id<Dataset>) -> PathBuf {
        self.project(project).join(id.to_string())
    }
}

/// `path`, absolute, as Windows takes a path of any length: `\\?\C:\…`, or `\\?\UNC\…` for a
/// share. The standard library does this itself for a path past 247 characters, so only what
/// opens files without it needs it: SQLite. A path that is already so is left as it is.
///
/// Through such a path a folder can be named as one of Windows' devices, `CON` or `COM0`, and
/// then nothing else opens it: `tetera-data-api`'s check of a project's or an artifact's name
/// refuses them all, the newer ones since the extension API's 1.0.0-alpha.2.
pub(crate) fn verbatim(path: &Path) -> PathBuf {
    if !cfg!(windows) {
        return path.to_path_buf();
    }
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return path.to_path_buf();
    };
    let mut out = OsString::new();
    match prefix.kind() {
        Prefix::Disk(_) => {
            out.push(r"\\?\");
            out.push(path.as_os_str());
        }
        Prefix::UNC(server, share) => {
            out.push(r"\\?\UNC\");
            out.push(server);
            out.push(r"\");
            out.push(share);
            for part in path.components() {
                if let Component::Normal(part) = part {
                    out.push(r"\");
                    out.push(part);
                }
            }
        }
        _ => return path.to_path_buf(),
    }
    PathBuf::from(out)
}

/// An I/O error, met doing `what`. A name Windows can't hold is the caller's to change; the
/// rest are the store's.
pub(crate) fn io(e: std::io::Error, what: impl Display) -> Error {
    let message = format!("{what}: {e}");
    let error = match e.kind() {
        std::io::ErrorKind::InvalidFilename => Error::invalid_argument(message),
        _ => Error::internal(message),
    };
    error.with_source(e)
}

/// A JSON error, met reading or writing `what`.
pub(crate) fn json(e: serde_json::Error, what: impl Display) -> Error {
    Error::internal(format!("{what}: {e}")).with_source(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_made_verbatim_once() {
        if !cfg!(windows) {
            return;
        }
        let cases = [
            (
                r"C:\ProgramData\Tetera\datasets",
                r"\\?\C:\ProgramData\Tetera\datasets",
            ),
            (r"\\server\share\Tetera", r"\\?\UNC\server\share\Tetera"),
            (r"\\?\C:\already", r"\\?\C:\already"),
            (r"\\?\UNC\server\share\x", r"\\?\UNC\server\share\x"),
            (r"relative\path", r"relative\path"),
        ];
        for (path, want) in cases {
            assert_eq!(verbatim(Path::new(path)), PathBuf::from(want), "{path}");
        }
    }

    #[test]
    fn the_layout_is_absolute_and_its_own_folder_no_projects() {
        let layout = Layout::new(Path::new("datasets")).unwrap();
        assert!(layout.root().is_absolute());
        assert!(layout.own().starts_with(layout.root()));
        let own = layout.own();
        let own = own.file_name().unwrap().to_str().unwrap();
        let refused = tetera_data_api::Project::check_name(own).unwrap_err();
        assert!(refused.to_string().contains("dot"), "{refused}");
        let id = Id::new();
        let dataset = layout.dataset("Slides", id);
        assert!(dataset.ends_with(Path::new("Slides").join(id.to_string())));
    }

    #[test]
    fn a_name_windows_cant_hold_is_the_callers_to_change() {
        let bad = std::io::Error::from(std::io::ErrorKind::InvalidFilename);
        let e = io(bad, "making project \"x\"");
        assert_eq!(e.kind(), tetera_core::ErrorKind::InvalidArgument);
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert_eq!(io(full, "x").kind(), tetera_core::ErrorKind::Internal);
    }
}
