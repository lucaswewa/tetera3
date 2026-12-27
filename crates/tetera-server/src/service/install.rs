//! Installing and removing the service (ADR-0031): `--install` and `--uninstall`, each of
//! which needs an administrator, and the owner's word on the laptop that is the instrument,
//! as each changes the machine.
//!
//! - **`--install`** registers the server with the Service Control Manager, through
//!   teta-wot's `install`: the service [`NAME`], run as LocalSystem, started with Windows
//!   ([`options`]), on the configuration `--config` names, which must read. Then it sets
//!   what the Service Control Manager does after a failure, by Windows' own `sc.exe`, as
//!   teta-wot sets nothing ([`recovery`]): a crash, a kill, or a stop with an error is
//!   restarted. Registered whole, or not at all: if `sc.exe` fails, the registration is
//!   removed again.
//! - **`--uninstall`** stops the service, if it runs, and removes it, through teta-wot's
//!   `uninstall`. Windows removes it once its process has ended. The data root is left as
//!   it is.
//!
//! What each says of a refusal is in Windows' words, and, for the refusals an owner meets,
//! in the server's too ([`words`]).

use super::{DESCRIPTION, DISPLAY_NAME, NAME, configuration_file, given};
use crate::Cli;
use crate::config::Config;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Output, Stdio};
use teta_wot::server::service::{self, InstallOptions, ServiceError};

/// How long the Service Control Manager counts failures for: a day without one forgets
/// them, so the next is restarted at once again.
pub const RESET_S: u32 = 86_400;

/// How long the Service Control Manager waits before each restart after a failure, the
/// first, the second, then every one after: 5 s, 30 s, 60 s.
pub const RESTARTS_MS: [u32; 3] = [5_000, 30_000, 60_000];

/// `ERROR_ACCESS_DENIED`: not an administrator.
const ACCESS_DENIED: i32 = 5;

/// `ERROR_SERVICE_DOES_NOT_EXIST`.
const DOES_NOT_EXIST: i32 = 1060;

/// `ERROR_SERVICE_MARKED_FOR_DELETE`: removed, its process not yet ended.
const MARKED_FOR_DELETE: i32 = 1072;

/// `ERROR_SERVICE_EXISTS`.
const EXISTS: i32 = 1073;

/// Installs the service as `cli` asks: its exit code. 2 if the configuration won't do, as
/// the service would then stop as it started; 1 if Windows refuses.
pub(super) fn install(cli: &Cli) -> ExitCode {
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(e) => {
            eprintln!(
                "tetera-server: the program's own path is unknown, so nothing was installed: {e}"
            );
            return ExitCode::FAILURE;
        }
    };
    let file = configuration_file(cli);
    // As the service will serve it: the file's, with the port `--install` was given over it.
    let config = match Config::load(&file) {
        Ok(config) => given(cli, config),
        Err(e) => {
            eprintln!(
                "tetera-server: the service would read {}, which won't do, so nothing was \
                 installed: {e}",
                file.display()
            );
            return ExitCode::from(2);
        }
    };
    if let Err(e) = service::install(&options(cli, &program, &file)) {
        eprintln!(
            "tetera-server: the service `{NAME}` wasn't installed: {}",
            words(&e)
        );
        return ExitCode::FAILURE;
    }
    for command in recovery() {
        if let Err(why) = ran(command) {
            // All or nothing: a service that isn't restarted after a failure isn't installed.
            let undone = match service::uninstall(NAME) {
                Ok(()) => "so it was removed again".to_owned(),
                Err(e) => format!(
                    "and it couldn't be removed again, so remove it with `tetera-server \
                     --uninstall`: {}",
                    words(&e)
                ),
            };
            eprintln!(
                "tetera-server: the service `{NAME}` was registered, but what follows its \
                 failures wasn't set, {undone}: {why}"
            );
            return ExitCode::FAILURE;
        }
    }
    let port = config.server.port;
    let logs = config.folders().logs;
    println!(
        "tetera-server: installed the service `{NAME}`, as LocalSystem, started with Windows \
         and restarted after a failure: {} --config {}",
        program.display(),
        file.display()
    );
    println!(
        "tetera-server: `Start-Service {NAME}` starts it now; it serves on port {port}, and logs \
         to {}",
        logs.join(crate::logging::FILE).display()
    );
    ExitCode::SUCCESS
}

/// Removes the service: its exit code, 1 if Windows refuses or it isn't installed.
pub(super) fn uninstall() -> ExitCode {
    match service::uninstall(NAME) {
        Ok(()) => {
            println!(
                "tetera-server: removed the service `{NAME}`: Windows lets it go once its \
                 process has ended. Its data root is as it was."
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!(
                "tetera-server: the service `{NAME}` wasn't removed: {}",
                words(&e)
            );
            ExitCode::FAILURE
        }
    }
}

/// The service `cli` asks for, the program at `program` on the configuration `file`: the
/// service [`NAME`], run as LocalSystem (as teta-wot registers every service) and started
/// with Windows, with the command line of a console's start, `--config` with `file`'s full
/// path, and `--port` if `cli` gives one.
pub fn options(cli: &Cli, program: &Path, file: &Path) -> InstallOptions {
    let mut arguments: Vec<OsString> = vec!["--config".into(), file.as_os_str().to_owned()];
    if let Some(port) = cli.port {
        arguments.extend(["--port".into(), port.to_string().into()]);
    }
    InstallOptions {
        name: NAME.to_owned(),
        display_name: DISPLAY_NAME.to_owned(),
        description: DESCRIPTION.to_owned(),
        executable: program.to_path_buf(),
        arguments,
        automatic: true,
    }
}

/// What the Service Control Manager does after a failure, as Windows' `sc.exe` sets it:
/// - `failure`: the service restarted [`RESTARTS_MS`] after each failure, the last delay
///   for every failure after the third, the count forgotten after [`RESET_S`] without one;
/// - `failureflag 1`: a stop with an error, an exit code but 0, is a failure as a crash is.
///
/// A stop asked for, by `Stop-Service`, the `power` Thing's restart or the PC's shutdown,
/// ends with 0, and is none.
pub fn recovery() -> [Command; 2] {
    let actions: Vec<String> = (RESTARTS_MS.iter())
        .map(|ms| format!("restart/{ms}"))
        .collect();
    let reset = RESET_S.to_string();
    [
        sc(&[
            "failure",
            NAME,
            "reset=",
            &reset,
            "actions=",
            &actions.join("/"),
        ]),
        sc(&["failureflag", NAME, "1"]),
    ]
}

/// Windows' `sc.exe` with `args`: by its full path, run from the system folder, as P2.21 runs
/// `icacls`, so that no other `sc` is found first.
fn sc(args: &[&str]) -> Command {
    let system = system_folder();
    let mut command = Command::new(system.join("sc.exe"));
    command.args(args).current_dir(system).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// No console window for `sc.exe`.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Windows' system folder, `%SystemRoot%\System32`: `C:\Windows\System32` if `SystemRoot`
/// isn't set.
fn system_folder() -> PathBuf {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    root.join("System32")
}

/// Runs `command`: why it failed, in its own words, if it did.
fn ran(mut command: Command) -> Result<(), String> {
    let line = shown(&command);
    let output = command
        .output()
        .map_err(|e| format!("`{line}` won't run: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "`{line}` said {} ({})",
        said(&output),
        output.status
    ))
}

/// `command` as one line: its program and its arguments.
pub fn shown(command: &Command) -> String {
    let mut line = command.get_program().to_string_lossy().into_owned();
    for arg in command.get_args() {
        line.push(' ');
        line.push_str(&arg.to_string_lossy());
    }
    line
}

/// What a program said, its errors and then its output, on one line.
fn said(output: &Output) -> String {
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

/// What a refusal of teta-wot's says: in the server's words for those an owner meets, then
/// Windows' own.
pub fn words(e: &ServiceError) -> String {
    worded(win32(e), &whole(e))
}

/// A refusal with Windows' error `code`, whose own words are `said`: the server's words for
/// those an owner meets, then `said`.
pub fn worded(code: Option<i32>, said: &str) -> String {
    let ours = match code {
        Some(ACCESS_DENIED) => {
            "it needs an administrator: run it from an elevated PowerShell".to_owned()
        }
        Some(EXISTS) => format!(
            "the service `{NAME}` is installed already: remove it first with `tetera-server \
             --uninstall`, or upgrade it with the release's install.ps1"
        ),
        Some(DOES_NOT_EXIST) => format!("the service `{NAME}` isn't installed"),
        Some(MARKED_FOR_DELETE) => format!(
            "the service `{NAME}` is being removed, and goes once its process has ended: \
             install it again then"
        ),
        _ => return said.to_owned(),
    };
    format!("{ours} ({said})")
}

/// `e` in its own words, with each of its sources'.
fn whole(e: &(dyn std::error::Error + 'static)) -> String {
    let mut words = e.to_string();
    let mut source = e.source();
    while let Some(cause) = source {
        let said = cause.to_string();
        if !words.contains(&said) {
            words.push_str(": ");
            words.push_str(&said);
        }
        source = cause.source();
    }
    words
}

/// Windows' error under `e`, if one of its sources is an I/O error that carries one.
pub fn win32(e: &(dyn std::error::Error + 'static)) -> Option<i32> {
    let mut at = Some(e);
    while let Some(e) = at {
        if let Some(io) = e.downcast_ref::<std::io::Error>() {
            return io.raw_os_error();
        }
        at = e.source();
    }
    None
}
