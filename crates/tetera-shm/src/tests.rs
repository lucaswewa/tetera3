//! The crate's tests. Those that need another process start this test binary again, as the
//! child its environment names ([`child`]), and talk to it through its standard input and
//! output.

use super::*;
use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::{Child, Command, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::Duration;
use tetera_core::ErrorKind;
use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    TerminateProcess, WaitForSingleObject,
};

mod across;
mod job;
mod mapping;
mod ring;

/// How long a test waits in real time for what it expects of another process before it fails:
/// a safety net, never a measure.
const NET: Duration = Duration::from_secs(30);

/// The variable that tells a run of this test binary which child it is, and with what.
const ROLE: &str = "TETERA_SHM_CHILD";

/// What a child says follows this, among libtest's own words, which may begin the same line:
/// with one thread, libtest writes `test tests::child ... ` before it runs the test.
const SAYS: &str = "tetera-shm child: ";

/// The kind of error `result` is, if it is one.
fn kind<T>(result: tetera_core::Result<T>) -> Option<ErrorKind> {
    result.err().map(|e| e.kind())
}

/// The message of the error `result` is: a panic if it isn't one.
fn message<T: std::fmt::Debug>(result: tetera_core::Result<T>) -> String {
    result.unwrap_err().message().to_owned()
}

/// This test binary as another process. In an ordinary run it does nothing; in a child, what
/// [`ROLE`] says, in words.
#[test]
fn child() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    let words: Vec<&str> = role.split(' ').collect();
    match words.as_slice() {
        ["invert", given, made, bytes] => across::invert(given, made, bytes.parse().unwrap()),
        ["hold", name, bytes] => across::hold(name, bytes.parse().unwrap()),
        ["closed"] => across::closed(),
        ["park"] => park(),
        ["host"] => job::host(),
        ["spawner"] => job::spawner(),
        ["end"] => {}
        _ => panic!("no child is called {role:?}"),
    }
}

/// Says `what` to the test that started this child.
fn say(what: &str) {
    let mut out = io::stdout().lock();
    writeln!(out, "{SAYS}{what}").unwrap();
    out.flush().unwrap();
}

/// Says its number, and waits until it is ended.
fn park() {
    say(&format!("parked {}", std::process::id()));
    wait_forever();
}

/// Waits until this process is ended, holding whatever its caller holds.
fn wait_forever() -> ! {
    loop {
        std::thread::park();
    }
}

/// What Windows says of the pages at `at`, in this process.
#[allow(unsafe_code)]
fn region_at(at: *const u8) -> windows_sys::Win32::System::Memory::MEMORY_BASIC_INFORMATION {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    let mut region = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: Windows only reads the address, and writes `region`, of the size given.
    let got = unsafe { VirtualQuery(at.cast(), &mut region, size_of_val(&region)) };
    assert_eq!(got, size_of_val(&region), "{}", io::Error::last_os_error());
    region
}

/// This test binary, to start as the child `role` names.
fn command(role: &str) -> Command {
    // libtest names a test by its path without the crate's name.
    let tests = module_path!().split_once("::").unwrap().1;
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([&format!("{tests}::child"), "--exact", "--nocapture"])
        .arg("--test-threads=1")
        .env(ROLE, role);
    command
}

/// The job that each child of this test binary is put in, with whatever the child starts, so
/// that none outlives the test binary however it ends: one that crashes, or a run that is
/// stopped, leaves no child waiting to be ended. Its handle closes as this process ends.
fn reaper() -> &'static Job {
    static REAPER: OnceLock<Job> = OnceLock::new();
    REAPER.get_or_init(|| Job::new().unwrap())
}

/// A child of this test binary. It is ended when this drops, if it hasn't ended, so that a test
/// that fails leaves no process behind.
struct Spawned {
    child: Child,
    said: mpsc::Receiver<String>,
}

impl Spawned {
    /// This test binary again, as the child `role` names, in the [`reaper`].
    fn start(role: &str) -> Self {
        let mut child = command(role)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        match reaper().assign(&child) {
            // One that has ended already leaves nothing to end.
            Err(e) if e.kind() != ErrorKind::NotFound => panic!("{e}"),
            _ => {}
        }
        let out = child.stdout.take().unwrap();
        let (send, said) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some((_, what)) = line.split_once(SAYS)
                    && send.send(what.to_owned()).is_err()
                {
                    break;
                }
            }
        });
        Self { child, said }
    }

    /// What it says next, which begins with `word`: the rest. A panic if it says something else
    /// first, or nothing within the net.
    fn said(&self, word: &str) -> String {
        let line = self
            .said
            .recv_timeout(NET)
            .unwrap_or_else(|e| panic!("the child said no {word:?}: {e}"));
        match line.strip_prefix(word) {
            Some(rest) => rest.trim().to_owned(),
            None => panic!("the child said {line:?}, not {word:?}"),
        }
    }

    /// Tells it to go on: a line on its standard input.
    fn tell(&mut self) {
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin).unwrap();
        stdin.flush().unwrap();
    }

    /// Ends it, and waits until it has.
    fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }

    /// Its exit code, once it ends within the net; none if it doesn't.
    fn ends(&mut self) -> Option<i32> {
        if !ends(self.child.as_raw_handle(), NET) {
            return None;
        }
        self.child.wait().unwrap().code()
    }

    /// Whether it is still running.
    fn runs(&self) -> bool {
        !ends(self.child.as_raw_handle(), Duration::ZERO)
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A process that a child started, opened by its number. It is ended when this drops, if it
/// hasn't ended.
struct Process(OwnedHandle);

impl Process {
    /// Process `pid`, opened to wait on, to ask about and to end.
    #[allow(unsafe_code)]
    fn open(pid: u32) -> Self {
        let rights = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
        // SAFETY: a process opened by its number, for a handle no child inherits.
        let handle = unsafe { OpenProcess(rights, 0, pid) };
        assert!(
            !handle.is_null(),
            "process {pid} can't be opened: {}",
            io::Error::last_os_error()
        );
        // SAFETY: the handle is open, and this test's alone: the `OwnedHandle` closes it once.
        Self(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    /// Whether it ends within `within`.
    fn ends(&self, within: Duration) -> bool {
        ends(self.0.as_raw_handle(), within)
    }

    /// Whether it is in `job`.
    #[allow(unsafe_code)]
    fn in_job(&self, job: &Job) -> bool {
        use windows_sys::Win32::System::JobObjects::IsProcessInJob;
        let mut holds = 0;
        // SAFETY: both handles are open during the call, and `holds` is the call's to write.
        let asked = unsafe { IsProcessInJob(self.0.as_raw_handle(), job.handle(), &mut holds) };
        assert_ne!(asked, 0, "{}", io::Error::last_os_error());
        holds != 0
    }
}

impl Drop for Process {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        if !self.ends(Duration::ZERO) {
            // SAFETY: the handle is open, with the right to end the process, which a child of
            // this test started.
            unsafe { TerminateProcess(self.0.as_raw_handle(), 1) };
            self.ends(NET);
        }
    }
}

/// Whether the process `handle` is open for ends within `within`, waited for on Windows' own
/// clock: a condition, never a measure.
#[allow(unsafe_code)]
fn ends(handle: HANDLE, within: Duration) -> bool {
    let ms = u32::try_from(within.as_millis()).expect("a wait within the net");
    // SAFETY: the handle is open during the call, a process's, with the right to wait on it.
    unsafe { WaitForSingleObject(handle, ms) == WAIT_OBJECT_0 }
}

#[test]
fn mappings_rings_regions_and_jobs_go_to_other_threads() {
    fn shared<T: Send + Sync>() {}
    shared::<Mapping>();
    shared::<Ring>();
    shared::<Region>();
    shared::<Job>();
}
