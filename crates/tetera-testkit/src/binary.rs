//! Where the server's binary is: the one `TETERA_SERVER` names, else the one the workspace's
//! build made, in the target folder the running test's own binary is in.
//!
//! The workspace's binaries, `tetera-server.exe` among them, are in `target\<profile>`. A
//! test's binary is below it: in `build\<crate>\<hash>\out` as cargo lays the folder out
//! now, in `deps` as it did before, and an example's in `examples`; a tool's is beside the
//! server already. So the server is looked for in the running binary's folder and in each
//! of the few above it. Tests never call cargo, so none is built here: without one, the
//! error says how to build it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use tetera_core::{Error, Result};

/// The variable that names another binary of the server.
pub const VARIABLE: &str = "TETERA_SERVER";

/// How many folders above the running binary's are looked in.
const ABOVE: usize = 5;

/// The server's binary's file name: `tetera-server.exe` on Windows.
pub fn file_name() -> String {
    format!("tetera-server{}", std::env::consts::EXE_SUFFIX)
}

/// The server's binary: [`VARIABLE`]'s, else the workspace's own (above).
pub fn find() -> Result<PathBuf> {
    let named = std::env::var_os(VARIABLE);
    let running = std::env::current_exe()
        .map_err(|e| Error::internal(format!("the running binary can't be found: {e}")))?;
    find_from(named.as_deref(), &running)
}

/// The server's binary, `named` by the variable, or near `running`, the running binary.
pub fn find_from(named: Option<&OsStr>, running: &Path) -> Result<PathBuf> {
    if let Some(named) = named.filter(|n| !n.is_empty()) {
        let path = PathBuf::from(named);
        if path.is_file() {
            return Ok(path);
        }
        let message = format!("{VARIABLE} names {}, which isn't there", path.display());
        return Err(Error::not_found(message));
    }
    let found = (looked_in(running).into_iter()).find(|path| path.is_file());
    found.ok_or_else(|| {
        Error::not_found(format!(
            "there is no tetera-server at {}: build it with `cargo build -p tetera-server` \
             (`cargo test --workspace` does), or name one in {VARIABLE}",
            expected(running).display()
        ))
    })
}

/// Where the server is looked for, for the binary at `running`, in order.
fn looked_in(running: &Path) -> Vec<PathBuf> {
    let folders = running.ancestors().skip(1).take(ABOVE + 1);
    folders.map(|folder| folder.join(file_name())).collect()
}

/// Where the workspace's build puts the server, for the binary at `running`: above the
/// nearest `build`, `deps` or `examples` folder it is in, else beside it.
fn expected(running: &Path) -> PathBuf {
    let folders = running.ancestors().skip(1).take(ABOVE + 1);
    for folder in folders {
        let name = folder.file_name().and_then(OsStr::to_str);
        if let (Some("build" | "deps" | "examples"), Some(profile)) = (name, folder.parent()) {
            return profile.join(file_name());
        }
    }
    let beside = running.parent().unwrap_or(Path::new("."));
    beside.join(file_name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_is_expected_beside_the_workspace_s_binaries() {
        let target = Path::new(r"D:\repos\tetera3\target\debug");
        let server = target.join(file_name());
        let now = target.join(r"build\tetera-testkit\0123abcd\out\servers-0123abcd.exe");
        assert_eq!(expected(&now), server);
        assert!(looked_in(&now).contains(&server));
        let before = target.join(r"deps\servers-0123.exe");
        assert_eq!(expected(&before), server);
        assert_eq!(looked_in(&before)[1], server);
        assert_eq!(expected(&target.join(r"examples\tour.exe")), server);
        assert_eq!(expected(&target.join("tool.exe")), server);
        assert_eq!(looked_in(&target.join("tool.exe"))[0], server);
    }

    #[test]
    fn a_server_that_isn_t_there_says_how_to_build_one() {
        let running = Path::new(r"Z:\nowhere\target\debug\build\x\0123\out\servers.exe");
        let error = find_from(None, running).unwrap_err();
        assert_eq!(error.kind(), tetera_core::ErrorKind::NotFound);
        assert!(
            error.message().contains("cargo build -p tetera-server"),
            "{error}"
        );
        let expected = format!(r"Z:\nowhere\target\debug\{}", file_name());
        assert!(error.message().contains(&expected), "{error}");
        let named = find_from(Some(OsStr::new(r"Z:\elsewhere.exe")), running).unwrap_err();
        assert!(named.message().contains(VARIABLE), "{named}");
        // An empty variable is none.
        let empty = find_from(Some(OsStr::new("")), running).unwrap_err();
        assert!(empty.message().contains("cargo build"), "{empty}");
    }

    #[test]
    fn the_running_test_finds_the_server_the_workspace_built() {
        // `cargo test --workspace` builds it, as the gates run it; `cargo test -p` alone may
        // not have, so this only reads where it would be.
        let running = std::env::current_exe().unwrap();
        let profile = expected(&running);
        assert!(
            looked_in(&running).contains(&profile),
            "{}",
            profile.display()
        );
    }
}
