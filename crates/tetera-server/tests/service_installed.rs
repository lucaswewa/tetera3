//! The service, installed for real (P2.15, ADR-0031), with the release's own scripts, into a
//! program folder and a data root of this test's: it is installed to run as LocalSystem,
//! started with Windows and restarted after a failure; it serves, and knows it is the service;
//! Windows starts it again when it is killed; Power's restart, `Restart-Service -Name Tetera
//! -Force`, restarts it; Windows' stop ends it gracefully; and it is uninstalled, its data
//! root kept.
//!
//! It changes the PC, so it runs only when `TETERA_SERVICE` is `1`, from an elevated
//! PowerShell, with the owner's word (plan Q5), and refuses to run while a service `Tetera` is
//! installed, which is then the owner's. Without the variable it passes at once, doing
//! nothing. packaging/README.md runs it as
//!
//! ```text
//! $env:TETERA_SERVICE = '1'; cargo test -p tetera-server --test service_installed -- --nocapture
//! ```
//!
//! The service runs on the CPU alone, unless the test run asks for the GPU, with the host
//! unread and power a dry run, as every test server does. If it fails part way, it stops and
//! uninstalls what it installed.

mod common;

use common::{LIMIT, Scratch, gpu_asked, request};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;
use tetera_ext_api::core::{Cancel, Clock, SystemClock};

/// What asks for the test: `TETERA_SERVICE=1`.
const ASKED: &str = "TETERA_SERVICE";

/// The service's name, which Power restarts it by.
const NAME: &str = "Tetera";

/// How often a condition is looked at again.
const POLL: Duration = Duration::from_millis(250);

#[test]
fn installed_it_runs_as_localsystem_is_restarted_after_a_failure_and_stops_gracefully() {
    if std::env::var(ASKED).as_deref() != Ok("1") {
        eprintln!(
            "skipped: it installs the service {NAME}, so it runs only when {ASKED} is 1, from \
             an elevated PowerShell, with the owner's word"
        );
        return;
    }
    assert_eq!(
        sc(&["query", NAME]).status.code(),
        Some(1060),
        "a service {NAME} is installed already: it is the owner's, and this test would replace \
         it, so it runs only once that one is uninstalled"
    );
    assert_eq!(
        powershell_says(
            "([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)"
        ),
        "True",
        "it installs a service: run it from an elevated PowerShell"
    );

    let scratch = Scratch::new("service-installed");
    let release = release(&scratch);
    let program = scratch.0.join("program");
    let data = scratch.0.join("data");
    // Its own configuration, kept by install.ps1: on a port the system gave free, power a dry
    // run, the simulated instrument.
    let port = free_port();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("tetera.toml"),
        format!(
            "[server]\nport = {port}\n[data]\nroot = '{}'\n[power]\ndry_run = true\n\
             [devices]\nstage = \"sim-stage\"\ncamera = \"sim-camera\"\n",
            data.display()
        ),
    )
    .unwrap();
    let folders = [
        "-DataRoot".to_owned(),
        data.display().to_string(),
        "-ProgramFolder".to_owned(),
        program.display().to_string(),
    ];

    // Installed, not started, by the release's install.ps1.
    let guard = Installed;
    let install = script(
        &release.join("install.ps1"),
        &[&["-NoStart".to_owned()][..], &folders[..]].concat(),
    );
    let (out, err) = said(&install);
    assert!(
        install.status.success(),
        "install.ps1: {}\n{out}\n{err}",
        install.status
    );
    assert!(
        out.contains(&format!("Installed the service {NAME}, not started")),
        "{out}"
    );
    // The service's environment, as the tests' servers have it.
    let mut environment = vec!["TETERA_HOST_HEALTH=0"];
    if !gpu_asked() {
        environment.push("TETERA_FORCE_CPU=1");
    }
    let key = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{NAME}");
    let set = system(
        "reg.exe",
        &[
            "add",
            &key,
            "/v",
            "Environment",
            "/t",
            "REG_MULTI_SZ",
            "/d",
            &environment.join(r"\0"),
            "/f",
        ],
    );
    assert!(
        set.status.success(),
        "the service's environment: {:?}",
        said(&set)
    );

    // As it is installed: LocalSystem, with Windows, on its configuration, restarted after a
    // failure, an exit other than 0 being one.
    let (config, _) = said(&sc(&["qc", NAME]));
    let exe = program.join("tetera-server.exe");
    for what in [
        "AUTO_START".to_owned(),
        "LocalSystem".to_owned(),
        exe.display().to_string(),
        format!("--config {}", data.join("tetera.toml").display()),
    ] {
        assert!(config.contains(&what), "{what}: {config}");
    }
    let (failure, _) = said(&sc(&["qfailure", NAME]));
    for what in ["86400", "Delay = 5000", "Delay = 30000", "Delay = 60000"] {
        assert!(failure.contains(what), "{what}: {failure}");
    }
    let (flag, _) = said(&sc(&["qfailureflag", NAME]));
    assert!(flag.contains("TRUE"), "{flag}");

    // Started, it serves, and Power knows it is the service.
    assert!(sc(&["start", NAME]).status.success());
    let first = running(None);
    let address = answers(port);
    let answer = request(&address, "GET", "/api/v1/power/actions");
    let actions: serde_json::Value = serde_json::from_slice(&answer.body).unwrap();
    let restart = (actions["actions"].as_array().into_iter().flatten())
        .find(|action| action["action"] == "restart_service")
        .unwrap_or_else(|| panic!("{actions}"));
    assert!(
        restart["unavailable"].is_null(),
        "the service can restart itself: {restart}"
    );
    let log = read_log(&data);
    assert!(log.contains("started as the Windows service"), "{log}");
    assert!(
        log.contains(&data.join("tetera.toml").display().to_string()),
        "{log}"
    );

    // Killed, it is started again by Windows, 5 s on.
    let killed = system("taskkill.exe", &["/F", "/PID", &first.to_string()]);
    assert!(killed.status.success(), "{:?}", said(&killed));
    let second = running(Some(first));
    answers(port);

    // Power's restart.
    let restarted = powershell(&format!("Restart-Service -Name {NAME} -Force"));
    assert!(restarted.status.success(), "{:?}", said(&restarted));
    running(Some(second));
    answers(port);

    // Windows' stop ends it gracefully, as Ctrl+C does in a console.
    assert!(sc(&["stop", NAME]).status.success());
    let exit = until("the service stopped", || {
        let (state, _) = said(&sc(&["queryex", NAME]));
        (field(&state, "STATE").as_deref() == Some("1")).then(|| field(&state, "WIN32_EXIT_CODE"))
    });
    assert_eq!(exit.as_deref(), Some("0"), "a graceful stop exits with 0");
    let log = read_log(&data);
    let at = |what: &str| {
        log.find(what)
            .unwrap_or_else(|| panic!("the last start's log has no `{what}`: {log}"))
    };
    assert!(
        at("started as the Windows service") < at("serving"),
        "{log}"
    );
    assert!(
        at("serving") < at("the Service Control Manager asked the service to stop"),
        "{log}"
    );
    assert!(
        at("the Service Control Manager asked the service to stop") < at("shutting down"),
        "{log}"
    );
    assert!(
        at("shutting down") < at("the service stopped with exit code 0"),
        "{log}"
    );
    assert!(!log.contains("ERROR"), "{log}");

    // Uninstalled by uninstall.ps1, the data root kept.
    let uninstall = script(&release.join("uninstall.ps1"), &folders);
    let (out, err) = said(&uninstall);
    assert!(
        uninstall.status.success(),
        "uninstall.ps1: {}\n{out}\n{err}",
        uninstall.status
    );
    until("Windows let the service go", || {
        (sc(&["query", NAME]).status.code() == Some(1060)).then_some(())
    });
    drop(guard);
    assert!(!program.exists(), "the program folder is removed");
    assert!(
        data.join("tetera.toml").is_file(),
        "the configuration is kept"
    );
    assert!(
        data.join("logs").join("tetera-server.log").is_file(),
        "the log is kept"
    );
}

/// What uninstalls the service if the test fails part way, as it refused to start with one
/// installed.
struct Installed;

impl Drop for Installed {
    fn drop(&mut self) {
        if sc(&["query", NAME]).status.code() == Some(1060) {
            return;
        }
        eprintln!("uninstalling the service {NAME} this test installed");
        let _ = sc(&["stop", NAME]);
        let _ = sc(&["delete", NAME]);
    }
}

/// A release in `scratch`: this build's server, an app of one page, and the packaging's
/// scripts and configuration, as release.ps1 lays them out.
fn release(scratch: &Scratch) -> PathBuf {
    let packaging = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\packaging");
    let release = scratch.0.join("release");
    std::fs::create_dir_all(release.join(r"web\dist")).unwrap();
    std::fs::copy(
        env!("CARGO_BIN_EXE_tetera-server"),
        release.join("tetera-server.exe"),
    )
    .unwrap();
    std::fs::write(
        release.join(r"web\dist\index.html"),
        "<!doctype html><title>Tetera</title>",
    )
    .unwrap();
    for file in [
        "install.ps1",
        "uninstall.ps1",
        "steps.ps1",
        "tetera.toml",
        "README.md",
    ] {
        std::fs::copy(packaging.join(file), release.join(file)).unwrap();
    }
    release
}

/// A port the system gave free just now.
fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// The service's process, once it runs, other than `before`.
fn running(before: Option<u32>) -> u32 {
    until("the service ran", || {
        let (state, _) = said(&sc(&["queryex", NAME]));
        let pid: u32 = field(&state, "PID")?.parse().ok()?;
        (field(&state, "STATE").as_deref() == Some("4") && pid != 0 && Some(pid) != before)
            .then_some(pid)
    })
}

/// Its address, once it answers there.
fn answers(port: u16) -> String {
    let address = format!("127.0.0.1:{port}");
    until("the service answered", || {
        std::net::TcpStream::connect(&address).ok()?;
        let answer = request(&address, "GET", "/openapi.json");
        answer.status.ends_with("200 OK").then(|| address.clone())
    })
}

/// The service's log, in its data root.
fn read_log(data: &Path) -> String {
    std::fs::read_to_string(data.join(r"logs\tetera-server.log")).expect("its log")
}

/// The first word of the value `sc.exe` gives `name`, as `STATE : 4  RUNNING` gives `4`.
fn field(said: &str, name: &str) -> Option<String> {
    (said.lines())
        .map(str::trim)
        .find_map(|line| line.strip_prefix(name)?.trim_start().strip_prefix(':'))
        .and_then(|value| value.split_whitespace().next())
        .map(str::to_owned)
}

/// Waits for `ready` to give a value, looking again every [`POLL`], for up to [`LIMIT`].
fn until<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let clock = SystemClock::new();
    let start = clock.now();
    let cancel = Cancel::new();
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(
            clock.now().saturating_since(start) < LIMIT,
            "{what}: not within {LIMIT:?}"
        );
        let _ = clock.wait_for(POLL, &cancel);
    }
}

/// A program in Windows' System32, by its full path.
fn system(program: &str, args: &[&str]) -> Output {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    Command::new(Path::new(&root).join("System32").join(program))
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{program} runs: {e}"))
}

fn sc(args: &[&str]) -> Output {
    system("sc.exe", args)
}

/// Windows PowerShell 5.1 running `command`.
fn powershell(command: &str) -> Output {
    system(
        r"WindowsPowerShell\v1.0\powershell.exe",
        &["-NoProfile", "-NonInteractive", "-Command", command],
    )
}

/// What `command` prints, trimmed.
fn powershell_says(command: &str) -> String {
    said(&powershell(command)).0.trim().to_owned()
}

/// A script of the release's, run as its README runs it.
fn script(file: &Path, args: &[String]) -> Output {
    let file = file.display().to_string();
    let mut all = vec![
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        &file,
    ];
    all.extend(args.iter().map(String::as_str));
    system(r"WindowsPowerShell\v1.0\powershell.exe", &all)
}

/// What a run printed, and said on its standard error.
fn said(output: &Output) -> (String, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    (text(&output.stdout), text(&output.stderr))
}
