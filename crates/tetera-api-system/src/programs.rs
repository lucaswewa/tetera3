//! Windows' own programs, which this crate asks what Rust can't read without unsafe code,
//! and which act for the power actions (ADR-0032): `fsutil`, PowerShell's CIM, `nvidia-smi`
//! and `sc`, which only read; and `shutdown` and PowerShell's `Restart-Service`, which act.
//!
//! - **Each runs by its full path,** from Windows' system folder, and in it, as P1.18 runs
//!   `reg`: Windows leaves a killed server's children running, and a running process keeps
//!   the folder it runs in from being removed. Its input is empty, it has no window, and it
//!   has a time to end in, past which it is stopped.
//! - **[`Programs`] runs them,** through a [`Runner`]: Windows' own, [`WindowsPrograms`], or a
//!   test's fake, [`FakePrograms`], which records each command and answers as the test says.
//!   A host that has `Programs` among its services runs those; otherwise Windows'.
//! - **A server that mustn't act,** `[power] dry_run`, has programs that refuse every
//!   command that acts, whatever asks ([`Programs::without_acting`]): a second guard behind
//!   the dry run itself.

use std::fmt;
use std::io::Read;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tetera_core::{Error, Result};

/// No console window for the program, when the server has none.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// A process group of its own, so that a console's Ctrl+C doesn't reach a program left
/// running.
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// PowerShell, within Windows' system folder.
pub(crate) const POWERSHELL: &str = r"WindowsPowerShell\v1.0\powershell.exe";

/// Windows' system folder, `%SystemRoot%\System32`: `C:\Windows\System32` if `SystemRoot`
/// isn't set.
pub fn system_folder() -> PathBuf {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    root.join("System32")
}

/// A program and its arguments, run from a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The program, by its full path.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// The folder it runs in.
    pub dir: PathBuf,
}

impl Command {
    /// Windows' program `name`, a path within its system folder such as `shutdown.exe`, with
    /// `args`, run from the system folder.
    pub fn system(name: &str, args: &[&str]) -> Self {
        let system = system_folder();
        Self::at(system.join(name), args)
    }

    /// `program`, by its full path, with `args`, run from Windows' system folder.
    pub fn at(program: impl Into<PathBuf>, args: &[&str]) -> Self {
        Self {
            program: program.into(),
            args: args.iter().map(|&arg| arg.to_owned()).collect(),
            dir: system_folder(),
        }
    }

    /// Its program's file name: `shutdown.exe`.
    pub fn name(&self) -> String {
        let name = self.program.file_name().unwrap_or(self.program.as_os_str());
        name.to_string_lossy().into_owned()
    }
}

impl fmt::Display for Command {
    /// As Windows takes it: an argument with a space, a tab or a quote in double quotes, a
    /// quote in it escaped, as `CommandLineToArgvW` reads it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&quoted(&self.program.to_string_lossy()))?;
        for arg in &self.args {
            write!(f, " {}", quoted(arg))?;
        }
        Ok(())
    }
}

/// `arg` as Windows reads it from a command line: as it is, unless it is empty or has a
/// space, a tab or a quote; then in quotes, each quote escaped by a backslash, and the
/// backslashes before a quote, or before the closing one, doubled.
fn quoted(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// What a program printed, and how it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Printed {
    /// Its exit code: none if it didn't give one.
    pub code: Option<i32>,
    /// What it printed, its lines ended by `\n`, and trimmed.
    pub out: String,
    /// What it printed as errors, as `out`.
    pub err: String,
}

impl Printed {
    /// A program that printed `out`, and ended well.
    pub fn ok(out: impl Into<String>) -> Self {
        Self {
            code: Some(0),
            out: out.into(),
            err: String::new(),
        }
    }

    /// A program that ended with `code`, having printed `err` as an error.
    pub fn failed(code: i32, err: impl Into<String>) -> Self {
        Self {
            code: Some(code),
            out: String::new(),
            err: err.into(),
        }
    }

    /// Whether it ended well: with the code 0.
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// What it printed, if it ended well; otherwise how it ended, and what it said, as
    /// [`ErrorKind::Hardware`](tetera_core::ErrorKind), as `command`'s failure.
    pub fn checked(self, command: &Command) -> Result<String> {
        if self.success() {
            return Ok(self.out);
        }
        let code = self.code.map_or_else(
            || "no exit code".to_owned(),
            |code| format!("exit code {code}"),
        );
        let said = [self.err.as_str(), self.out.as_str()]
            .into_iter()
            .find(|said| !said.is_empty())
            .unwrap_or("it said nothing");
        Err(Error::hardware(format!(
            "`{command}` failed, {code}: {said}"
        )))
    }
}

/// What runs Windows' programs: [`WindowsPrograms`], or a test's [`FakePrograms`].
pub trait Runner: Send + Sync + fmt::Debug {
    /// Runs `command` to its end, within `within`: what it printed, and how it ended. An
    /// error if it won't start, or doesn't end in time, when it is stopped.
    fn run(&self, command: &Command, within: Duration) -> Result<Printed>;

    /// Starts `command`, and leaves it running apart from the server, which it may outlive:
    /// its process's ID. An error if it won't start.
    fn start(&self, command: &Command) -> Result<u32>;
}

/// The programs this crate runs: the host's readings, and the power actions. Windows' own,
/// unless the host has others among its services, as a test's are.
#[derive(Debug, Clone)]
pub struct Programs {
    run: Arc<dyn Runner>,
    /// Whether a command that acts may run: not on a dry-run server.
    acts: bool,
}

impl Programs {
    /// The programs `run` runs, and that may act.
    pub fn new(run: Arc<dyn Runner>) -> Self {
        Self { run, acts: true }
    }

    /// Windows' own.
    pub fn windows() -> Self {
        Self::new(Arc::new(WindowsPrograms))
    }

    /// The same, refusing every command that acts: a dry-run server's.
    pub fn without_acting(mut self) -> Self {
        self.acts = false;
        self
    }

    /// Whether a command that acts may run.
    pub fn acts(&self) -> bool {
        self.acts
    }

    /// Runs `command`, which only reads, to its end, within `within`.
    pub fn read(&self, command: &Command, within: Duration) -> Result<Printed> {
        self.run.run(command, within)
    }

    /// Runs `command`, which acts, to its end, within `within`: refused, as
    /// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind), on a dry-run server.
    pub fn act(&self, command: &Command, within: Duration) -> Result<Printed> {
        self.may_act(command)?;
        self.run.run(command, within)
    }

    /// Starts `command`, which acts, and leaves it running: its process's ID. Refused on a
    /// dry-run server, as [`Programs::act`] is.
    pub fn start(&self, command: &Command) -> Result<u32> {
        self.may_act(command)?;
        self.run.start(command)
    }

    fn may_act(&self, command: &Command) -> Result<()> {
        if self.acts {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "this server makes every power action a dry run, `[power] dry_run`, so `{command}` \
             wasn't run"
        )))
    }
}

/// Windows' own programs, run as processes.
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowsPrograms;

/// `command` as a process to start, from its folder, with no input and no window, and its
/// output as `output` says.
fn process(command: &Command, output: fn() -> Stdio, flags: u32) -> std::process::Command {
    let mut process = std::process::Command::new(&command.program);
    process
        .args(&command.args)
        .current_dir(&command.dir)
        .stdin(Stdio::null())
        .stdout(output())
        .stderr(output());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(CREATE_NO_WINDOW | flags);
    }
    #[cfg(not(windows))]
    let _ = flags;
    process
}

/// Text a program printed: its line ends `\n`, and trimmed.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .replace("\r\n", "\n")
        .trim()
        .to_owned()
}

/// What `from` gives until it ends.
fn read_all(mut from: impl Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    let _ = from.read_to_end(&mut bytes);
    bytes
}

impl Runner for WindowsPrograms {
    fn run(&self, command: &Command, within: Duration) -> Result<Printed> {
        let mut child = process(command, Stdio::piped, 0)
            .spawn()
            .map_err(|e| Error::hardware(format!("`{command}` won't start: {e}")))?;
        let (out, err) = (child.stdout.take(), child.stderr.take());
        let (sent, came) = std::sync::mpsc::channel();
        // Both outputs read to their ends, at once, so that neither fills while the other is
        // read; they end once the program does.
        let reading = std::thread::Builder::new()
            .name("program output".into())
            .spawn(move || {
                let errors = err.map(|err| std::thread::spawn(move || read_all(err)));
                let printed = out.map(read_all).unwrap_or_default();
                let errors = errors.and_then(|e| e.join().ok()).unwrap_or_default();
                let _ = sent.send((printed, errors));
            });
        if let Err(e) = reading {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::internal(format!(
                "`{command}`'s output can't be read: {e}"
            )));
        }
        match came.recv_timeout(within) {
            Ok((out, err)) => {
                let status = (child.wait()).map_err(|e| {
                    Error::hardware(format!("`{command}` can't be waited for: {e}"))
                })?;
                Ok(Printed {
                    code: status.code(),
                    out: text(&out),
                    err: text(&err),
                })
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(Error::timeout(format!(
                    "`{command}` didn't end within {} s, and was stopped",
                    within.as_secs_f64()
                )))
            }
        }
    }

    #[allow(
        clippy::zombie_processes,
        reason = "left running on purpose, apart from the server; Windows has no zombies"
    )]
    fn start(&self, command: &Command) -> Result<u32> {
        #[cfg(windows)]
        let flags = CREATE_NEW_PROCESS_GROUP;
        #[cfg(not(windows))]
        let flags = 0;
        let child = process(command, Stdio::null, flags)
            .spawn()
            .map_err(|e| Error::hardware(format!("`{command}` won't start: {e}")))?;
        // Dropped, not waited for: on Windows the process runs on, the server or not.
        Ok(child.id())
    }
}

/// How a [`FakePrograms`] answers a command.
#[derive(Debug, Clone)]
enum Answer {
    /// As it printed.
    Printed(Printed),
    /// It won't start, for why.
    Refused(String),
}

/// What a [`FakePrograms`] was told, and has run.
#[derive(Debug, Default)]
struct Fake {
    /// The answers, each for the commands whose line has its text in it: the latest given
    /// first.
    answers: Vec<(String, Answer)>,
    /// Each command run, as its line.
    ran: Vec<String>,
    /// Each command started, as its line.
    started: Vec<String>,
}

/// Windows' programs, faked for a test: each command recorded, and none run. Each is
/// answered as the test said for a text in its line, the latest said first, and otherwise
/// as a program that printed nothing and ended well. A command started is given a process ID
/// of its own.
///
/// ```
/// use std::time::Duration;
/// use tetera_api_system::{Command, FakePrograms, Printed, Runner};
///
/// let fake = FakePrograms::new();
/// fake.answer("fsutil.exe", Printed::failed(1, "no such volume"));
/// let command = Command::system("fsutil.exe", &["volume", "diskfree", r"Q:\"]);
/// let printed = fake.run(&command, Duration::from_secs(1))?;
/// assert_eq!(printed.err, "no such volume");
/// assert_eq!(fake.ran(), [command.to_string()]);
/// # Ok::<(), tetera_core::Error>(())
/// ```
#[derive(Debug, Default)]
pub struct FakePrograms {
    fake: Mutex<Fake>,
}

impl FakePrograms {
    /// Programs that print nothing, and end well.
    pub fn new() -> Self {
        Self::default()
    }

    fn fake(&self) -> MutexGuard<'_, Fake> {
        // What a panic left is still what was told: each change is one push.
        self.fake.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers each command whose line has `text` in it as having printed `printed`, in
    /// place of what was said for it before.
    pub fn answer(&self, text: &str, printed: Printed) {
        self.fake()
            .answers
            .insert(0, (text.to_owned(), Answer::Printed(printed)));
    }

    /// Each command whose line has `text` in it won't start, for `why`.
    pub fn refuse(&self, text: &str, why: &str) {
        let answer = Answer::Refused(why.to_owned());
        self.fake().answers.insert(0, (text.to_owned(), answer));
    }

    /// Each command it has run to its end, as its line, in order.
    pub fn ran(&self) -> Vec<String> {
        self.fake().ran.clone()
    }

    /// Each command it has started and left running, as its line, in order.
    pub fn started(&self) -> Vec<String> {
        self.fake().started.clone()
    }

    /// The lines of each command run or started whose line has `text` in it, in order:
    /// the runs, then the starts.
    pub fn with(&self, text: &str) -> Vec<String> {
        let fake = self.fake();
        (fake.ran.iter().chain(&fake.started))
            .filter(|line| line.contains(text))
            .cloned()
            .collect()
    }

    /// How `line` is answered.
    fn answer_for(fake: &Fake, line: &str) -> Answer {
        (fake.answers.iter())
            .find(|(text, _)| line.contains(text.as_str()))
            .map_or_else(
                || Answer::Printed(Printed::ok("")),
                |(_, answer)| answer.clone(),
            )
    }
}

impl Runner for FakePrograms {
    fn run(&self, command: &Command, _within: Duration) -> Result<Printed> {
        let line = command.to_string();
        let mut fake = self.fake();
        fake.ran.push(line.clone());
        match Self::answer_for(&fake, &line) {
            Answer::Printed(printed) => Ok(printed),
            Answer::Refused(why) => Err(Error::hardware(format!("`{line}` won't start: {why}"))),
        }
    }

    fn start(&self, command: &Command) -> Result<u32> {
        let line = command.to_string();
        let mut fake = self.fake();
        if let Answer::Refused(why) = Self::answer_for(&fake, &line) {
            return Err(Error::hardware(format!("`{line}` won't start: {why}")));
        }
        fake.started.push(line);
        let started = u32::try_from(fake.started.len()).unwrap_or(u32::MAX);
        Ok(40_000_u32.saturating_add(started))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use tetera_core::ErrorKind;

    #[test]
    fn a_command_runs_by_its_full_path_from_the_system_folder() {
        let command = Command::system("shutdown.exe", &["/a"]);
        assert_eq!(command.program, system_folder().join("shutdown.exe"));
        assert_eq!(command.dir, system_folder());
        assert_eq!(command.name(), "shutdown.exe");
        let Some(root) = std::env::var_os("SystemRoot") else {
            assert_eq!(system_folder(), Path::new(r"C:\Windows\System32"));
            return;
        };
        assert_eq!(system_folder(), PathBuf::from(root).join("System32"));
    }

    #[test]
    fn a_command_is_shown_as_windows_takes_it() {
        let command = Command {
            program: PathBuf::from(r"C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe"),
            args: vec![
                "plain".into(),
                "two words".into(),
                String::new(),
                r#"say "hi""#.into(),
                r"C:\a folder\".into(),
                r#"\"q"#.into(),
            ],
            dir: system_folder(),
        };
        assert_eq!(
            command.to_string(),
            r#""C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe" plain "two words" "" "say \"hi\"" "C:\a folder\\" "\\\"q""#
        );
        let shutdown = Command::at(
            r"C:\Windows\System32\shutdown.exe",
            &["/r", "/c", "Tetera: the PC restarts"],
        );
        assert_eq!(
            shutdown.to_string(),
            r#"C:\Windows\System32\shutdown.exe /r /c "Tetera: the PC restarts""#
        );
    }

    #[test]
    fn what_a_program_printed_is_its_output_if_it_ended_well_and_its_failure_if_not() {
        let command = Command::system("sc.exe", &["queryex", "Tetera"]);
        assert_eq!(Printed::ok("said").checked(&command).unwrap(), "said");
        let e = Printed::failed(1060, "no such service")
            .checked(&command)
            .unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Hardware);
        assert!(
            e.to_string().contains("exit code 1060: no such service"),
            "{e}"
        );
        let silent = Printed {
            code: None,
            ..Printed::default()
        };
        let e = silent.checked(&command).unwrap_err();
        assert!(
            e.to_string().contains("no exit code: it said nothing"),
            "{e}"
        );
        let out = Printed {
            code: Some(5),
            out: "on stdout".into(),
            err: String::new(),
        };
        assert!(
            out.checked(&command)
                .unwrap_err()
                .to_string()
                .contains("on stdout")
        );
    }

    #[test]
    fn programs_that_mustnt_act_refuse_every_command_that_acts_and_still_read() {
        // Broken on purpose: `may_act` that let every command by failed this.
        let fake = Arc::new(FakePrograms::new());
        let programs = Programs::new(fake.clone()).without_acting();
        assert!(!programs.acts());
        let shutdown = Command::system("shutdown.exe", &["/s", "/t", "5"]);
        let e = programs.act(&shutdown, Duration::from_secs(1)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert!(e.to_string().contains("`[power] dry_run`"), "{e}");
        let e = programs.start(&shutdown).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert!(
            fake.ran().is_empty() && fake.started().is_empty(),
            "nothing ran"
        );
        let query = Command::system("sc.exe", &["queryex", "Tetera"]);
        programs.read(&query, Duration::from_secs(1)).unwrap();
        assert_eq!(fake.ran(), [query.to_string()], "a reading still runs");
        let acting = Programs::new(fake.clone());
        assert!(acting.acts());
        acting.act(&shutdown, Duration::from_secs(1)).unwrap();
        assert_eq!(fake.with("shutdown.exe"), [shutdown.to_string()]);
    }

    #[test]
    fn the_fake_answers_by_the_latest_text_said_and_starts_with_ids_of_its_own() {
        let fake = FakePrograms::new();
        let fsutil = Command::system("fsutil.exe", &["volume", "diskfree", r"C:\"]);
        let within = Duration::from_secs(1);
        assert_eq!(
            fake.run(&fsutil, within).unwrap(),
            Printed::ok(""),
            "nothing said"
        );
        fake.answer("fsutil", Printed::ok("first"));
        fake.answer("diskfree", Printed::ok("second"));
        assert_eq!(
            fake.run(&fsutil, within).unwrap().out,
            "second",
            "the latest first"
        );
        fake.refuse("fsutil.exe", "it was removed");
        let e = fake.run(&fsutil, within).unwrap_err();
        assert!(e.to_string().contains("won't start: it was removed"), "{e}");
        assert_eq!(fake.ran().len(), 3, "each recorded");

        let restart = Command::system("restart.exe", &[]);
        let (one, two) = (fake.start(&restart).unwrap(), fake.start(&restart).unwrap());
        assert_ne!(one, two);
        assert_eq!(fake.started(), [restart.to_string(), restart.to_string()]);
        fake.refuse("restart.exe", "no");
        assert!(fake.start(&restart).is_err());
        assert_eq!(fake.started().len(), 2, "a start refused isn't recorded");
        assert_eq!(fake.with("restart.exe").len(), 2);
    }

    /// `cmd.exe /d /c <line>`: a program every Windows has, which reads and acts on nothing
    /// here but its own output.
    fn cmd(line: &str) -> Command {
        Command::system("cmd.exe", &["/d", "/c", line])
    }

    #[cfg(windows)]
    #[test]
    fn windows_programs_run_and_say_how_they_ended() {
        let programs = WindowsPrograms;
        let within = Duration::from_secs(60);
        let printed = programs.run(&cmd("echo one& echo two"), within).unwrap();
        assert_eq!(printed, Printed::ok("one\ntwo"), "its lines ended by \\n");
        let printed = programs.run(&cmd("cd"), within).unwrap();
        let system = system_folder().display().to_string();
        assert!(
            printed.out.eq_ignore_ascii_case(&system),
            "run in the system folder, {system}, whatever its case: {}",
            printed.out
        );
        let printed = programs
            .run(&cmd("echo it broke 1>&2& exit 3"), within)
            .unwrap();
        assert_eq!((printed.code, printed.err.as_str()), (Some(3), "it broke"));
        let missing = Command::at(r"C:\nonexistent\nothing.exe", &[]);
        let e = programs.run(&missing, within).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Hardware);
        assert!(e.to_string().contains("won't start"), "{e}");
        assert!(programs.start(&missing).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_program_that_doesnt_end_in_time_is_stopped() {
        // PowerShell, told to sleep for ten minutes, is stopped well before: it touches nothing.
        let powershell = Command::system(
            POWERSHELL,
            &[
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Seconds 600",
            ],
        );
        let e = WindowsPrograms
            .run(&powershell, Duration::from_millis(200))
            .unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Timeout, "{e}");
        assert!(e.to_string().contains("was stopped"), "{e}");
    }
}
