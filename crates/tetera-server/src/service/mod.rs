//! The Windows service (P2.15, ADR-0031): the server installed as the service [`NAME`], run
//! as LocalSystem (plan Q5), started with Windows and restarted after a failure, and run by
//! the Service Control Manager, whose stop, and the PC's shutdown, end it gracefully.
//!
//! - **One program, two ways to run.** [`run`] asks the Service Control Manager first,
//!   through teta-wot's `run_as_service`: if it started this process, the server serves as
//!   the service ([`serve_until`]), through [`crate::listen`] as the console's does, with the
//!   service's stop for its shutdown; if it didn't, which teta-wot says at once, the server
//!   runs in the console as before. The service's command line is a console's:
//!   `tetera-server.exe --config C:\ProgramData\Tetera\tetera.toml`.
//! - **`--install` and `--uninstall`** register the service and remove it, and need an
//!   administrator ([`install`](self::install)). Neither, nor `--emit-api`, asks the Service
//!   Control Manager to run anything.
//! - **Under the service the server has no console:** it says what it does in its log, in
//!   the data root's `logs`, as the console's does; a configuration that won't do is said in
//!   `logs\tetera-server.log` beside the configuration's file. It runs in its program's
//!   folder, where the release puts the app ([`program_folder`]).
//! - **Never Ctrl-C's signals:** teta-wot's `shutdown_signal` hears a user logging off,
//!   which would stop the service whenever anyone did. The service stops on the Service
//!   Control Manager's stop and shutdown alone.
//!
//! The tests run this code without installing it: the decisions with a stand-in for the
//! Service Control Manager, and [`serve_until`] with a stop the test gives. Installing it
//! changes the machine, so only the test that needs `TETERA_SERVICE=1`, with the owner's
//! word, does (`tests/service_installed.rs`).

pub mod install;

#[cfg(test)]
mod tests;

use crate::Cli;
use crate::config::{Config, FILE_NAME, PROGRAM_DATA};
use serde::Deserialize;
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use teta_wot::server::service::{ServiceError, ServiceStop};
use tetera_ext_api::core::{Clock, Error, SystemClock};

/// The service's name in the Service Control Manager, as `sc.exe` and `Start-Service` know
/// it: `Tetera`, the name the `power` Thing restarts it by (`tetera_api_system::SERVICE`,
/// P2.16).
pub const NAME: &str = "Tetera";

/// Its name in Windows' Services.
pub const DISPLAY_NAME: &str = "Tetera";

/// What Windows' Services says of it.
pub const DESCRIPTION: &str = "Tetera's microscope server: the instrument and its app, \
     served over HTTP on port 5000 unless its configuration, \
     C:\\ProgramData\\Tetera\\tetera.toml, names another.";

/// How long the Service Control Manager is told a stop may take: teta-wot's grace for the
/// requests and invocations, 5 s, then the Things stopped and the devices closed. A hint,
/// for whoever waits: the Service Control Manager doesn't end a stop at it.
pub const STOP_HINT: Duration = Duration::from_secs(30);

/// The service's options on the server's command line. Each needs an administrator.
#[derive(Debug, Clone, Default, PartialEq, Eq, clap::Args)]
pub struct Args {
    /// Installs the server as the Windows service `Tetera`: run as LocalSystem, started with
    /// Windows, and restarted after a failure, on the configuration --config names
    /// (C:\ProgramData\Tetera\tetera.toml without one), which must read. It isn't started:
    /// `Start-Service Tetera` starts it. Needs an administrator.
    #[arg(long, conflicts_with_all = ["uninstall", "emit_api"])]
    pub install: bool,
    /// Stops the Windows service `Tetera`, if it runs, and removes it. Its data root is left
    /// as it is. Needs an administrator.
    #[arg(long, conflicts_with_all = ["install", "emit_api", "config", "port"])]
    pub uninstall: bool,
}

/// The configuration's `[service]` table: nothing yet. The service is as `--install`
/// registers it; what it serves is the rest of the configuration's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {}

/// Runs what `cli` asks of the service, if it asks for the service: installs or uninstalls
/// it; or, if the Service Control Manager started this process, serves as the service until
/// it is stopped. Its exit code then; none when the server is to run in the console, as a
/// start the Service Control Manager didn't make does, and `--emit-api`.
pub fn run(cli: &Cli) -> Option<ExitCode> {
    run_with(cli, &Windows)
}

/// [`run`], asking `dispatcher` whether the Service Control Manager started this process.
fn run_with(cli: &Cli, dispatcher: &dyn Dispatcher) -> Option<ExitCode> {
    if cli.service.install {
        return Some(install::install(cli));
    }
    if cli.service.uninstall {
        return Some(install::uninstall());
    }
    if cli.emit_api.is_some() {
        // It never serves, so it never asks.
        return None;
    }
    dispatched(cli, dispatcher, |cli, stop| {
        Box::pin(serve_until(cli, stop))
    })
}

/// What the service serves: the server `cli` describes until the stop completes, its exit
/// code.
type Serving = Pin<Box<dyn Future<Output = ExitCode>>>;

/// What the Service Control Manager's dispatcher is given to run: called with the
/// arguments the service was started with, and its stop.
type Serve = Box<dyn FnOnce(Vec<OsString>, ServiceStop) -> Serving + Send>;

/// The Service Control Manager, as the server meets it: Windows', through teta-wot
/// ([`Windows`]), or a test's stand-in.
trait Dispatcher {
    /// Runs `serve` as the service, if the Service Control Manager started this process:
    /// returns once the service has stopped; or at once with `ServiceError::NotAService` if
    /// it didn't.
    fn dispatch(&self, serve: Serve) -> std::result::Result<(), ServiceError>;
}

/// Windows' Service Control Manager, through teta-wot's `run_as_service`, which reports
/// the service starting, running, stopping and stopped, with its exit code.
struct Windows;

impl Dispatcher for Windows {
    fn dispatch(&self, serve: Serve) -> std::result::Result<(), ServiceError> {
        teta_wot::server::service::run_as_service(NAME, STOP_HINT, serve)
    }
}

/// [`run`]'s start, through `dispatcher`, serving with `serve`: the exit code `serve` gave
/// if the service ran; none if the Service Control Manager didn't start this process; 1 if
/// it couldn't be asked. The service's start arguments aren't read: its command line, which
/// `--install` registered, is the server's, and `Start-Service` gives none.
fn dispatched(
    cli: &Cli,
    dispatcher: &dyn Dispatcher,
    serve: impl FnOnce(Cli, ServiceStop) -> Serving + Send + 'static,
) -> Option<ExitCode> {
    let code = Arc::new(Mutex::new(None));
    let kept = code.clone();
    let cli = cli.clone();
    let served = dispatcher.dispatch(Box::new(move |_arguments, stop| {
        let serving = serve(cli, stop);
        Box::pin(async move {
            let exit = serving.await;
            *kept.lock().unwrap_or_else(PoisonError::into_inner) = Some(exit);
            exit
        })
    }));
    match served {
        Err(ServiceError::NotAService) => None,
        // Stopped: the code it stopped with, which the Service Control Manager was told.
        Ok(()) => Some(
            (code.lock().unwrap_or_else(PoisonError::into_inner).take())
                .unwrap_or(ExitCode::FAILURE),
        ),
        Err(e) => {
            let said = install::words(&e);
            tracing::error!(error = %said, "the service couldn't run");
            eprintln!("tetera-server: the service `{NAME}` couldn't run: {said}");
            Some(ExitCode::FAILURE)
        }
    }
}

/// What the service runs, on the Service Control Manager's runtime: in its program's folder
/// ([`program_folder`]), the configuration `cli` names read, logging started, and the
/// instrument served through [`crate::listen`] until `stop` completes, when it stops
/// gracefully, its Things first, then its devices. Its exit code, as the console's: 0 when
/// it stopped as asked, 1 when it failed, 2 when the configuration won't do. The service has
/// no console, so that is said in `logs\tetera-server.log` beside the configuration's file
/// ([`refused`]), and on standard error too.
pub async fn serve_until(cli: Cli, stop: impl Future<Output = ()> + Send + 'static) -> ExitCode {
    let folder = program_folder();
    let moved = folder
        .as_deref()
        .map(|folder| std::env::set_current_dir(folder).map(|()| folder.to_path_buf()));
    let (config, file) = match configuration(&cli) {
        Ok(found) => found,
        Err(e) => return refused(&cli, &e),
    };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let logs = match crate::start_logging(&config, &config.folders(), clock.clone()) {
        Ok(logs) => logs,
        Err(e) => {
            eprintln!("tetera-server: {e}");
            return ExitCode::FAILURE;
        }
    };
    let file = file.map_or_else(
        || "none, so the defaults".to_owned(),
        |f| f.display().to_string(),
    );
    tracing::info!(service = NAME, config = %file, "started as the Windows service");
    match moved {
        Some(Ok(folder)) => {
            tracing::info!(folder = %folder.display(), "runs in its program's folder")
        }
        Some(Err(e)) => tracing::warn!(error = %e, "can't run in its program's folder"),
        None => tracing::warn!("its program's folder is unknown"),
    }
    crate::stopped(crate::listen(config, clock, logs, stop).await)
}

/// The configuration `cli` asks for, with the file it came from, as [`Cli::config`] reads
/// it: the file's, with the port over it.
fn configuration(cli: &Cli) -> tetera_ext_api::core::Result<(Config, Option<PathBuf>)> {
    let (config, file) = Config::find(cli.config.as_deref())?;
    Ok((given(cli, config), file))
}

/// `config` with what `cli` gives over it, as the server serves it: its `--port`, if any.
fn given(cli: &Cli, mut config: Config) -> Config {
    if let Some(port) = cli.port {
        config.server.port = port;
    }
    config
}

/// The folder the service runs in: its program's, so that `[web] root`'s default, `web\dist`
/// in the folder the server runs in (ADR-0015), is the app the release puts beside it. The
/// Service Control Manager starts a service in `C:\Windows\System32`.
pub fn program_folder() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    program.parent().map(Path::to_path_buf)
}

/// The configuration's file `cli` names: the one given, or `C:\ProgramData\Tetera\tetera.toml`.
pub fn configuration_file(cli: &Cli) -> PathBuf {
    match &cli.config {
        Some(path) => std::path::absolute(path).unwrap_or_else(|_| path.clone()),
        None => Path::new(PROGRAM_DATA).join(FILE_NAME),
    }
}

/// Where the service says why its configuration won't do, as it has no console: the logs
/// beside the configuration's file, the data root's in the release's layout.
pub fn refusal_folder(cli: &Cli) -> Option<PathBuf> {
    let file = configuration_file(cli);
    file.parent().map(|folder| folder.join("logs"))
}

/// A configuration that won't do, under the service: said on standard error, which no one
/// reads there, and in `logs\tetera-server.log` beside its file, as the server's own log
/// would be in the release's layout; exit code 2, which the Service Control Manager is told.
fn refused(cli: &Cli, e: &Error) -> ExitCode {
    eprintln!("tetera-server: {e}");
    let logged = refusal_folder(cli).and_then(|folder| {
        let (_, file) = crate::logging::open_file(&folder).ok()?;
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        crate::logging::init("info", clock, Some(file), None).ok()
    });
    if logged.is_some() {
        tracing::error!(
            service = NAME,
            error = %e,
            "the configuration won't do, so the service stops"
        );
    }
    ExitCode::from(2)
}
