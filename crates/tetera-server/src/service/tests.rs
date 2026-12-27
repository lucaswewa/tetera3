//! The service's decisions, without the Service Control Manager: a stand-in for it starts
//! the service, or says it didn't start this process, and nothing is installed.

use super::install::{RESET_S, RESTARTS_MS, options, recovery, shown, win32, worded};
use super::*;
use clap::{CommandFactory, Parser};
use std::sync::atomic::{AtomicBool, Ordering};

/// A stand-in for the Service Control Manager: it answers as `answer` says, running the
/// service first, as Windows' would, if it is to start it; and it keeps whether it was asked.
struct StandIn {
    answer: Answer,
    asked: AtomicBool,
}

impl StandIn {
    fn new(answer: Answer) -> Self {
        Self {
            answer,
            asked: AtomicBool::new(false),
        }
    }
}

enum Answer {
    /// It didn't start this process.
    NotAService,
    /// It started the service, which it stops at once.
    Stopped,
    /// It refused, with Windows' error.
    Refused(i32),
}

impl Dispatcher for StandIn {
    fn dispatch(&self, serve: Serve) -> std::result::Result<(), ServiceError> {
        self.asked.store(true, Ordering::SeqCst);
        match self.answer {
            Answer::NotAService => Err(ServiceError::NotAService),
            Answer::Refused(code) => Err(ServiceError::Runtime(std::io::Error::from_raw_os_error(
                code,
            ))),
            Answer::Stopped => {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                // Asked to stop already, as the Service Control Manager's stop would ask.
                let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
                stop.send(()).unwrap();
                let stop: ServiceStop = Box::pin(async move {
                    let _ = stopped.await;
                });
                let arguments = vec![OsString::from("given by Start-Service")];
                // Its code is reported to the Service Control Manager: here, to no one.
                let _code = runtime.block_on(serve(arguments, stop));
                Ok(())
            }
        }
    }
}

/// A serve that records whether it ran, and gives `code` once it is asked to stop.
fn serving(
    ran: &Arc<AtomicBool>,
    code: u8,
) -> impl FnOnce(Cli, ServiceStop) -> Serving + Send + 'static {
    let ran = ran.clone();
    move |_cli, stop| {
        Box::pin(async move {
            stop.await;
            ran.store(true, Ordering::SeqCst);
            ExitCode::from(code)
        })
    }
}

fn cli(args: &[&str]) -> Cli {
    Cli::parse_from(std::iter::once("tetera-server").chain(args.iter().copied()))
}

#[test]
fn the_services_name_is_the_one_power_restarts_it_by() {
    assert_eq!(NAME, tetera_api_system::SERVICE);
    assert_eq!(NAME, "Tetera");
}

#[test]
fn the_command_line_takes_install_and_uninstall_each_alone() {
    Cli::command().debug_assert();
    let plain = cli(&["--port", "5004"]);
    assert_eq!(plain.service, Args::default());
    let install = cli(&[
        "--install",
        "--config",
        r"D:\lab\tetera.toml",
        "--port",
        "5003",
    ]);
    assert!(install.service.install && !install.service.uninstall);
    assert_eq!(install.port, Some(5003));
    let uninstall = cli(&["--uninstall"]);
    assert!(uninstall.service.uninstall && !uninstall.service.install);
    for refused in [
        &["--install", "--uninstall"][..],
        &["--install", "--emit-api", "-"],
        &["--uninstall", "--emit-api", "-"],
        &["--uninstall", "--config", "tetera.toml"],
        &["--uninstall", "--port", "5003"],
        &["--service"],
    ] {
        let args = std::iter::once("tetera-server").chain(refused.iter().copied());
        assert!(Cli::try_parse_from(args).is_err(), "{refused:?}");
    }
}

#[test]
fn a_start_the_service_control_manager_didnt_make_runs_in_the_console() {
    let ran = Arc::new(AtomicBool::new(false));
    let stand_in = StandIn::new(Answer::NotAService);
    let code = dispatched(&cli(&["--port", "5004"]), &stand_in, serving(&ran, 0));
    assert!(code.is_none(), "the console's start");
    assert!(!ran.load(Ordering::SeqCst), "nothing served as the service");
}

#[test]
fn this_test_wasnt_started_by_the_service_control_manager() {
    // Windows' own, asked once in this process: so the console's start, at once.
    let ran = Arc::new(AtomicBool::new(false));
    let code = dispatched(&cli(&[]), &Windows, serving(&ran, 0));
    assert!(code.is_none());
    assert!(!ran.load(Ordering::SeqCst));
}

#[test]
fn started_as_the_service_it_serves_until_stopped_and_exits_as_it_stopped() {
    for code in [0, 1, 2] {
        let ran = Arc::new(AtomicBool::new(false));
        let stand_in = StandIn::new(Answer::Stopped);
        let exit = dispatched(&cli(&[]), &stand_in, serving(&ran, code));
        assert!(ran.load(Ordering::SeqCst), "it served, and heard the stop");
        assert_eq!(exit, Some(ExitCode::from(code)));
    }
}

#[test]
fn a_service_control_manager_that_cant_be_asked_is_exit_code_1() {
    let ran = Arc::new(AtomicBool::new(false));
    let stand_in = StandIn::new(Answer::Refused(5));
    let exit = dispatched(&cli(&[]), &stand_in, serving(&ran, 0));
    assert_eq!(exit, Some(ExitCode::FAILURE));
    assert!(!ran.load(Ordering::SeqCst));
}

#[test]
fn emit_api_runs_in_the_console_without_asking() {
    let stand_in = StandIn::new(Answer::NotAService);
    assert!(run_with(&cli(&["--emit-api", "-"]), &stand_in).is_none());
    assert!(
        !stand_in.asked.load(Ordering::SeqCst),
        "it never serves, so it never asks"
    );
    // Any other start asks.
    assert!(run_with(&cli(&["--port", "5004"]), &stand_in).is_none());
    assert!(stand_in.asked.load(Ordering::SeqCst));
}

#[test]
fn it_is_registered_as_localsystem_started_with_windows_on_its_configuration() {
    let program = Path::new(r"C:\Program Files\Tetera\tetera-server.exe");
    let file = Path::new(r"C:\ProgramData\Tetera\tetera.toml");
    let registered = options(&cli(&["--install"]), program, file);
    assert_eq!(registered.name, "Tetera");
    assert_eq!(registered.display_name, "Tetera");
    assert!(
        registered.description.contains("port 5000"),
        "{}",
        registered.description
    );
    assert_eq!(registered.executable, program);
    assert_eq!(
        registered.arguments,
        [OsString::from("--config"), file.as_os_str().to_owned()],
        "a console's command line: the service reads the file it names"
    );
    assert!(registered.automatic, "started with Windows");
    let on = options(&cli(&["--install", "--port", "5003"]), program, file);
    let words: Vec<_> = (on.arguments.iter()).map(|a| a.to_string_lossy()).collect();
    assert_eq!(
        words,
        [
            "--config",
            r"C:\ProgramData\Tetera\tetera.toml",
            "--port",
            "5003"
        ]
    );
}

#[test]
fn the_configuration_it_reads_is_named_by_its_full_path() {
    assert_eq!(
        configuration_file(&cli(&["--install"])),
        Path::new(r"C:\ProgramData\Tetera\tetera.toml")
    );
    let named = configuration_file(&cli(&["--install", "--config", r"D:\lab\tetera.toml"]));
    assert_eq!(named, Path::new(r"D:\lab\tetera.toml"));
    let relative = configuration_file(&cli(&["--install", "--config", r"lab\tetera.toml"]));
    assert!(relative.is_absolute(), "{}", relative.display());
    assert!(
        relative.ends_with(r"lab\tetera.toml"),
        "{}",
        relative.display()
    );
    assert_eq!(
        refusal_folder(&cli(&["--config", r"D:\lab\tetera.toml"])),
        Some(PathBuf::from(r"D:\lab\logs")),
        "a refusal is said beside the file"
    );
}

#[test]
fn the_port_given_is_served_over_the_files_and_said_by_install() {
    let file = Config::from_toml("[server]\nport = 5002\n", Path::new(r"D:\lab")).unwrap();
    assert_eq!(given(&cli(&[]), file.clone()).server.port, 5002);
    let ported = given(&cli(&["--install", "--port", "5003"]), file.clone());
    assert_eq!(ported.server.port, 5003);
    // Nothing else changes.
    assert_eq!(ported.data, file.data);
}

#[test]
fn after_a_failure_the_service_control_manager_restarts_it() {
    assert_eq!(RESTARTS_MS, [5_000, 30_000, 60_000]);
    assert_eq!(RESET_S, 86_400);
    let [failure, flag] = recovery();
    let system = std::env::var_os("SystemRoot")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("System32");
    for command in [&failure, &flag] {
        assert_eq!(
            command.get_program(),
            system.join("sc.exe"),
            "by its full path"
        );
        assert_eq!(command.get_current_dir(), Some(system.as_path()));
    }
    assert_eq!(
        shown(&failure),
        format!(
            "{} failure Tetera reset= 86400 actions= restart/5000/restart/30000/restart/60000",
            system.join("sc.exe").display()
        )
    );
    assert_eq!(
        shown(&flag),
        format!("{} failureflag Tetera 1", system.join("sc.exe").display())
    );
}

#[test]
fn a_refusal_is_said_in_the_servers_words_then_in_windows() {
    let said = "Access is denied. (os error 5)";
    let denied = worded(Some(5), said);
    assert!(denied.contains("needs an administrator"), "{denied}");
    assert!(
        denied.ends_with("(Access is denied. (os error 5))"),
        "{denied}"
    );
    let exists = worded(Some(1073), "exists");
    assert!(exists.contains("installed already"), "{exists}");
    assert!(exists.contains("--uninstall"), "{exists}");
    assert!(worded(Some(1060), "gone").contains("isn't installed"));
    assert!(worded(Some(1072), "marked").contains("being removed"));
    assert_eq!(
        worded(Some(87), "The parameter is incorrect."),
        "The parameter is incorrect."
    );
    assert_eq!(worded(None, "no code"), "no code");
}

#[test]
fn windows_error_is_found_under_the_refusals_sources() {
    #[derive(Debug)]
    struct Outer(std::io::Error);
    impl std::fmt::Display for Outer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("IO error in winapi call")
        }
    }
    impl std::error::Error for Outer {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }
    let outer = Outer(std::io::Error::from_raw_os_error(1073));
    assert_eq!(win32(&outer), Some(1073));
    let refused = ServiceError::Runtime(std::io::Error::from_raw_os_error(5));
    assert_eq!(win32(&refused), Some(5));
    let said = super::install::words(&refused);
    assert!(said.contains("needs an administrator"), "{said}");
    assert!(said.contains("os error 5"), "{said}");
    assert_eq!(win32(&ServiceError::NotAService), None);
}

#[test]
fn the_service_runs_in_its_programs_folder() {
    let folder = program_folder().expect("this test's own folder");
    let program = std::env::current_exe().unwrap();
    assert_eq!(Some(folder.as_path()), program.parent());
}

#[test]
fn the_service_table_is_empty_and_refuses_what_it_doesnt_know() {
    let config = Config::from_toml("[service]\n", Path::new(r"D:\lab")).unwrap();
    assert_eq!(config.service, Settings::default());
    let refused = Config::from_toml("[service]\nname = 'Tetera'\n", Path::new(r"D:\lab"));
    assert!(refused.is_err());
}
