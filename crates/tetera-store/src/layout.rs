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
//!       artifacts.jsonl           each artifact's record, a line each, in order
//!       artifacts\<name>          each artifact's bytes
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

    /// The index's file, as SQLite takes it: see [`verbatim`].
    pub(crate) fn index(&self) -> PathBuf {
        verbatim(&self.own().join(INDEX))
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

/// The names Windows keeps for devices beyond those `tetera-data-api` refuses: `COM0`, `LPT0`,
/// and `COM` or `LPT` with a superscript 1, 2 or 3, with or without an extension. Folders of
/// these names are made through a long path's `\\?\`, and then nothing else opens them.
const DEVICES: [&str; 8] = [
    "COM0",
    "LPT0",
    "COM\u{b9}",
    "COM\u{b2}",
    "COM\u{b3}",
    "LPT\u{b9}",
    "LPT\u{b2}",
    "LPT\u{b3}",
];

/// Whether `name`, a project's or an artifact's (`what`), already checked as a file's name,
/// is also none of [`DEVICES`].
pub(crate) fn check_device(what: &str, name: &str) -> Result<()> {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let device = DEVICES
        .iter()
        .any(|d| d.chars().map(fold).eq(stem.chars().map(fold)));
    if device {
        return Err(Error::invalid_argument(format!(
            "{what}'s name, {name:?}, is one Windows keeps for a device"
        )));
    }
    Ok(())
}

/// `c` in ASCII upper case: device names differ in case alone.
fn fold(c: char) -> char {
    c.to_ascii_uppercase()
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
        if cfg!(windows) {
            assert!(layout.index().to_string_lossy().starts_with(r"\\?\"));
        }
    }

    #[test]
    fn the_devices_windows_keeps_beyond_the_data_apis_are_refused() {
        for name in [
            "COM0",
            "lpt0",
            "COM\u{b9}",
            "com\u{b2}.txt",
            "LPT\u{b3} .csv",
            "Lpt\u{b9}.tar.gz",
        ] {
            let refused = check_device("a project", name).unwrap_err();
            assert!(refused.to_string().contains("device"), "{name}: {refused}");
        }
        for name in ["COM10", "COM0x", "LPT", "Slides", "COM\u{b9}0", "c\u{b9}"] {
            assert!(check_device("a project", name).is_ok(), "{name}");
        }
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
