//! Where the service keeps its history, the lock that keeps the folder to one service, and
//! the paths Windows takes past 260 characters.
//!
//! ```text
//! <folder>\          the data root's `jobs`
//!   history.db       the history, in SQLite, with its `-wal` and `-shm` beside it
//!   history.lock     locked while a service has the folder open
//! ```

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::{File, TryLockError};
use std::path::{Component, Path, PathBuf, Prefix};
use tetera_core::{Error, Result};

/// The history's file.
pub(crate) const HISTORY: &str = "history.db";
/// The file a service holds locked while it has the folder open.
pub(crate) const LOCK: &str = "history.lock";

/// The service's folder, held locked: no other service opens it meanwhile, so none marks
/// this one's running jobs as interrupted.
#[derive(Debug)]
pub(crate) struct Folder {
    root: PathBuf,
    /// Locked until it drops, as the service closes.
    _lock: File,
}

impl Folder {
    /// The folder `root`, made absolute, so that each path in it is one Windows takes
    /// whatever its length; made if it isn't there, and locked. Refused as busy while
    /// another service has it.
    pub(crate) fn open(root: &Path) -> Result<Self> {
        let root = std::path::absolute(root)
            .map_err(|e| io(e, format!("the jobs' folder, {}", root.display())))?;
        std::fs::create_dir_all(&root).map_err(|e| io(e, format!("making {}", root.display())))?;
        let path = root.join(LOCK);
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| io(e, format!("opening {}", path.display())))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { root, _lock: file }),
            Err(TryLockError::WouldBlock) => Err(Error::busy(format!(
                "another job service has {} open",
                root.display()
            ))),
            Err(TryLockError::Error(e)) => Err(io(e, format!("locking {}", path.display()))),
        }
    }

    /// The folder, absolute.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The history's file.
    pub(crate) fn history(&self) -> PathBuf {
        self.root.join(HISTORY)
    }
}

/// An error from the file system, met doing `what`.
fn io(e: std::io::Error, what: impl Display) -> Error {
    Error::internal(format!("{what}: {e}")).with_source(e)
}

/// `path`, absolute, as Windows takes a path of any length: `\\?\C:\…`, or `\\?\UNC\…` for a
/// share. The standard library does this itself for a long path, so only what opens files
/// without it needs it: SQLite. A path that is already so, or isn't absolute, is left as it
/// is.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;
    use tetera_core::ErrorKind;

    #[test]
    fn a_path_is_made_verbatim_once() {
        if !cfg!(windows) {
            return;
        }
        let cases = [
            (
                r"C:\ProgramData\Tetera\jobs",
                r"\\?\C:\ProgramData\Tetera\jobs",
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
    fn a_folder_is_made_absolute_and_held_by_one_service_at_a_time() {
        let scratch = Scratch::new();
        let root = scratch.path().join("data").join("jobs");
        let first = Folder::open(&root).unwrap();
        assert!(first.root().is_absolute() && root.is_dir());
        assert!(root.join(LOCK).is_file());
        assert_eq!(first.history(), first.root().join(HISTORY));
        let refused = Folder::open(&root).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Busy, "{refused}");
        assert!(
            refused.message().contains("another job service"),
            "{refused}"
        );
        drop(first);
        Folder::open(&root).expect("free once the first has closed");
    }

    #[test]
    fn a_folder_that_cant_be_made_says_where() {
        let scratch = Scratch::new();
        let file = scratch.path().join("a file");
        std::fs::write(&file, b"in the way").unwrap();
        let refused = Folder::open(&file.join("jobs")).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Internal);
        assert!(refused.message().contains("making"), "{refused}");
    }
}
