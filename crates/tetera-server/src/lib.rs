//! Tetera's server, L5 (plan §4.1, ADR-0015): the binary that serves the instrument over
//! HTTP, on this PC's loopback unless its configuration puts it on the lab's network
//! ([`network`], P2.21, plan Q4), in the console or as the Windows service ([`service`],
//! P2.15).
//!
//! It reads its configuration ([`config`]), with the command line's port over it; starts
//! logging to standard error and to a file in the data root ([`logging`]); assembles the
//! instrument from every crate's entry point ([`assembly`]); and serves each API crate's
//! Things through teta-wot under `/api/v1` (`tetera_api_core::API_PREFIX`), with their
//! OpenAPI document at `/openapi.json` and its pages at `/docs` and `/redoc`, which load
//! everything from the server; and the built app at `/` ([`web`]), on the same origin. It
//! serves until it is asked to stop, when it stops gracefully. Once it serves, it prints
//! `tetera-server: listening on http://<address>` on its standard output, so whoever asked
//! for port 0 can read where it is.
//!
//! With `--emit-api <FILE>` it writes the OpenAPI document instead, and exits without
//! serving: the app's types are made from it (`npm run gen` in `web/`). It assembles the
//! instrument on the CPU alone, whatever the machine has, as nothing in the document needs a
//! GPU.
//!
//! Exit codes: 0 when it stopped as asked; 1 when it failed; 2 when the command line or the
//! configuration won't do.

pub mod assembly;
pub mod config;
pub mod logging;
pub mod network;
pub mod service;
pub mod web;

use clap::Parser;
use config::{Config, Folders};
use network::Network;
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::task::Poll;
use tetera_api_system::ring::RING_CAPACITY;
use tetera_api_system::{Listening, Logs};
use tetera_compute::Compute;
use tetera_ext_api::core::{Clock, Error, Result, SystemClock};
use tokio::net::TcpListener;

/// The API's title in its OpenAPI document.
pub const API_TITLE: &str = "Tetera";

/// What `--emit-api` takes for standard output.
pub const STDOUT: &str = "-";

/// The command line.
#[derive(Debug, Clone, Default, Parser)]
#[command(
    name = "tetera-server",
    version,
    about = "Serves the Tetera instrument over HTTP."
)]
pub struct Cli {
    /// The configuration file; without one, C:\ProgramData\Tetera\tetera.toml if it is
    /// there, else the defaults.
    #[arg(short, long, value_name = "FILE")]
    pub config: Option<PathBuf>,
    /// The port to listen on, over the configuration's; 0 for one the system picks.
    #[arg(short, long)]
    pub port: Option<u16>,
    /// Writes the API's OpenAPI document to FILE, `-` for standard output, and exits
    /// without serving. The instrument is assembled as the configuration says, with a
    /// data root of its own, removed after.
    #[arg(long, value_name = "FILE")]
    pub emit_api: Option<PathBuf>,
    /// The Windows service's options (P2.15).
    #[command(flatten)]
    pub service: service::Args,
}

impl Cli {
    /// The configuration it asks for: the file's, with the port over it.
    pub fn config(&self) -> Result<Config> {
        let (mut config, _) = Config::find(self.config.as_deref())?;
        if let Some(port) = self.port {
            config.server.port = port;
        }
        Ok(config)
    }
}

/// Runs the server as `cli` asks, until it is asked to stop: its exit code. The service is
/// asked first ([`service::run`]), as installing it needs no configuration and the Service
/// Control Manager runs the server its own way; otherwise it runs in the console.
pub fn run(cli: &Cli) -> ExitCode {
    if let Some(code) = service::run(cli) {
        return code;
    }
    let config = match cli.config() {
        Ok(config) => config,
        Err(e) => {
            eprintln!("tetera-server: {e}");
            return ExitCode::from(2);
        }
    };
    if let Some(out) = &cli.emit_api {
        return emit_api(&config, out);
    }
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let folders = config.folders();
    let logs = match start_logging(&config, &folders, clock.clone()) {
        Ok(logs) => logs,
        Err(e) => {
            eprintln!("tetera-server: {e}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            tracing::error!(error = %e, "the runtime won't start");
            return ExitCode::FAILURE;
        }
    };
    let shutdown = teta_wot::server::shutdown_signal();
    stopped(runtime.block_on(listen(config, clock, logs, shutdown)))
}

/// The exit code for how the server stopped, which is logged: 0 when it stopped as asked; 1
/// on an error, which standard error is told too.
pub fn stopped(served: Result<()>) -> ExitCode {
    match served {
        Ok(()) => {
            tracing::info!("stopped");
            ExitCode::SUCCESS
        }
        Err(e) => {
            tracing::error!(error = %e, "the server stopped on an error");
            eprintln!("tetera-server: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Starts logging as `config` says, the file in `folders`' logs: the log, as the `logs`
/// Thing will read it. Once in a process: the console's start and the service's call it.
pub fn start_logging(
    config: &Config,
    folders: &Folders,
    clock: Arc<dyn Clock>,
) -> Result<Arc<Logs>> {
    let rust_log = std::env::var("RUST_LOG").ok();
    let directives = logging::directives(&config.log.filter, rust_log.as_deref());
    let (path, file) = if config.log.file {
        let (path, file) = logging::open_file(&folders.logs)?;
        (Some(path), Some(file))
    } else {
        (None, None)
    };
    // The ring's times are the clock's, as the file's are.
    let logs = Arc::new(Logs::keeping(path, clock.clone(), RING_CAPACITY));
    logging::init(&directives, clock, file, logs.layer())?;
    Ok(logs)
}

/// Listens where the configuration's `[network]` says, at its port, and serves the instrument
/// there until `shutdown` completes ([`serve`]): what [`run`] does on a runtime of its own,
/// and the service on the Service Control Manager's, with its stop (P2.15).
pub async fn listen(
    config: Config,
    clock: Arc<dyn Clock>,
    logs: Arc<Logs>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let network = Network::new(&config.network, &config.folders())?;
    let address = network.address(config.server.port);
    let listener = TcpListener::bind(address)
        .await
        .map_err(|e| Error::invalid_argument(format!("{address} can't be listened on: {e}")))?;
    serve(config, clock, logs, listener, shutdown).await
}

/// Serves the instrument `config` describes on `listener` until `shutdown` completes:
/// assembled, its Things served with the app beside them if it is built, and the listening
/// line printed; then stopped gracefully, the Things first, then the devices. Its host knows
/// where it listens, and `logs` names the Thing and the action of each record logged in an
/// action. Who may call it is as the configuration's `[network]` says ([`Network`]).
pub async fn serve(
    config: Config,
    clock: Arc<dyn Clock>,
    logs: Arc<Logs>,
    listener: TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let folders = config.folders();
    let local = listener
        .local_addr()
        .map_err(|e| Error::internal(format!("the listener has no address: {e}")))?;
    // The devices and files open off the runtime's threads.
    let assembled = tokio::task::spawn_blocking(move || {
        let network = Network::new(&config.network, &folders)?;
        // Bound already: the system Thing's port is known before the Things are built.
        let listening = Arc::new(Listening::on(local));
        let host = assembly::host(&config, &folders, clock, logs.clone(), listening)?;
        let app = web::find(&config.web.folder());
        let server = assembly::server(assembly::things(&host), app.clone(), &network)?;
        logs.attach(server.runtime().invocations());
        Ok::<_, Error>((host, server, app))
    });
    let (host, server, app) = assembled
        .await
        .map_err(|e| Error::internal(format!("the assembly failed: {e}")))??;
    let app = app.map_or_else(|| "none".to_owned(), |a| a.shown().display().to_string());
    tracing::info!(
        url = %format!("http://{local}"),
        app = %app,
        data = %host.data_root().display(),
        backend = %host.backend().name,
        things = server.runtime().things().count(),
        "serving"
    );
    // The signals' handlers are installed when `shutdown` is first polled: polled once
    // here, a stop asked for as soon as the listening line is read is heard.
    let mut shutdown = Box::pin(shutdown);
    let asked = std::future::poll_fn(|cx| Poll::Ready(shutdown.as_mut().poll(cx).is_ready())).await;
    if asked {
        tracing::info!("asked to stop before serving");
        return Ok(());
    }
    // Its port bound, its Things built, its signals heard: a connection made from now
    // waits to be answered.
    println!("tetera-server: listening on http://{local}");
    let served = server
        .serve_with(listener, shutdown)
        .await
        .map_err(|e| Error::internal(format!("the server failed: {e}")));
    // The Things have stopped: the devices close as the host goes.
    drop(host);
    served
}

/// Writes the OpenAPI document of the instrument `config` describes to `out`, `-` for
/// standard output: its exit code.
fn emit_api(config: &Config, out: &Path) -> ExitCode {
    // Only what goes wrong is logged, to standard error, unless RUST_LOG says otherwise.
    let rust_log = std::env::var("RUST_LOG").ok();
    let directives = logging::directives("warn", rust_log.as_deref());
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    if let Err(e) = logging::init(&directives, clock, None, None) {
        eprintln!("tetera-server: {e}");
        return ExitCode::FAILURE;
    }
    let written = openapi(config).and_then(|document| write(out, &document));
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tetera-server: the OpenAPI document: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `text` written to `out`, `-` for standard output, its folder made if it isn't there.
fn write(out: &Path, text: &str) -> Result<()> {
    let failed =
        |e: std::io::Error| Error::internal(format!("{} won't take it: {e}", out.display()));
    if out.as_os_str() == STDOUT {
        let mut stdout = std::io::stdout().lock();
        return (stdout.write_all(text.as_bytes()))
            .and_then(|()| stdout.flush())
            .map_err(failed);
    }
    if let Some(folder) = out.parent().filter(|f| !f.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    std::fs::write(out, text).map_err(failed)
}

/// The OpenAPI document `/openapi.json` serves for the instrument `config` describes, made
/// without serving, as pretty JSON. The instrument is assembled as for serving, but on the
/// CPU alone (`emit_compute`) and with a data root of its own in the temporary folder,
/// removed after: so the document is the same each time, and on every computer, and making
/// it never starts CUDA. The routes merged in beside the Things aren't in it.
pub fn openapi(config: &Config) -> Result<String> {
    let scratch =
        Scratch::new(std::env::temp_dir().join(format!("tetera-emit-api-{}", std::process::id())))?;
    let mut config = config.clone();
    config.data.root = scratch.0.clone();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::internal(format!("the runtime won't start: {e}")))?;
    let _entered = runtime.enter();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let logs = Arc::new(Logs::new(None));
    let listening = Arc::new(Listening::new());
    let host = assembly::host_with(
        &config,
        &config.folders(),
        clock,
        logs,
        listening,
        emit_compute,
    )?;
    let network = Network::new(&config.network, &config.folders())?;
    let server = assembly::server(assembly::things(&host), None, &network)?;
    let document = teta_wot::server::openapi(server.runtime(), &assembly::http_options());
    let text = serde_json::to_string_pretty(&document)
        .map_err(|e| Error::internal(format!("the document won't write: {e}")))?;
    drop(server);
    drop(host);
    Ok(text + "\n")
}

/// The compute backend the OpenAPI document is made on: the CPU alone, whatever the machine
/// has or `TETERA_FORCE_CPU` says, with no folder for kernels, as it compiles none.
fn emit_compute(_kernels: &Path) -> Result<Compute> {
    Compute::cpu_only()
}

/// A folder of its own, made empty, and removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new(path: PathBuf) -> Result<Self> {
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)
            .map_err(|e| Error::internal(format!("{} can't be made: {e}", path.display())))?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_is_made_on_the_cpu_alone_whatever_the_machine_has() {
        // Not `detect`'s CPU, which says whether TETERA_FORCE_CPU asked for it, nor CUDA.
        let compute = emit_compute(Path::new("kernels")).unwrap();
        assert_eq!(compute.kind(), tetera_compute::BackendKind::Cpu);
        assert_eq!(compute.why(), "the CPU, as asked for alone");
    }

    #[test]
    fn the_command_lines_port_is_read_over_the_configurations() {
        let cli = Cli::parse_from(["tetera-server", "--port", "5004"]);
        let named = Cli {
            config: Some(PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../configs/simulated.toml"
            ))),
            ..cli
        };
        let config = named.config().unwrap();
        assert_eq!(config.server.port, 5004);
        assert_eq!(config.devices.camera.as_deref(), Some("sim-camera"));
    }

    #[test]
    fn the_command_line_takes_its_three_options_and_the_services() {
        let cli = Cli::parse_from(["tetera-server", "-c", "lab.toml", "--emit-api", "-"]);
        assert_eq!(cli.config.as_deref(), Some(Path::new("lab.toml")));
        assert_eq!(cli.emit_api.as_deref(), Some(Path::new(STDOUT)));
        assert_eq!(cli.port, None);
        assert_eq!(cli.service, service::Args::default());
        assert!(Cli::try_parse_from(["tetera-server", "--port", "port"]).is_err());
        assert!(Cli::try_parse_from(["tetera-server", "--address", "0.0.0.0"]).is_err());
    }

    #[test]
    fn the_document_goes_where_it_is_asked_to() {
        let dir = std::env::temp_dir().join(format!("tetera-write-test-{}", std::process::id()));
        let out = dir.join("generated").join("openapi.json");
        write(&out, "{}\n").unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "{}\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
