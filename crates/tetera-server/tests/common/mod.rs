//! What the binary's tests share: the binary run with a limit, and a folder of a test's
//! own.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_ext_api::core::{Cancel, Clock, SystemClock};

/// How long a run may take before it is killed: it assembles the instrument first, on a
/// loaded machine.
pub const LIMIT: Duration = Duration::from_secs(120);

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
    /// Starts `tetera-server` with `args`.
    pub fn start(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_tetera-server"))
            .args(args)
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
