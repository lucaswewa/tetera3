//! How the doctor reads the machine: the [`Probe`] its checks ask, and [`System`], which asks
//! Windows' own tools (`vswhere`, `nvidia-smi`, `powercfg`, `reg`, PowerShell's CIM queries).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What the checks ask of the machine. Tests answer with a fake.
pub trait Probe {
    /// What `program args` printed, when it ran and succeeded: its output, or its errors when
    /// it printed nothing else.
    fn run(&self, program: &str, args: &[&str]) -> Option<String>;
    /// An environment variable, when set and not empty.
    fn env(&self, name: &str) -> Option<String>;
    /// A file's text.
    fn read(&self, path: &Path) -> Option<String>;
    /// Whether a file or folder is there.
    fn exists(&self, path: &Path) -> bool;
    /// The names in a folder; none when it isn't there.
    fn list(&self, dir: &Path) -> Vec<String>;
    /// The GPU's clocks sampled while a load runs on it, each as `nvidia-smi` answers
    /// `--query-gpu=clocks.gr,clocks.max.gr,pstate` in [`CSV`]: "1590, 1635, P0".
    fn under_load(&self) -> Result<Vec<String>, String>;
}

/// `nvidia-smi`'s answers as plain values.
pub const CSV: &str = "--format=csv,noheader,nounits";

/// PowerShell's answer to `script`, which quotes with `'` only.
pub fn powershell(probe: &dyn Probe, script: &str) -> Option<String> {
    let args = ["-NoProfile", "-NonInteractive", "-Command", script];
    probe.run("powershell", &args)
}

/// A file's version, from its version resource.
pub fn file_version(probe: &dyn Probe, path: &Path) -> Option<String> {
    let path = path.display().to_string().replace('\'', "''");
    let script = format!("(Get-Item -LiteralPath '{path}').VersionInfo.FileVersion");
    let version = powershell(probe, &script)?;
    Some(version.trim().to_string()).filter(|v| !v.is_empty())
}

/// The machine itself, with commands run in the workspace's root.
pub struct System {
    root: PathBuf,
}

impl System {
    /// The machine, for the workspace at `root`.
    pub fn new(root: &Path) -> Self {
        System {
            root: root.to_path_buf(),
        }
    }
}

impl Probe for System {
    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let output = Command::new(program)
            .args(args)
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())?;
        let text = if output.stdout.is_empty() {
            output.stderr
        } else {
            output.stdout
        };
        Some(String::from_utf8_lossy(&text).into_owned())
    }

    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|value| !value.is_empty())
    }

    fn read(&self, path: &Path) -> Option<String> {
        fs::read_to_string(path).ok()
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn list(&self, dir: &Path) -> Vec<String> {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        entries
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn under_load(&self) -> Result<Vec<String>, String> {
        Err("the GPU's load waits on the owner's choice (docs/notes/P0.07.md)".to_string())
    }
}
