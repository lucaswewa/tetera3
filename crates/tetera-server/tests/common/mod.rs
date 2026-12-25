//! What the server's tests share: the binary run with a limit, on the CPU alone unless the
//! test run asks for the GPU; a server in this process; a request over a connection of its
//! own; and a folder of a test's own.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_api_core::ThingSet;
use tetera_ext_api::core::{Cancel, Clock, SystemClock};
use tetera_server::network::Network;
use tetera_server::web::WebRoot;

/// How long a run may take before it is killed: it assembles the instrument first, on a
/// loaded machine.
pub const LIMIT: Duration = Duration::from_secs(120);

/// What asks a test run for the GPU, as for P1.03's tests: CLAUDE.md has hardware touched
/// only when its variable is set.
pub const GPU: &str = "TETERA_CUDA";

/// What keeps the compute backend on the CPU, so that an assembly makes no CUDA context
/// and loads none of CUDA's DLLs (P1.03's `Compute::detect`).
pub const FORCE_CPU: &str = "TETERA_FORCE_CPU";

/// What a test run again on the CPU alone has: its name ([`rerun_on_the_cpu`]).
const RERUN: &str = "TETERA_TEST_RERUN";

/// Whether `value` turns a switch on, as P1.03 reads them: `1`, `true`, `yes` or `on`,
/// in any case.
pub fn on(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        ["1", "true", "yes", "on"]
            .iter()
            .any(|on| v.trim().eq_ignore_ascii_case(on))
    })
}

/// Whether the test run asks for the GPU: `TETERA_CUDA=1`.
pub fn gpu_asked() -> bool {
    on(std::env::var(GPU).ok().as_deref())
}

/// Whether this process keeps the compute backend on the CPU: `TETERA_FORCE_CPU=1`.
pub fn on_the_cpu_here() -> bool {
    on(std::env::var(FORCE_CPU).ok().as_deref())
}

/// `command`, with `TETERA_FORCE_CPU=1` unless the test run asks for the GPU.
pub fn on_the_cpu(command: &mut Command) -> &mut Command {
    if !gpu_asked() {
        command.env(FORCE_CPU, "1");
    }
    command
}

/// Whether the test `name` was run again in a process of its own, on the CPU alone, and
/// passed there: so a test that assembles the instrument in its own process keeps off the
/// GPU, as the binary's runs do. False when this process is on the CPU alone already, or
/// the test run asks for the GPU: then the caller runs the test itself.
pub fn rerun_on_the_cpu(name: &str) -> bool {
    if gpu_asked() || on_the_cpu_here() {
        return false;
    }
    // A rerun that isn't on the CPU would run again, and again: it fails instead.
    assert!(
        std::env::var_os(RERUN).is_none(),
        "the rerun of {name} isn't on the CPU alone"
    );
    let mut command = Command::new(std::env::current_exe().expect("the test's own binary"));
    command.args([name, "--exact"]).env(RERUN, name);
    on_the_cpu(&mut command);
    let (status, out, said) = Run::spawn(command).finish();
    let out = String::from_utf8_lossy(&out);
    assert!(
        status.success() && out.contains("test result: ok. 1 passed"),
        "{name}, run again on the CPU alone: {status}\n{out}\n{said}"
    );
    true
}

/// The server, running with `args`, killed if it is still running after [`LIMIT`] on the
/// system's clock, or when it drops: so a test whose server hangs fails, and none is left
/// running.
pub struct Run {
    child: Arc<Mutex<Child>>,
    stdout: Option<ChildStdout>,
    stderr: Option<JoinHandle<String>>,
    cancel: Cancel,
    watchdog: Option<JoinHandle<bool>>,
}

impl Run {
    /// Starts `tetera-server` with `args`, on the CPU alone unless the test run asks for the
    /// GPU ([`Run::server`]).
    pub fn start(args: &[&str]) -> Self {
        Self::spawn(Self::server(args))
    }

    /// The command [`Run::start`] runs: `tetera-server` with `args`, [`on_the_cpu`].
    pub fn server(args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tetera-server"));
        command.args(args);
        on_the_cpu(&mut command);
        command
    }

    /// Starts `command` as it is, with its standard output and error piped to the test.
    pub fn spawn(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the binary starts");
        let stdout = child.stdout.take();
        // Read as it comes, so that the server never waits on a full pipe.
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
            stdout,
            stderr: Some(stderr),
            cancel,
            watchdog: Some(watchdog),
        }
    }

    /// Its process's ID.
    pub fn id(&self) -> u32 {
        self.child.lock().unwrap().id()
    }

    /// Its listening line's address, read from its standard output as it comes; or, if it
    /// ended first, how, with what it said.
    pub fn address(&mut self) -> Result<String, (ExitStatus, String)> {
        let stdout = self.stdout.take().expect("its standard output, read once");
        let mut lines = BufReader::new(stdout).lines().map_while(Result::ok);
        let line = lines.find(|line| line.starts_with("tetera-server: listening on http://"));
        match line {
            Some(line) => {
                // The rest is read, so that the server never waits on a full pipe.
                std::thread::spawn(move || lines.for_each(drop));
                Ok(line["tetera-server: listening on http://".len()..].to_owned())
            }
            None => Err(self.wait()),
        }
    }

    /// Everything on its standard output, once it has ended, and how it ended, with what
    /// it said on its standard error.
    pub fn finish(mut self) -> (ExitStatus, Vec<u8>, String) {
        let mut stdout = Vec::new();
        if let Some(mut pipe) = self.stdout.take() {
            pipe.read_to_end(&mut stdout).expect("its standard output");
        }
        let (status, stderr) = self.wait();
        (status, stdout, stderr)
    }

    /// Kills it, and waits for it to end: what it said on its standard error.
    pub fn kill(mut self) -> String {
        let _ = self.child.lock().unwrap().kill();
        self.wait().1
    }

    /// Waits for it to end, its pipes closed: how it ended, and what it said on its
    /// standard error. A run the watchdog killed fails the test.
    fn wait(&mut self) -> (ExitStatus, String) {
        let said = (self.stderr.take())
            .map(|reader| reader.join().expect("its standard error"))
            .unwrap_or_default();
        let status = self.child.lock().unwrap().wait().expect("it ends");
        self.cancel.cancel();
        let ran_on = (self.watchdog.take()).is_some_and(|w| w.join().expect("the watchdog"));
        assert!(
            !ran_on,
            "tetera-server ran on past {LIMIT:?}, and was killed: {said}"
        );
        (status, said)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.cancel.cancel();
    }
}

/// A folder of the test's own in the temporary folder, removed when it drops.
pub struct Scratch(pub PathBuf);

impl Scratch {
    /// The folder for the test `name`, made empty.
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tetera-server-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// A configuration in it: `text`, with its data root in the folder's `data`.
    pub fn config(&self, text: &str) -> PathBuf {
        let path = self.0.join("tetera.toml");
        let text = format!("[data]\nroot = 'data'\n{text}");
        std::fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What a request was answered with.
pub struct Answer {
    /// Its status line, as `HTTP/1.1 200 OK`.
    pub status: String,
    /// Its headers, a line each, in lower case.
    pub headers: String,
    /// Its body.
    pub body: Vec<u8>,
}

impl Answer {
    /// Its body, as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Its header `name`'s value, in lower case, if it has one.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == name).then(|| value.trim())
        })
    }
}

/// `method path` on `address`, over a connection of its own, closed after.
pub fn request(address: &str, method: &str, path: &str) -> Answer {
    send(address, method, path, "")
}

/// [`request`], with `body`, a JSON document, unless it is empty.
pub fn send(address: &str, method: &str, path: &str, body: &str) -> Answer {
    let mut stream = TcpStream::connect(address).unwrap();
    let length = match (method, body.len()) {
        ("GET" | "HEAD", 0) => String::new(),
        (_, 0) => "Content-Length: 0\r\n".to_owned(),
        (_, n) => format!("Content-Type: application/json\r\nContent-Length: {n}\r\n"),
    };
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\n{length}Connection: close\r\n\r\n{body}"
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    let end = (answer.windows(4))
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(answer.len());
    let head = String::from_utf8_lossy(&answer[..end]).into_owned();
    let body = answer.get(end + 4..).unwrap_or_default().to_vec();
    let (status, headers) = head.split_once("\r\n").unwrap_or((&head, ""));
    Answer {
        status: status.to_owned(),
        headers: headers.to_lowercase(),
        body,
    }
}

/// How often [`act`] asks after an invocation that hasn't ended.
const POLL: Duration = Duration::from_millis(10);

/// Invokes the action at `path` on `address` with `body`, and follows its invocation until
/// it ends, asking after it every [`POLL`] for up to [`LIMIT`] on the system's clock: its
/// record, as the API gives it.
pub fn act(address: &str, path: &str, body: &str) -> serde_json::Value {
    let answer = send(address, "POST", path, body);
    assert!(
        answer.status.ends_with("201 Created"),
        "POST {path}: {}: {}",
        answer.status,
        answer.text()
    );
    let mut record: serde_json::Value = serde_json::from_slice(&answer.body).unwrap();
    let id = record["id"]
        .as_str()
        .expect("its invocation's ID")
        .to_owned();
    let clock = SystemClock::new();
    let deadline = clock.now().saturating_add(LIMIT);
    let never = Cancel::new();
    let ended = |record: &serde_json::Value| {
        let status = record["status"].as_str().unwrap_or_default();
        ["completed", "error", "cancelled"].contains(&status)
    };
    while !ended(&record) {
        assert!(clock.now() < deadline, "{path} didn't end: {record}");
        let _ = clock.wait_for(POLL, &never);
        let answer = request(address, "GET", &format!("/api/v1/action_invocations/{id}"));
        record = serde_json::from_slice(&answer.body).unwrap();
    }
    record
}

/// A server of the sets `make` gives, under the API's prefix, and of an app at the root,
/// built by the assembly's `server` in a runtime of its own, on a port the system picked:
/// stopped, and waited for, when it drops.
pub struct Served {
    /// Where it listens.
    pub address: String,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Served {
    /// Serves the sets `make` gives, and `app` if it is given.
    pub fn new(
        make: impl FnOnce() -> Vec<(&'static str, ThingSet)> + Send + 'static,
        app: Option<WebRoot>,
    ) -> Self {
        // Bound now: a connection made before the server answers waits for it.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let server = tetera_server::assembly::server(make(), app, &Network::default())
                    .expect("the server builds");
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let stopped = async move {
                    let _ = stopped.await;
                };
                server.serve_with(listener, stopped).await.unwrap();
            });
        });
        Self {
            address,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    /// `GET path` on it.
    pub fn get(&self, path: &str) -> Answer {
        request(&self.address, "GET", path)
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
