//! grblHAL's simulator: where the owner unpacks it, and running it on a TCP port.

use std::fs;
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

/// Where the owner unpacks the simulator, from the repository's root. Git ignores it.
pub const SIM: &str = r"spikes\grbl-probe\sim";

/// The folders the simulator may be in, as the doctor looks: the spike's own `sim`, and from
/// a worktree under `.claude\worktrees`, the main checkout's.
pub fn folders(spike: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![spike.join("sim")];
    let root = spike.parent().and_then(Path::parent);
    let worktrees = root
        .and_then(Path::parent)
        .filter(|w| w.ends_with(".claude/worktrees"));
    if let Some(main) = worktrees.and_then(Path::parent).and_then(Path::parent) {
        dirs.push(main.join(SIM));
    }
    dirs
}

/// The files in `dir` with one of `extensions`, such as `exe` and `zip`, with their sizes in
/// bytes, by name.
pub fn files(dir: &Path, extensions: &[&str]) -> Vec<(String, u64)> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let ext = |x: &std::ffi::OsStr| extensions.iter().any(|e| x.eq_ignore_ascii_case(e));
    let wanted = |e: &fs::DirEntry| e.path().extension().is_some_and(ext);
    let size = |e: &fs::DirEntry| e.metadata().map_or(0, |m| m.len());
    let mut found: Vec<(String, u64)> = entries
        .filter(wanted)
        .map(|e| (e.file_name().to_string_lossy().into_owned(), size(&e)))
        .collect();
    found.sort();
    found
}

/// The simulator: the first `.exe` that isn't the validator, in the first of `dirs` that
/// has one.
pub fn find(dirs: &[PathBuf]) -> Result<PathBuf, String> {
    for dir in dirs {
        let mut exes = files(dir, &["exe"]).into_iter();
        if let Some((name, _)) = exes.find(|(n, _)| !n.to_lowercase().contains("validator")) {
            return Ok(dir.join(name));
        }
    }
    let looked: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
    Err(format!(
        "no simulator in {}: the owner builds it with grblHAL's Web Builder (driver \
         Simulator, board Windows) and unpacks it in {SIM}",
        looked.join(" or ")
    ))
}

/// A port the system picks, let go at once, for a test's simulator.
pub fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

/// A simulator running on a port, in a folder of its own.
pub struct Sim {
    /// The port it listens on.
    pub port: u16,
    /// The folder it runs in, where its output goes, as `output.txt`.
    pub dir: PathBuf,
    child: Child,
    /// Kept open: with `-p`, the simulator reads hardware events from its stdin.
    _stdin: Option<ChildStdin>,
}

impl Sim {
    /// Starts `exe -p <port>` in `dir`, which it makes if it must.
    pub fn start(exe: &Path, port: u16, dir: &Path) -> io::Result<Sim> {
        fs::create_dir_all(dir)?;
        let out = fs::File::create(dir.join("output.txt"))?;
        let mut child = Command::new(exe)
            .args(["-p", &port.to_string()])
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(out.try_clone()?)
            .stderr(out)
            .spawn()?;
        let _stdin = child.stdin.take();
        Ok(Sim {
            port,
            dir: dir.into(),
            child,
            _stdin,
        })
    }

    /// Its process's ID.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Whether its process has ended, and how.
    pub fn ended(&mut self) -> Option<String> {
        self.child
            .try_wait()
            .ok()
            .flatten()
            .map(|status| status.to_string())
    }

    /// Kills its process, if it is running, and waits for it to end.
    pub fn kill(&mut self) -> io::Result<()> {
        if self.child.try_wait()?.is_none() {
            self.child.kill()?;
        }
        self.child.wait().map(|_| ())
    }
}

impl Drop for Sim {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_looks_where_the_doctor_does() {
        let worktree = Path::new(r"D:\repos\tetera3\.claude\worktrees\p\spikes\grbl-probe");
        let main = PathBuf::from(r"D:\repos\tetera3\spikes\grbl-probe\sim");
        assert_eq!(folders(worktree), vec![worktree.join("sim"), main.clone()]);
        let checkout = Path::new(r"D:\repos\tetera3\spikes\grbl-probe");
        assert_eq!(folders(checkout), vec![main]);
    }

    #[test]
    fn a_missing_simulator_says_where_it_looked_and_how_to_get_it() {
        let why = find(&[PathBuf::from(r"Z:\nowhere\sim")]).unwrap_err();
        assert!(
            why.contains(r"Z:\nowhere\sim") && why.contains("Web Builder"),
            "{why}"
        );
    }
}
