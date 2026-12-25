//! The token's folder, restricted on every start that keeps a token in it, before the token
//! is read or written (ADR-0033): by Windows' own `icacls`, as `tetera-api-system` asks `reg`
//! (P1.18), since the server has no unsafe code.
//!
//! The folder inherits nothing from the data root, which in `C:\ProgramData` lets every user
//! of the PC read what it holds. It gives full control, inherited by what it holds, to three
//! alone, each named by its SID, which a Windows in any language reads alike:
//! - **LocalSystem** (`S-1-5-18`), which the service runs as (Q5);
//! - **the administrators** (`S-1-5-32-544`), who read the token to give it to whoever opens
//!   the app;
//! - **the owner** of the folder, and of each file in it (`OWNER RIGHTS`, `S-1-3-4`): the
//!   account that made it, so that a server started in a console by a user who isn't
//!   elevated, as the tests and Checkpoint B start it, goes on reading the token it made.
//!
//! Restricted again on every start, the folder sheds again what it inherits, if a reset gave
//! it back the data root's permissions, and gets back the three's grants; and a token
//! written into it by hand is restricted as one the server made. A grant given another
//! account on the folder itself stays, as an administrator's to give.
//!
//! What it doesn't cover is a folder another user of the PC made before the server first
//! started, as its owner is theirs: the installer closes that, as no ordinary user may make
//! anything in the data root it restricts (ADR-0033).

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use tetera_ext_api::core::{Error, Result};

/// What the folder grants, each by its SID: full control, inherited by its files (`OI`) and
/// folders (`CI`).
pub const GRANTS: [&str; 3] = [
    "*S-1-5-18:(OI)(CI)F",
    "*S-1-5-32-544:(OI)(CI)F",
    "*S-1-3-4:(OI)(CI)F",
];

/// Restricts `folder` to [`GRANTS`]: it inherits nothing, and what it holds inherits them.
/// Refused, in `icacls`'s words, if `icacls` fails: the server then neither reads nor writes a
/// token there, and doesn't start.
pub fn restrict(folder: &Path) -> Result<()> {
    let output = icacls(folder).output().map_err(|e| {
        Error::internal(format!(
            "`icacls` won't run to restrict the token's folder {}, so the server keeps no \
             token there: {e}",
            folder.display()
        ))
    })?;
    if output.status.success() {
        return Ok(());
    }
    Err(Error::internal(format!(
        "the token's folder {} can't be restricted to LocalSystem, the administrators and its \
         owner, so the server keeps no token there: `icacls` said {} ({}). The server changes \
         the folder's permissions as the account it runs as, which must be LocalSystem, an \
         elevated administrator, or the folder's owner",
        folder.display(),
        words(&output),
        output.status
    )))
}

/// What `icacls` said, its errors and then its output, on one line.
fn words(output: &Output) -> String {
    let lines: Vec<String> = [&output.stderr, &output.stdout]
        .into_iter()
        .flat_map(|said| {
            (String::from_utf8_lossy(said).lines())
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    if lines.is_empty() {
        "nothing".to_owned()
    } else {
        format!("\"{}\"", lines.join(" "))
    }
}

/// `icacls` restricting `folder`: by its full path, run from the system folder, as `reg` is
/// (P1.18), so that no other `icacls` is found first, and none left running holds a folder of
/// the server's.
pub(super) fn icacls(folder: &Path) -> Command {
    let system = std::env::var_os("SystemRoot").map(|root| PathBuf::from(root).join("System32"));
    let mut command = match &system {
        Some(system) => Command::new(system.join("icacls.exe")),
        None => Command::new("icacls"),
    };
    command
        .arg(folder)
        .args(["/inheritance:r", "/grant:r"])
        .args(GRANTS)
        .current_dir(system.unwrap_or_else(std::env::temp_dir))
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// No console window for `icacls`, when the server has none.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icacls_runs_by_its_full_path_and_grants_by_sid_alone() {
        let command = icacls(Path::new(r"D:\data\network"));
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(
            args,
            [
                r"D:\data\network",
                "/inheritance:r",
                "/grant:r",
                "*S-1-5-18:(OI)(CI)F",
                "*S-1-5-32-544:(OI)(CI)F",
                "*S-1-3-4:(OI)(CI)F",
            ]
        );
        let Some(root) = std::env::var_os("SystemRoot") else {
            return;
        };
        let system = PathBuf::from(root).join("System32");
        assert_eq!(command.get_program(), system.join("icacls.exe"));
        assert_eq!(command.get_current_dir(), Some(system.as_path()));
    }

    #[test]
    fn what_icacls_said_is_given_on_one_line_its_errors_first() {
        let output = |stdout: &str, stderr: &str| Output {
            status: std::process::ExitStatus::default(),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        };
        assert_eq!(
            words(&output(
                "Successfully processed 0 files; Failed processing 1 files\r\n",
                "D:\\data\\network: Access is denied.\r\n",
            )),
            "\"D:\\data\\network: Access is denied. Successfully processed 0 files; Failed \
             processing 1 files\""
        );
        assert_eq!(words(&output("  \r\n", "")), "nothing");
    }
}
