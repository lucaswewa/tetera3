//! The service's code, run without installing it (P2.15, ADR-0031). Started from a console,
//! the server runs there as before, as the Service Control Manager didn't start it. What the
//! Service Control Manager would run, `service::serve_until`, serves until the stop it is
//! given completes, here when the test closes its standard input, and then ends gracefully
//! through `listen`.
//!
//! `serve_until` starts logging, which a process does once, and moves the process into its
//! program's folder: so each test that runs it does so in a process of its own, this test's
//! binary run again with the test's name alone. The run is on the CPU alone, unless the test
//! run asks for the GPU, with the host unread and power as a dry run, as every test server
//! is (P2.16); one that runs past its limit is killed, and fails.

mod common;

use common::{LIMIT, Run, Scratch, on_the_cpu, request};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitCode, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use tetera_ext_api::core::{Cancel, Clock, SystemClock};
use tetera_server::Cli;
use tetera_server::service::{self, serve_until};

/// What tells this test's binary, run again, that it is the run with a configuration, and
/// which.
const CHILD: &str = "TETERA_SERVICE_TEST_CONFIG";

/// What leaves the host unread, as every test server does (P2.16).
const HOST_HEALTH: &str = "TETERA_HOST_HEALTH";

/// The listening line's start (ADR-0015).
const LISTENING: &str = "tetera-server: listening on http://";

/// A test server's configuration: on a port the system picks, power a dry run, logging at
/// info whatever RUST_LOG says, as the records are read back.
const TEST_SERVER: &str = "[server]\nport = 0\n[power]\ndry_run = true\n";

#[test]
fn started_from_a_console_the_server_runs_there_as_before() {
    let scratch = Scratch::new("service-console");
    let config = scratch.config(TEST_SERVER);
    let mut command = Run::server(&["--config", config.to_str().unwrap()]);
    command.env(HOST_HEALTH, "0").env_remove("RUST_LOG");
    let mut server = Run::spawn(command);
    let address = server.address().expect("it serves in the console");
    let answer = request(&address, "GET", "/openapi.json");
    assert!(answer.status.ends_with("200 OK"), "{}", answer.status);
    // Power knows it isn't the service: restarting it is unavailable, and says so.
    let answer = request(&address, "GET", "/api/v1/power/actions");
    let actions: serde_json::Value = serde_json::from_slice(&answer.body).unwrap();
    let restart = restart_service(&actions);
    let why = restart["unavailable"].as_str().unwrap_or_default();
    assert!(why.contains("runs in a console"), "{restart}");
    let said = server.kill();
    assert!(said.contains("serving"), "{said}");
    assert!(
        !said.contains("started as the Windows service"),
        "the console's start says nothing of the service: {said}"
    );
}

#[test]
fn the_services_stop_ends_the_server_gracefully_through_listen() {
    if let Some(config) = std::env::var_os(CHILD) {
        return serves_until_stdin_closes(Path::new(&config));
    }
    let scratch = Scratch::new("service-stop");
    let config = scratch.config(&format!(
        "{TEST_SERVER}[devices]\nstage = \"sim-stage\"\ncamera = \"sim-camera\"\n"
    ));
    let mut run = AsTheService::start(
        "the_services_stop_ends_the_server_gracefully_through_listen",
        &config,
    );
    let address = run.address();
    let answer = request(&address, "GET", "/openapi.json");
    assert!(answer.status.ends_with("200 OK"), "{}", answer.status);
    let answer = request(&address, "GET", "/api/v1/camera/");
    assert!(
        answer.status.ends_with("200 OK"),
        "its camera: {}",
        answer.status
    );
    // Not started by the Service Control Manager, it isn't the installed service, which is
    // what power asks.
    let answer = request(&address, "GET", "/api/v1/power/actions");
    let actions: serde_json::Value = serde_json::from_slice(&answer.body).unwrap();
    assert!(
        restart_service(&actions)["unavailable"].is_string(),
        "{actions}"
    );
    // The stop, as the Service Control Manager's would come.
    let (status, out, said) = run.stop();
    assert!(
        status.success() && out.contains("test result: ok. 1 passed"),
        "the run as the service: {status}\n{out}\n{said}"
    );
    let log = std::fs::read_to_string(
        scratch
            .0
            .join("data")
            .join("logs")
            .join("tetera-server.log"),
    )
    .expect("its log, in its data root");
    let at = |what: &str| {
        log.find(what)
            .unwrap_or_else(|| panic!("its log has no `{what}`: {log}"))
    };
    let started = at("started as the Windows service");
    assert!(
        log[started..].contains(&format!("{}", config.display())),
        "{log}"
    );
    assert!(started < at("serving"), "{log}");
    assert!(at("serving") < at("shutting down"), "{log}");
    assert!(at("shutting down") < log.rfind("stopped").unwrap(), "{log}");
    assert!(!log.contains("ERROR"), "a graceful stop: {log}");
    // Nothing listens there any more.
    assert!(std::net::TcpStream::connect(&address).is_err(), "{address}");
}

#[test]
fn under_the_service_a_configuration_that_wont_do_is_said_beside_it() {
    if let Some(config) = std::env::var_os(CHILD) {
        return refuses(Path::new(&config));
    }
    let scratch = Scratch::new("service-refused");
    let config = scratch.config("[server]\nprot = 5000\n");
    let run = AsTheService::start(
        "under_the_service_a_configuration_that_wont_do_is_said_beside_it",
        &config,
    );
    let (status, out, said) = run.stop();
    assert!(
        status.success() && out.contains("test result: ok. 1 passed"),
        "the run as the service: {status}\n{out}\n{said}"
    );
    assert!(said.contains("prot"), "standard error has it too: {said}");
    // No console: so in the logs beside its file, the data root's in the release.
    let log = std::fs::read_to_string(scratch.0.join("logs").join("tetera-server.log"))
        .expect("a log beside the configuration");
    assert!(
        log.contains("the configuration won't do, so the service stops"),
        "{log}"
    );
    assert!(log.contains("prot"), "{log}");
    assert!(log.contains(&config.display().to_string()), "{log}");
    assert!(log.contains("ERROR"), "{log}");
    assert!(!scratch.0.join("data").exists(), "it read no data root");
}

#[test]
fn help_lists_the_services_options() {
    let (status, out, _) = Run::start(&["--help"]).finish();
    assert!(status.success());
    let out = String::from_utf8_lossy(&out);
    for option in ["--install", "--uninstall", "LocalSystem", "administrator"] {
        assert!(out.contains(option), "{option}: {out}");
    }
}

/// The run as the service, in this test's binary run again: `serve_until` on the
/// configuration `config`, on a runtime of its own as teta-wot's dispatcher gives it, until
/// this process's standard input closes, which is its stop. It stopped as asked.
fn serves_until_stdin_closes(config: &Path) {
    let (closed, stop) = tokio::sync::oneshot::channel::<()>();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        let _ = closed.send(());
    });
    let code = as_the_service(config, async move {
        let _ = stop.await;
    });
    assert_eq!(code, ExitCode::SUCCESS);
    // It ran in its program's folder, where the release puts the app beside it, and not in
    // the folder it was started in, as Windows starts a service in its own.
    let program = std::env::current_exe().unwrap();
    assert_eq!(
        std::env::current_dir().unwrap().as_path(),
        program.parent().unwrap()
    );
}

/// The run as the service on a configuration that won't do: it stops at once, with 2.
fn refuses(config: &Path) {
    let code = as_the_service(config, std::future::pending());
    assert_eq!(code, ExitCode::from(2));
}

/// `serve_until` on `config`, with `stop`, on a runtime of its own.
fn as_the_service(
    config: &Path,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> ExitCode {
    let cli = Cli {
        config: Some(config.to_path_buf()),
        ..Cli::default()
    };
    assert_eq!(cli.service, service::Args::default());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(serve_until(cli, stop))
}

/// The `restart_service` action, in power's `actions`.
fn restart_service(actions: &serde_json::Value) -> &serde_json::Value {
    (actions["actions"].as_array().into_iter().flatten())
        .find(|action| action["action"] == "restart_service")
        .unwrap_or_else(|| panic!("no restart_service: {actions}"))
}

/// This test's binary, run again as the test `name` alone with the configuration `config`,
/// as [`serves_until_stdin_closes`] runs it: its standard input held open until
/// [`AsTheService::stop`], which is the service's stop; its standard output read as it
/// comes, and killed if it runs past [`LIMIT`] on the system's clock.
struct AsTheService {
    child: Arc<Mutex<Child>>,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    seen: Vec<String>,
    stderr: Option<JoinHandle<String>>,
    cancel: Cancel,
    watchdog: Option<JoinHandle<bool>>,
}

impl AsTheService {
    fn start(name: &str, config: &Path) -> Self {
        let mut command = Command::new(std::env::current_exe().expect("this test's binary"));
        command
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env(CHILD, config)
            .env(HOST_HEALTH, "0")
            .env_remove("RUST_LOG");
        on_the_cpu(&mut command);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("this test's binary starts again");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("its standard output");
        let (send, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let mut pipe = child.stderr.take().expect("its standard error");
        let stderr = std::thread::spawn(move || {
            let mut said = String::new();
            let _ = pipe.read_to_string(&mut said);
            said
        });
        let child = Arc::new(Mutex::new(child));
        let cancel = Cancel::new();
        let watchdog = {
            let (child, cancel) = (child.clone(), cancel.clone());
            std::thread::spawn(move || {
                let ran_on = SystemClock::new().wait_for(LIMIT, &cancel).is_ok();
                if ran_on {
                    let _ = child.lock().unwrap().kill();
                }
                ran_on
            })
        };
        Self {
            child,
            stdin,
            lines,
            seen: Vec::new(),
            stderr: Some(stderr),
            cancel,
            watchdog: Some(watchdog),
        }
    }

    /// Where it listens, from its listening line, which comes after libtest's `test <name> ... `
    /// on the same line; it fails the test if the run ended first.
    fn address(&mut self) -> String {
        while let Ok(line) = self.lines.recv() {
            let address =
                (line.split_once(LISTENING)).map(|(_, address)| address.trim().to_owned());
            self.seen.push(line);
            if let Some(address) = address {
                return address;
            }
        }
        let (status, out, said) = self.ended();
        panic!("the run as the service ended before it served: {status}\n{out}\n{said}");
    }

    /// Closes its standard input, the service's stop, and waits for it to end: how it
    /// ended, what it printed, and what it said on its standard error.
    fn stop(mut self) -> (ExitStatus, String, String) {
        drop(self.stdin.take());
        self.ended()
    }

    fn ended(&mut self) -> (ExitStatus, String, String) {
        drop(self.stdin.take());
        while let Ok(line) = self.lines.recv() {
            self.seen.push(line);
        }
        let said = (self.stderr.take())
            .map(|reader| reader.join().expect("its standard error"))
            .unwrap_or_default();
        let status = self.child.lock().unwrap().wait().expect("it ends");
        self.cancel.cancel();
        let ran_on = (self.watchdog.take()).is_some_and(|w| w.join().expect("the watchdog"));
        assert!(
            !ran_on,
            "the run as the service ran past {LIMIT:?}, and was killed: {said}"
        );
        (status, self.seen.join("\n"), said)
    }
}

impl Drop for AsTheService {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.cancel.cancel();
    }
}
