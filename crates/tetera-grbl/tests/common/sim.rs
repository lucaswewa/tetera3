//! grblHAL's simulator, for the tests that run on it with `TETERA_GRBL_SIM=1`, ported from
//! P0.06's launcher: where the owner unpacks it, as the doctor looks; started on a port the
//! system picks, in a fresh folder of its own under the target folder; booted, its welcome
//! taken; and stopped by its process ID, confirmed by its port.

use super::until;
use std::fs;
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tetera_grbl::parse::{self, Line};

/// Where the owner unpacks the simulator, from the repository's root. Git ignores it.
pub const SIM: &str = r"spikes\grbl-probe\sim";

/// The variable that runs the tests on the simulator, set to 1.
pub const VARIABLE: &str = "TETERA_GRBL_SIM";

/// How long one try to connect may take: Windows tries a refused connection again itself,
/// for half a second or so, before it gives up.
const TRY: Duration = Duration::from_secs(3);

/// How long a read waits before the wait it is part of looks again.
const LOOK: Duration = Duration::from_millis(100);

/// Keeps the tests on the simulator to one at a time within a binary of tests, so each runs
/// on a machine no busier than the others make it.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Whether the tests on the simulator run: [`VARIABLE`] is 1. Says it skipped `what` if not.
pub fn wanted(what: &str) -> bool {
    let on = std::env::var(VARIABLE).as_deref() == Ok("1");
    if !on {
        eprintln!("skipped {what}: set {VARIABLE}=1 to run it on grblHAL's simulator");
    }
    on
}

/// The lock that keeps the tests on the simulator to one at a time.
pub fn one_at_a_time() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The folders the simulator may be in, as the doctor looks: `root`'s own, and from a
/// worktree under `.claude\worktrees`, the main checkout's.
pub fn folders(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.join(SIM)];
    let worktrees = root.parent().filter(|w| w.ends_with(".claude/worktrees"));
    if let Some(main) = worktrees.and_then(Path::parent).and_then(Path::parent) {
        dirs.push(main.join(SIM));
    }
    dirs
}

/// The repository's root: two folders above this crate's.
pub fn root() -> PathBuf {
    let krate = Path::new(env!("CARGO_MANIFEST_DIR"));
    krate.ancestors().nth(2).unwrap_or(krate).to_path_buf()
}

/// The simulator: the first `.exe` that isn't the validator, by name, in the first of
/// `dirs` that has one.
pub fn find(dirs: &[PathBuf]) -> Result<PathBuf, String> {
    for dir in dirs {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        let mut names: Vec<String> = entries
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.to_lowercase().ends_with(".exe"))
            .filter(|n| !n.to_lowercase().contains("validator"))
            .collect();
        names.sort();
        if let Some(name) = names.into_iter().next() {
            return Ok(dir.join(name));
        }
    }
    let looked: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
    Err(format!(
        "no simulator in {}: the owner builds it with grblHAL's Web Builder (driver \
         Simulator, board Windows) and unpacks it in {SIM}",
        looked.join(" or ")
    ))
}

/// A port the system picks, let go at once, for a test's simulator.
pub fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port the system picks");
    listener.local_addr().expect("its address").port()
}

/// `port` on loopback.
pub fn local(port: u16) -> SocketAddr {
    (Ipv4Addr::LOCALHOST, port).into()
}

/// A simulator on a port, in a folder of its own.
pub struct Sim {
    /// The port it listens on.
    pub port: u16,
    /// The folder it runs in, where it keeps its settings, in `EEPROM.DAT`, and where its
    /// output goes, as `output.txt`.
    pub dir: PathBuf,
    exe: PathBuf,
    /// Its time, as `-t` gives it: 10 runs ten times as fast.
    speed: u32,
    child: Option<Child>,
    /// Kept open: with `-p`, the simulator reads hardware events from its stdin.
    stdin: Option<ChildStdin>,
}

impl Sim {
    /// The simulator for `test`, at `speed` times its own time: started on a port the system
    /// picks, in a fresh folder of its own under the target folder, and booted.
    pub fn new(test: &str, speed: u32) -> Sim {
        let exe = find(&folders(&root())).unwrap_or_else(|why| panic!("{why}"));
        let port = free_port();
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("grbl-sim")
            .join(format!("{test}-{port}"));
        if dir.exists() {
            fs::remove_dir_all(&dir).expect("an old run's folder removed");
        }
        let mut sim = Sim {
            port,
            dir,
            exe,
            speed,
            child: None,
            stdin: None,
        };
        sim.start()
            .unwrap_or_else(|e| panic!("the simulator didn't start: {e}"));
        sim.booted();
        sim
    }

    /// Starts it, on its port and in its folder, with what it kept there. Its first client
    /// gets its welcome: [`Sim::booted`] takes it.
    pub fn start(&mut self) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let out = fs::File::create(self.dir.join("output.txt"))?;
        let mut args = vec!["-p".to_string(), self.port.to_string()];
        if self.speed != 1 {
            args.extend(["-t".to_string(), self.speed.to_string()]);
        }
        let mut child = Command::new(&self.exe)
            .args(&args)
            .current_dir(&self.dir)
            .stdin(Stdio::piped())
            .stdout(out.try_clone()?)
            .stderr(out)
            .spawn()?;
        self.stdin = child.stdin.take();
        self.child = Some(child);
        Ok(())
    }

    /// Waits until it has booted, as its first client, then lets go: its welcome, which
    /// only the first client gets, comes about a second after its start, after `error:7` in
    /// a fresh folder. The next client is served once this one has closed, without one.
    pub fn booted(&self) {
        let mut stream = until("the simulator listens", || {
            TcpStream::connect_timeout(&local(self.port), TRY).ok()
        });
        stream.set_read_timeout(Some(LOOK)).expect("a read timeout");
        let (mut got, mut buf) = (Vec::new(), [0u8; 1024]);
        let waiting = |e: &io::Error| {
            matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            )
        };
        let welcome = |l: &str| matches!(parse::line(l.trim_end(), 3), Ok(Line::Welcome(_)));
        until("the simulator's welcome", || {
            match stream.read(&mut buf) {
                Ok(0) => panic!(
                    "the simulator closed its connection before its welcome, having said {:?}",
                    String::from_utf8_lossy(&got)
                ),
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(e) if waiting(&e) => {}
                Err(e) => panic!("reading the simulator's welcome: {e}"),
            }
            String::from_utf8_lossy(&got)
                .lines()
                .any(welcome)
                .then_some(())
        });
    }

    /// Its process's ID, while it runs.
    pub fn id(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// Stops it by its process ID, and confirms by its port that it has ended: nothing takes
    /// a connection there.
    pub fn stop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
        }
        let _ = child.wait();
        self.stdin = None;
        until("its port let go", || {
            TcpStream::connect_timeout(&local(self.port), TRY)
                .is_err()
                .then_some(())
        });
    }
}

impl Drop for Sim {
    fn drop(&mut self) {
        self.stop();
    }
}
