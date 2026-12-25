//! Each Python extension's environment (ADR-0030): made by uv from its package's `uv.lock`,
//! under the data root's `cache\python`, once, and used as it is from then on, with no network
//! and no uv.
//!
//! - **Its folder** is `<id>\<digest>`: the digest of its package's `pyproject.toml` and
//!   `uv.lock`, so that a package whose lock changes gets an environment of its own, and one
//!   made is never changed.
//! - **It is made** by `uv sync`, frozen to the lock, with no development groups and not the
//!   project itself, from the system's Python alone, its files copied rather than linked to
//!   uv's cache and compiled; with uv kept off the network when the settings say so.
//! - **A record** written last says it was made whole. One without it is made again, over what
//!   is there. Making is one process at a time for each extension, by a lock file.
//! - **Its interpreter** is the Python it was made from, `pyvenv.cfg`'s `home`, told the
//!   environment's launcher is what started it: [`Environment`].

use crate::Settings;
use crate::log::{self, Tail};
use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use tetera_core::digest::{Sha256, hex};
use tetera_core::{Cancel, Clock, Error, Result};
use tetera_shm::Job;

/// The record that an environment was made whole, written last.
pub(crate) const RECORD: &str = "tetera-environment.json";

/// The environment variable that names uv, where the settings don't.
pub(crate) const UV_VARIABLE: &str = "TETERA_UV";

/// An environment, made: what a worker runs in.
///
/// A virtual environment's `Scripts\python.exe` is a launcher, which starts the interpreter
/// as a child of its own. A worker is started as the interpreter instead, the Python the
/// environment was made from, with `__PYVENV_LAUNCHER__` naming the launcher: the
/// interpreter then takes the environment as its own, as it does when the launcher starts it,
/// and clears the variable for the programs it starts. So the process the host puts in the
/// worker's job straight after the spawn is the one that runs Python, and none can start
/// outside the job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Environment {
    /// Its folder.
    pub folder: PathBuf,
    /// The interpreter: `python.exe` in `pyvenv.cfg`'s `home`.
    pub python: PathBuf,
    /// Its launcher, `Scripts\python.exe`, which the interpreter is told started it.
    pub launcher: PathBuf,
}

impl Environment {
    /// The environment in `folder`, as its `pyvenv.cfg` says, if its interpreter and its
    /// launcher are there.
    pub(crate) fn of(folder: &Path) -> Result<Self> {
        let config = folder.join("pyvenv.cfg");
        let text = fs::read_to_string(&config)
            .map_err(|e| Error::not_found(format!("{} can't be read: {e}", config.display())))?;
        let home = text
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| key.trim() == "home")
            .map(|(_, value)| PathBuf::from(value.trim()))
            .ok_or_else(|| Error::internal(format!("{} names no `home`", config.display())))?;
        let environment = Self {
            folder: folder.to_path_buf(),
            python: home.join("python.exe"),
            launcher: folder.join("Scripts").join("python.exe"),
        };
        for path in [&environment.python, &environment.launcher] {
            if !path.is_file() {
                return Err(Error::not_found(format!(
                    "{} isn't there, which the environment in {} runs",
                    path.display(),
                    folder.display()
                )));
            }
        }
        Ok(environment)
    }
}

/// The environment of the extension `id`, from its package in `package`: the one made
/// already, or one made now under `environments`.
pub(crate) fn prepared(
    settings: &Settings,
    environments: &Path,
    clock: &Arc<dyn Clock>,
    id: &str,
    package: &Path,
) -> Result<Environment> {
    let read = |name: &str| {
        let path = package.join(name);
        fs::read(&path)
            .map_err(|e| Error::not_found(format!("{} can't be read: {e}", path.display())))
    };
    let (project, lock) = (read("pyproject.toml")?, read("uv.lock")?);
    let home = environments.join(id);
    let folder = home.join(digest(&project, &lock));
    if let Some(made) = made(&folder) {
        return Ok(made);
    }
    fs::create_dir_all(&home)
        .map_err(|e| Error::internal(format!("{} can't be made: {e}", home.display())))?;
    // One maker at a time: another process's, or another thread's.
    let locked = home.join("making.lock");
    let guard = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&locked)
        .and_then(|file| file.lock().map(|()| file))
        .map_err(|e| Error::internal(format!("{} can't be locked: {e}", locked.display())))?;
    if let Some(made) = made(&folder) {
        return Ok(made);
    }
    // What a maker left unfinished, or what can't run any more: made again, from nothing.
    if folder.exists() {
        fs::remove_dir_all(&folder).map_err(|e| {
            Error::internal(format!("{} can't be made again: {e}", folder.display()))
        })?;
    }
    let uv = uv(
        settings.uv.as_deref(),
        std::env::var_os(UV_VARIABLE),
        std::env::var_os("PATH"),
        std::env::var_os("USERPROFILE"),
        &|path| path.is_file(),
    )?;
    sync(&uv, settings, clock, id, package, &folder)?;
    let environment = Environment::of(&folder)
        .map_err(|e| Error::internal(format!("uv made it, but {}", e.message())))?;
    let record = serde_json::json!({
        "python": environment.python.display().to_string(),
        "lock": hex(&sha(&lock)),
    });
    let partial = folder.join(format!("{RECORD}.partial"));
    fs::write(&partial, record.to_string())
        .and_then(|()| fs::rename(&partial, folder.join(RECORD)))
        .map_err(|e| Error::internal(format!("its record can't be written: {e}")))?;
    drop(guard);
    tracing::info!(target: "tetera_ext_python", extension = %id, folder = %folder.display(), "its environment is made");
    Ok(environment)
}

/// The environment in `folder`, if it was made whole and its interpreter is still there.
fn made(folder: &Path) -> Option<Environment> {
    if !folder.join(RECORD).is_file() {
        return None;
    }
    Environment::of(folder).ok()
}

/// The name of an environment's folder: the first 16 hexadecimal digits of the SHA-256 of
/// what it is made from, its project and its lock.
pub(crate) fn digest(project: &[u8], lock: &[u8]) -> String {
    let mut sha = Sha256::new();
    for part in [b"tetera-ext-python environment 1".as_slice(), project, lock] {
        sha.update(&(part.len() as u64).to_le_bytes());
        sha.update(part);
    }
    hex(&sha.finish())[..16].to_owned()
}

/// The SHA-256 of `bytes`.
fn sha(bytes: &[u8]) -> [u8; 32] {
    let mut sha = Sha256::new();
    sha.update(bytes);
    sha.finish()
}

/// uv's arguments: frozen to the lock; neither the development groups nor the project
/// itself; no configuration but the project's; the system's Python alone, never one uv
/// fetches; the packages copied from uv's cache, so that the environment holds them whatever
/// becomes of the cache, and compiled, so that a worker starts without compiling them.
pub(crate) const SYNC: [&str; 14] = [
    "sync",
    "--frozen",
    "--no-dev",
    "--no-install-project",
    "--no-config",
    "--no-progress",
    "--color",
    "never",
    "--link-mode",
    "copy",
    "--compile-bytecode",
    "--python-preference",
    "only-system",
    "--no-python-downloads",
];

/// Makes the environment of the extension `id`, in `folder`, from its package in `package`,
/// with `uv`: in a job of its own, ended if it takes longer than the settings allow.
fn sync(
    uv: &Path,
    settings: &Settings,
    clock: &Arc<dyn Clock>,
    id: &str,
    package: &Path,
    folder: &Path,
) -> Result<()> {
    let mut command = Command::new(uv);
    command.args(SYNC);
    if settings.offline {
        command.arg("--offline");
    }
    command
        .current_dir(package)
        .env("UV_PROJECT_ENVIRONMENT", folder)
        .env_remove("VIRTUAL_ENV")
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let job = Job::new()?;
    let mut child = command
        .spawn()
        .map_err(|e| Error::internal(format!("uv can't be run, {}: {e}", uv.display())))?;
    if let Err(e) = job.assign(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    let tail: log::Shared = Arc::new(Mutex::new(Tail::default()));
    let mut logs = Vec::new();
    for from in [
        child
            .stdout
            .take()
            .map(|out| Box::new(out) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|err| Box::new(err) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        logs.push(log::follow(from, id.to_owned(), "uv", tail.clone()));
    }
    let done = Cancel::new();
    let ended = done.clone();
    let waiter = thread::Builder::new()
        .name("tetera-python-uv".to_owned())
        .spawn(move || {
            let status = child.wait();
            ended.cancel();
            status
        })
        .map_err(|e| Error::internal(format!("uv can't be waited for: {e}")))?;
    let deadline = clock.now().saturating_add(settings.environment);
    let late = clock.wait_until(deadline, &done).is_ok();
    // Ends uv if it is late, and whatever it left running in any case.
    drop(job);
    let status = waiter.join().expect("waiting for uv doesn't panic");
    for log in logs.into_iter().flatten() {
        let _ = log.join();
    }
    let said = log::text(&tail);
    let said = if said.is_empty() {
        String::new()
    } else {
        format!(". uv said:\n{said}")
    };
    if late {
        return Err(Error::timeout(format!(
            "making it took longer than {} s, and uv was stopped{said}",
            settings.environment.as_secs_f64()
        )));
    }
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(Error::internal(format!(
            "uv couldn't make it from {}, and ended with {}{said}",
            package.display(),
            code(status)
        ))),
        Err(e) => Err(Error::internal(format!("uv can't be waited for: {e}"))),
    }
}

/// How a process ended, in words.
pub(crate) fn code(status: std::process::ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("exit code {code}"),
        None => status.to_string(),
    }
}

/// uv: `given`, which the settings name; else `named`, `TETERA_UV`'s; else `uv.exe` in a
/// folder of `path`, the `PATH`; else in `home`'s `.local\bin`, where uv's installer puts it.
/// `is_file` says whether a path is a file.
pub(crate) fn uv(
    given: Option<&Path>,
    named: Option<OsString>,
    path: Option<OsString>,
    home: Option<OsString>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Result<PathBuf> {
    if let Some(given) = given {
        return if is_file(given) {
            Ok(given.to_path_buf())
        } else {
            Err(Error::not_found(format!(
                "`[python] uv` names {}, which isn't a file",
                given.display()
            )))
        };
    }
    if let Some(named) = named.filter(|named| !named.is_empty()) {
        let named = PathBuf::from(named);
        return if is_file(&named) {
            Ok(named)
        } else {
            Err(Error::not_found(format!(
                "{UV_VARIABLE} names {}, which isn't a file",
                named.display()
            )))
        };
    }
    let on_path = path
        .iter()
        .flat_map(std::env::split_paths)
        .map(|folder| folder.join("uv.exe"));
    let installed = home.map(|home| {
        PathBuf::from(home)
            .join(".local")
            .join("bin")
            .join("uv.exe")
    });
    on_path
        .chain(installed)
        .find(|candidate| is_file(candidate))
        .ok_or_else(|| {
            Error::not_found(
                "uv isn't on this machine: install it (https://docs.astral.sh/uv/), or name \
                 it in `[python] uv` or TETERA_UV",
            )
        })
}
