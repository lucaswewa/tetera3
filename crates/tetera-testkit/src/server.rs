//! A server started for a test, and how to start one.

use crate::config::{self, Configuration};
use crate::output::{Listening, Output};
use crate::root::{self, DataRoot};
use crate::{binary, is_on};
use std::ffi::OsString;
use std::fmt;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_client::{API_PREFIX, Client};
use tetera_core::{Clock, Error, MonoTime, Result, SystemClock};

/// How long a server may take to start, by default, before the start fails: a net, wide as
/// a debug build on a busy machine is slow.
pub const START_NET: Duration = Duration::from_secs(120);

/// What every test server's configuration ends with: each power action a dry run, so that no
/// test can restart a service or power the machine off (P2.16).
const POWER: &str =
    "\n# No test restarts the service or powers the PC off (P2.16).\n[power]\ndry_run = true\n";

/// What a seed may fail with: anything `?` takes.
type SeedError = Box<dyn std::error::Error + Send + Sync>;

/// What fills a data root before its server starts.
type Seed = Box<dyn FnOnce(&DataRoot) -> std::result::Result<(), SeedError> + Send>;

/// How a server is run, kept to run it again.
#[derive(Debug, Clone)]
struct Launch {
    name: String,
    binary: Option<PathBuf>,
    /// Variables set, or removed, over the kit's own.
    env: Vec<(OsString, Option<OsString>)>,
    /// Arguments given after the kit's.
    args: Vec<OsString>,
    net: Duration,
}

/// How to start a server: none of the devices, unless asked for; the log at `info`, in the
/// data root's `logs` too; no app; the host unread, and every power action a dry run; the
/// workspace's own binary.
pub struct Builder {
    launch: Launch,
    configuration: Configuration,
    seeds: Vec<Seed>,
}

impl fmt::Debug for Builder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Builder")
            .field("launch", &self.launch)
            .field("configuration", &self.configuration)
            .field("seeds", &self.seeds.len())
            .finish()
    }
}

impl Builder {
    fn new() -> Self {
        Self {
            launch: Launch {
                name: "server".to_owned(),
                binary: None,
                env: Vec::new(),
                args: Vec::new(),
                net: START_NET,
            },
            configuration: Configuration::default(),
            seeds: Vec::new(),
        }
    }

    /// Names the server, in its folder's name and in what is said of it: `server` unless
    /// named.
    pub fn named(mut self, name: &str) -> Self {
        self.launch.name = name.to_owned();
        self
    }

    /// The simulated instrument, as `configs\simulated.toml` has it: the simulated stage,
    /// and the simulated camera, which images through it.
    pub fn simulated(self) -> Self {
        self.stage("sim-stage").camera("sim-camera")
    }

    /// The stage of the provider of kind `kind`, as `sim-stage`.
    pub fn stage(mut self, kind: &str) -> Self {
        self.configuration.stage = Some(kind.to_owned());
        self
    }

    /// The objective of the provider of kind `kind`.
    pub fn objective(mut self, kind: &str) -> Self {
        self.configuration.objective = Some(kind.to_owned());
        self
    }

    /// The illumination of the provider of kind `kind`.
    pub fn illumination(mut self, kind: &str) -> Self {
        self.configuration.illumination = Some(kind.to_owned());
        self
    }

    /// The camera of the provider of kind `kind`, as `sim-camera`.
    pub fn camera(mut self, kind: &str) -> Self {
        self.configuration.camera = Some(kind.to_owned());
        self
    }

    /// Which records the server logs, as `RUST_LOG` says it: `info` unless given. The kit
    /// removes `RUST_LOG` from the server's environment, so that this holds; set it with
    /// [`env`](Self::env) to have it over this.
    pub fn log_filter(mut self, filter: &str) -> Self {
        self.configuration.log_filter = filter.to_owned();
        self
    }

    /// Whether the server logs to `logs\tetera-server.log` in its data root too: yes, unless
    /// told not to.
    pub fn log_file(mut self, on: bool) -> Self {
        self.configuration.log_file = on;
        self
    }

    /// Serves the built app in `folder`, which holds its `index.html`. Without it, the
    /// server serves the API alone.
    pub fn app(mut self, folder: impl Into<PathBuf>) -> Self {
        self.configuration.app = Some(folder.into());
        self
    }

    /// Sets the variable `name` to `value` in the server's environment, over the kit's own.
    pub fn env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.launch.env.push((name.into(), Some(value.into())));
        self
    }

    /// Removes the variable `name` from the server's environment.
    pub fn env_remove(mut self, name: impl Into<OsString>) -> Self {
        self.launch.env.push((name.into(), None));
        self
    }

    /// Runs the binary at `path` instead of the workspace's own ([`binary::find`]).
    pub fn binary(mut self, path: impl Into<PathBuf>) -> Self {
        self.launch.binary = Some(path.into());
        self
    }

    /// Gives the server the argument `arg` after the kit's own, `--config` and `--port`.
    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.launch.args.push(arg.into());
        self
    }

    /// Has `seed` fill the data root before the server starts: a fixture. Seeds run in the
    /// order given, the data root made, and empty, before the first.
    pub fn seed(
        mut self,
        seed: impl FnOnce(&DataRoot) -> std::result::Result<(), SeedError> + Send + 'static,
    ) -> Self {
        self.seeds.push(Box::new(seed));
        self
    }

    /// Copies the folder `fixture`, and all it holds, into the data root before the server
    /// starts.
    pub fn seed_from(self, fixture: impl Into<PathBuf>) -> Self {
        let fixture = fixture.into();
        self.seed(move |root| root.copy_from(&fixture).map_err(Into::into))
    }

    /// How long the server may take to start before the start fails, if not [`START_NET`].
    pub fn net(mut self, net: Duration) -> Self {
        self.launch.net = net;
        self
    }

    /// Starts the server, and waits until it answers: until it has said where it listens,
    /// and answered `GET /api/v1/things/` with a 200. If it stops first, or the net passes,
    /// the error says what it said last; one that refused its configuration is
    /// `invalid_argument`.
    pub fn start(self) -> Result<Server> {
        let Builder {
            launch,
            configuration,
            seeds,
        } = self;
        let folder = scratch(&launch.name)?;
        let root = DataRoot::new(folder.join(config::DATA));
        let config_file = folder.join("tetera.toml");
        let prepared = (|| {
            std::fs::create_dir_all(root.path())
                .map_err(|e| root::failed("made", root.path(), &e))?;
            for seed in seeds {
                let seeded = seed(&root);
                seeded
                    .map_err(|e| Error::internal(format!("a seed of the data root failed: {e}")))?;
            }
            let toml = configuration.to_toml() + POWER;
            std::fs::write(&config_file, toml)
                .map_err(|e| root::failed("written", &config_file, &e))
        })();
        let started = prepared.and_then(|()| Running::start(&launch, &folder, &config_file));
        match started {
            Ok(running) => Ok(Server {
                output: running.output.clone(),
                running: Some(running),
                launch,
                folder,
                root,
                config_file,
                keep: false,
            }),
            Err(e) => {
                remove(&folder);
                Err(e)
            }
        }
    }

    /// [`start`](Self::start), on a thread of its own, so as not to hold up the async
    /// runtime.
    pub async fn start_async(self) -> Result<Server> {
        let started = tokio::task::spawn_blocking(move || self.start()).await;
        started.map_err(|e| Error::internal(format!("the server's start failed: {e}")))?
    }
}

/// A server, running in a folder of its own, with its own port, data root and configuration.
/// Dropped, it is killed and its folder removed, unless the test is failing, when the folder
/// is kept and what the server said last is printed.
#[derive(Debug)]
pub struct Server {
    running: Option<Running>,
    output: Output,
    launch: Launch,
    folder: PathBuf,
    root: DataRoot,
    config_file: PathBuf,
    keep: bool,
}

impl Server {
    /// How to start a server.
    pub fn builder() -> Builder {
        Builder::new()
    }

    /// A server of the simulated instrument, started ([`Builder::simulated`]).
    pub fn simulated() -> Result<Self> {
        Self::builder().simulated().start()
    }

    /// Where it listens: on 127.0.0.1, at a port the system picked.
    pub fn address(&self) -> SocketAddr {
        (self.running.as_ref()).map_or(SocketAddr::from(([127, 0, 0, 1], 0)), |r| r.address)
    }

    /// Its port.
    pub fn port(&self) -> u16 {
        self.address().port()
    }

    /// Its origin: `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://{}", self.address())
    }

    /// A client of it.
    pub fn client(&self) -> Client {
        Client::at(self.address())
    }

    /// Its data root.
    pub fn data_root(&self) -> &DataRoot {
        &self.root
    }

    /// Its configuration's file.
    pub fn config_file(&self) -> &Path {
        &self.config_file
    }

    /// Its folder, which holds its configuration and its data root.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Its process's ID, while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(|r| r.child.id())
    }

    /// What it has said last, on its standard output and error: each stream's lines in its
    /// order, and the two streams' interleaved as they were read, which needn't be the order
    /// the server wrote them in.
    pub fn said(&self) -> String {
        self.output.text()
    }

    /// Waits until it says a line that holds `what`, or has said one: the line. If it stops,
    /// or `net` passes, first, the error says what it said last.
    pub fn wait_said(&self, what: &str, net: Duration) -> Result<String> {
        let clock = SystemClock::new();
        let deadline = clock.now().saturating_add(net);
        let line = self.output.wait_line(&clock, deadline, what);
        line.ok_or_else(|| {
            let last = self.output.last(20);
            Error::timeout(format!(
                "`{what}` wasn't said within {net:?}; it said, last:\n{last}"
            ))
        })
    }

    /// Whether it is running.
    pub fn is_running(&mut self) -> bool {
        (self.running.as_mut()).is_some_and(|r| matches!(r.child.try_wait(), Ok(None)))
    }

    /// Keeps its folder when it is dropped, to look at after the test.
    pub fn keep(&mut self) {
        self.keep = true;
    }

    /// Kills it, if it is running, and waits for it to end: how it ended. Its folder stays
    /// until it is dropped.
    pub fn kill(&mut self) -> Option<ExitStatus> {
        self.running.take().and_then(Running::stop)
    }

    /// Kills it, if it is running, and starts it again, on the same data root and
    /// configuration: on another port, as the system picks.
    pub fn restart(&mut self) -> Result<()> {
        self.kill();
        let running = Running::start(&self.launch, &self.folder, &self.config_file)?;
        self.output = running.output.clone();
        self.running = Some(running);
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let address = self.address();
        let ended = self.kill();
        if std::thread::panicking() {
            let how = ended.map_or("not running".to_owned(), |status| {
                format!("killed: {status}")
            });
            eprintln!(
                "tetera-testkit: the server `{}` at http://{address}, {how}, said, last:\n{}\n\
                 tetera-testkit: its folder, kept: {}",
                self.launch.name,
                self.output.last(40),
                self.folder.display()
            );
            return;
        }
        if !self.keep {
            remove(&self.folder);
        }
    }
}

/// A server's process, running.
#[derive(Debug)]
struct Running {
    child: Child,
    address: SocketAddr,
    output: Output,
    readers: Vec<JoinHandle<()>>,
    /// Held open: a server that ends when its input does would end with the test.
    _stdin: Option<ChildStdin>,
}

impl Running {
    /// Runs the server as `launch` says, in `folder`, with `config_file`, until it answers.
    fn start(launch: &Launch, folder: &Path, config_file: &Path) -> Result<Self> {
        let binary = match &launch.binary {
            Some(path) => path.clone(),
            None => binary::find()?,
        };
        let mut command = Command::new(&binary);
        command
            .arg("--config")
            .arg(config_file)
            .arg("--port")
            .arg("0")
            .args(&launch.args)
            .current_dir(folder)
            .env_remove("RUST_LOG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if forces_cpu(std::env::var("TETERA_CUDA").ok().as_deref()) {
            command.env("TETERA_FORCE_CPU", "1");
        }
        // The host unread, in every run, the GPU's too: no test's verdict may depend on how
        // loaded the machine is, and the status's own tests read it through fakes (P2.16).
        command.env("TETERA_HOST_HEALTH", "0");
        for (name, value) in &launch.env {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        let mut child = command.spawn().map_err(|e| {
            Error::not_found(format!("the server {} won't start: {e}", binary.display()))
        })?;
        let output = Output::new();
        let mut readers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            readers.push(output.read(stdout, "stdout"));
        }
        if let Some(stderr) = child.stderr.take() {
            readers.push(output.read(stderr, "stderr"));
        }
        let mut running = Running {
            _stdin: child.stdin.take(),
            child,
            address: SocketAddr::from(([127, 0, 0, 1], 0)),
            output,
            readers,
        };
        let clock = SystemClock::new();
        let deadline = clock.now().saturating_add(launch.net);
        // What it said is read once it has stopped, and its readers have read all of it.
        let output = running.output.clone();
        match running.output.wait_listening(&clock, deadline) {
            Listening::At(address) => running.address = address,
            Listening::Ended => {
                let ended = running.stop();
                return Err(stopped_early(&launch.name, ended, &output.last(30)));
            }
            Listening::Late => {
                running.stop();
                return Err(Error::timeout(format!(
                    "the server `{}` didn't say where it listens within {:?}; it said, last:\n{}",
                    launch.name,
                    launch.net,
                    output.last(30)
                )));
            }
        }
        running.answers(&launch.name, &clock, deadline, launch.net)?;
        Ok(running)
    }

    /// Waits until it answers `GET /api/v1/things/` with a 200, asking again at growing
    /// pauses, until `deadline`.
    fn answers(
        &mut self,
        name: &str,
        clock: &dyn Clock,
        deadline: MonoTime,
        net: Duration,
    ) -> Result<()> {
        let mut pause = Duration::from_millis(5);
        loop {
            let left = deadline.saturating_since(clock.now());
            let limit = left.clamp(Duration::from_millis(1), Duration::from_secs(10));
            let answered = status(self.address, limit);
            if answered == Ok(200) {
                return Ok(());
            }
            if let Ok(Some(_)) = self.child.try_wait() {
                let output = self.output.clone();
                let ended = self.stop_in_place();
                return Err(stopped_early(name, ended, &output.last(30)));
            }
            if clock.now() >= deadline {
                self.stop_in_place();
                let last = self.output.last(30);
                let answered = match answered {
                    Ok(status) => format!("it answered {status}"),
                    Err(e) => e,
                };
                return Err(Error::timeout(format!(
                    "the server `{name}` didn't answer GET {API_PREFIX}/things/ with a 200 within \
                     {net:?}: {answered}; it said, last:\n{last}"
                )));
            }
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(200));
        }
    }

    /// Kills it, if it hasn't ended, and waits for it and for what it said: how it ended.
    fn stop(mut self) -> Option<ExitStatus> {
        self.stop_in_place()
    }

    fn stop_in_place(&mut self) -> Option<ExitStatus> {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
        }
        let ended = self.child.wait().ok();
        // Its streams have ended with it.
        for reader in self.readers.drain(..) {
            let _ = reader.join();
        }
        ended
    }
}

/// Whether the server is to take the CPU: unless `TETERA_CUDA`, `cuda` here, is on.
fn forces_cpu(cuda: Option<&str>) -> bool {
    !is_on(cuda)
}

/// The error of a server that ended, `ended`, before it answered, having said `last`.
fn stopped_early(name: &str, ended: Option<ExitStatus>, last: &str) -> Error {
    let how = ended.map_or("it ended".to_owned(), |status| {
        format!("it ended: {status}")
    });
    let message =
        format!("the server `{name}` stopped before it answered: {how}; it said, last:\n{last}");
    match ended.and_then(|status| status.code()) {
        // The command line or the configuration wouldn't do.
        Some(2) => Error::invalid_argument(message),
        _ => Error::internal(message),
    }
}

/// The status of the answer at `address` to `GET /api/v1/things/`, or why there is none,
/// each step within `limit`.
fn status(address: SocketAddr, limit: Duration) -> std::result::Result<u16, String> {
    let mut stream =
        TcpStream::connect_timeout(&address, limit).map_err(|e| format!("no connection: {e}"))?;
    let _ = stream.set_read_timeout(Some(limit));
    let _ = stream.set_write_timeout(Some(limit));
    let request = format!(
        "GET {API_PREFIX}/things/ HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("no request: {e}"))?;
    let mut line = Vec::new();
    let mut byte = [0_u8; 1];
    while !line.ends_with(b"\r\n") && line.len() < 1024 {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => line.push(byte[0]),
            Err(e) => return Err(format!("no answer: {e}")),
        }
    }
    let line = String::from_utf8_lossy(&line);
    let code = line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok());
    code.ok_or_else(|| format!("an answer that isn't HTTP: `{}`", line.trim()))
}

/// A folder of its own in the temporary folder, for a server named `name`, made empty.
fn scratch(name: &str) -> Result<PathBuf> {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let name: String = (name.chars())
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_".contains(c) {
                c
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    let n = MADE.fetch_add(1, Ordering::Relaxed);
    let folder =
        std::env::temp_dir().join(format!("tetera-testkit-{name}-{}-{n}", std::process::id()));
    // One of an earlier process of the same ID.
    if folder.exists() {
        remove(&folder);
    }
    std::fs::create_dir_all(&folder).map_err(|e| root::failed("made", &folder, &e))?;
    Ok(folder)
}

/// Removes `folder`, trying again a few times, as Windows may hold a file a moment after the
/// process that had it open has ended; says so if it can't.
fn remove(folder: &Path) {
    let mut pause = Duration::from_millis(10);
    for _ in 0..8 {
        match std::fs::remove_dir_all(folder) {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => std::thread::sleep(pause),
        }
        pause *= 2;
    }
    if let Err(e) = std::fs::remove_dir_all(folder) {
        eprintln!("tetera-testkit: {} can't be removed: {e}", folder.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cpu_is_taken_unless_cuda_is_on() {
        assert!(forces_cpu(None));
        assert!(forces_cpu(Some("0")));
        assert!(!forces_cpu(Some("1")));
        assert!(!forces_cpu(Some("true")));
    }

    #[test]
    fn a_server_that_refused_its_configuration_is_told_from_one_that_failed() {
        let error = stopped_early("a", None, "it said");
        assert_eq!(error.kind(), tetera_core::ErrorKind::Internal);
        assert!(error.message().contains("it said"), "{error}");
    }

    #[test]
    fn each_server_s_folder_is_its_own() {
        let a = scratch("a b/c").unwrap();
        let b = scratch("a b/c").unwrap();
        assert_ne!(a, b);
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("tetera-testkit-a-b-c-"), "{name}");
        assert!(a.is_dir() && b.is_dir());
        remove(&a);
        remove(&b);
        assert!(!a.exists() && !b.exists());
    }
}
