//! A server's data root, and what seeds it.

use std::path::{Component, Path, PathBuf};
use tetera_core::{Error, Result};

/// A server's data root: the folders its crates keep their data in (ADR-0015), as the
/// server's configuration names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataRoot {
    path: PathBuf,
}

impl DataRoot {
    /// The data root at `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The data root itself.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The server's log: `logs`.
    pub fn logs(&self) -> PathBuf {
        self.path.join("logs")
    }

    /// The settings, per owner: `settings`.
    pub fn settings(&self) -> PathBuf {
        self.path.join("settings")
    }

    /// The jobs' history: `jobs`.
    pub fn jobs(&self) -> PathBuf {
        self.path.join("jobs")
    }

    /// The datasets: `datasets`.
    pub fn datasets(&self) -> PathBuf {
        self.path.join("datasets")
    }

    /// The compiled kernels: `cache\kernels`.
    pub fn kernels(&self) -> PathBuf {
        self.path.join("cache").join("kernels")
    }

    /// The calibration sets' masters: `calibration` (P3.06).
    pub fn calibration(&self) -> PathBuf {
        self.path.join("calibration")
    }

    /// The server's log file: `logs\tetera-server.log`.
    pub fn log_file(&self) -> PathBuf {
        self.logs().join("tetera-server.log")
    }

    /// What the server's log file says so far; empty if there is none yet.
    pub fn log(&self) -> String {
        let bytes = std::fs::read(self.log_file()).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// The path of `relative` in the data root. Refuses a path that isn't relative, or
    /// leaves the data root.
    pub fn join(&self, relative: impl AsRef<Path>) -> Result<PathBuf> {
        let relative = relative.as_ref();
        let inside =
            (relative.components()).all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if !inside || relative.as_os_str().is_empty() {
            let message = format!("{} isn't a path in the data root", relative.display());
            return Err(Error::invalid_argument(message));
        }
        Ok(self.path.join(relative))
    }

    /// Writes `contents` to the file `relative` in the data root, with the folders it is in:
    /// its path.
    pub fn write(&self, relative: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Result<PathBuf> {
        let path = self.join(relative)?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| failed("make", folder, &e))?;
        }
        std::fs::write(&path, contents).map_err(|e| failed("write", &path, &e))?;
        Ok(path)
    }

    /// Copies the folder `from`, and all it holds, into the data root: a fixture.
    pub fn copy_from(&self, from: impl AsRef<Path>) -> Result<()> {
        copy(from.as_ref(), &self.path)
    }
}

/// Copies what the folder `from` holds into the folder `to`, folders and all.
fn copy(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).map_err(|e| failed("make", to, &e))?;
    let entries = std::fs::read_dir(from).map_err(|e| failed("read", from, &e))?;
    for entry in entries {
        let entry = entry.map_err(|e| failed("read", from, &e))?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type().map_err(|e| failed("read", &source, &e))?;
        if kind.is_dir() {
            copy(&source, &target)?;
        } else {
            std::fs::copy(&source, &target).map_err(|e| failed("copy", &source, &e))?;
        }
    }
    Ok(())
}

/// The error of a file that couldn't be `done`.
pub(crate) fn failed(done: &str, path: &Path, error: &std::io::Error) -> Error {
    Error::internal(format!("{} can't be {done}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_folders_are_the_server_s() {
        let root = DataRoot::new(r"D:\lab\data");
        assert_eq!(root.logs(), Path::new(r"D:\lab\data\logs"));
        assert_eq!(
            root.log_file(),
            Path::new(r"D:\lab\data\logs\tetera-server.log")
        );
        assert_eq!(root.kernels(), Path::new(r"D:\lab\data\cache\kernels"));
        assert_eq!(root.settings(), Path::new(r"D:\lab\data\settings"));
        assert_eq!(root.jobs(), Path::new(r"D:\lab\data\jobs"));
        assert_eq!(root.datasets(), Path::new(r"D:\lab\data\datasets"));
        assert_eq!(root.calibration(), Path::new(r"D:\lab\data\calibration"));
    }

    #[test]
    fn only_a_path_inside_it_is_one_of_its_own() {
        let root = DataRoot::new(r"D:\lab\data");
        assert_eq!(
            root.join(r"settings\a.json").unwrap(),
            Path::new(r"D:\lab\data\settings\a.json")
        );
        assert_eq!(
            root.join("settings/a.json").unwrap(),
            Path::new(r"D:\lab\data\settings/a.json")
        );
        for outside in [r"..\a", r"C:\a", r"\a", "", r"a\..\..\b"] {
            assert!(root.join(outside).is_err(), "{outside}");
        }
    }
}
