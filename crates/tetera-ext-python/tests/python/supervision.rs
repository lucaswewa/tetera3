//! Workers supervised: one killed in the middle of a step, one past its time, one that fails
//! again and again; and modules that won't load, each refused or failed with why.

use super::{ID, NET, about, fixture, installed, load, load_with, python_with, run, settings};
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use tetera_core::{ErrorKind, ManualClock, Result};
use tetera_ext_api::Registrar;
use tetera_ext_python::Settings;
use tetera_node_api::{Context, Node, Value};

/// A port for a node that tells the test it runs: the listener, and its port, which the system
/// picks.
pub fn listener() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

/// What a running node tells the test on `listener`: its connection, to keep open, and its
/// worker's process ID.
pub fn told(listener: TcpListener) -> (TcpStream, u32) {
    let (tell, heard) = mpsc::channel();
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        tell.send((stream, line.trim().parse().unwrap())).unwrap();
    });
    heard
        .recv_timeout(super::NET)
        .expect("the node tells the test it runs")
}

/// Ends process `pid` from outside, as the task manager would.
pub fn kill(pid: u32) {
    let status = Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "process {pid} can't be ended");
}

/// The node `id` of `registrar`.
fn node(registrar: &Registrar, id: &str) -> Arc<dyn Node> {
    registrar.nodes().find(id, None).unwrap().clone()
}

/// A step running on a thread of its own.
struct Running {
    /// What it gave, once it has ended.
    ended: mpsc::Receiver<Result<Vec<Value>>>,
}

impl Running {
    /// Whether it has ended.
    fn has_ended(&self) -> bool {
        !matches!(self.ended.try_recv(), Err(mpsc::TryRecvError::Empty))
    }

    /// What it gave: once it ends, within the safety net, or the test fails rather than
    /// hangs.
    fn result(self) -> Result<Vec<Value>> {
        self.ended.recv_timeout(NET).expect("the step ends")
    }
}

/// `node` prepared with `parameters` and run on the scalar `x`, on a thread of its own.
fn running(node: Arc<dyn Node>, parameters: serde_json::Value, x: f64) -> Running {
    let (tell, ended) = mpsc::channel();
    thread::spawn(move || {
        let ran = node
            .prepare(&parameters)
            .and_then(|mut step| step.run(&Context::cpu(), &[&Value::Scalar(x)]));
        let _ = tell.send(ran);
    });
    Running { ended }
}

/// `fixture.noisy` run on `x`: `x + 1`, if its worker runs.
fn noisy(registrar: &Registrar, x: f64) -> Result<Vec<Value>> {
    run(registrar, "fixture.noisy", json!({}), &[x.into()])
}

#[test]
fn a_worker_killed_mid_step_fails_that_step_is_started_again_and_runs_the_next() {
    let (clock, module) = load("behaviour");
    let registrar = installed(&module);
    let first = module.worker().unwrap();
    let (listener, port) = listener();
    let step = running(
        node(&registrar, "fixture.block"),
        json!({ "port": port }),
        1.0,
    );
    let (told, pid) = told(listener);
    assert_eq!(pid, first);
    kill(pid);
    let e = step.result().unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert!(
        e.message().starts_with(&format!(
            "extension `{ID}`'s worker failed during `fixture.block`: it ended, with exit code 1"
        )),
        "{e}"
    );
    drop(told);
    // Its steps fail meanwhile, at once, saying when it starts again.
    let e = noisy(&registrar, 1.0).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert!(
        e.message().starts_with(&format!(
            "`fixture.noisy` can't run until extension `{ID}`'s worker starts again, in 1 s. \
             It failed: extension `{ID}`'s worker failed during `fixture.block`"
        )),
        "{e}"
    );
    assert_eq!(module.worker(), None);
    clock.advance(Duration::from_millis(999));
    assert!(noisy(&registrar, 1.0).is_err());
    // Then the next is run by a worker started again.
    clock.advance(Duration::from_millis(1));
    assert_eq!(noisy(&registrar, 1.0).unwrap(), [Value::Scalar(2.0)]);
    let second = module.worker().unwrap();
    assert_ne!(second, first);
    assert!(super::ends::ends(first));
    assert_eq!(noisy(&registrar, 2.0).unwrap(), [Value::Scalar(3.0)]);
    assert_eq!(module.worker(), Some(second));
}

#[test]
fn a_run_past_its_nodes_own_limit_ends_its_worker_and_a_later_run_has_another() {
    let (clock, module) = load("behaviour");
    let registrar = installed(&module);
    let (listener, port) = listener();
    let step = running(
        node(&registrar, "fixture.slow"),
        json!({ "port": port }),
        1.0,
    );
    let (_told, pid) = told(listener);
    // The run's watch waits on the clock until its limit, the node's 2.5 s.
    assert!(clock.wait_for_waiters(1, NET));
    clock.advance(Duration::from_millis(2_499));
    assert!(!step.has_ended());
    clock.advance(Duration::from_millis(1));
    let e = step.result().unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Timeout);
    assert_eq!(
        e.message(),
        "`fixture.slow` took longer than 2.5 s, and its worker was stopped"
    );
    assert!(super::ends::ends(pid));
    clock.advance(Duration::from_secs(1));
    assert_eq!(noisy(&registrar, 5.0).unwrap(), [Value::Scalar(6.0)]);
}

#[test]
fn a_run_of_a_node_without_a_limit_of_its_own_is_held_to_the_settings_on_the_defaults() {
    let (clock, module) = load("behaviour");
    let registrar = installed(&module);
    let (listener, port) = listener();
    let step = running(
        node(&registrar, "fixture.block"),
        json!({ "port": port }),
        1.0,
    );
    let (_told, _) = told(listener);
    assert!(clock.wait_for_waiters(1, NET));
    clock.advance(Settings::default().run - Duration::from_millis(1));
    assert!(!step.has_ended());
    clock.advance(Duration::from_millis(1));
    let e = step.result().unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Timeout);
    assert_eq!(
        e.message(),
        "`fixture.block` took longer than 120 s, and its worker was stopped"
    );
}

#[test]
fn a_worker_that_fails_again_and_again_waits_longer_each_time_and_a_good_run_ends_the_row() {
    let settings = Settings {
        restart: Duration::from_secs(1),
        restart_most: Duration::from_secs(3),
        ..settings()
    };
    let (clock, module) = load_with(&settings, "behaviour");
    let registrar = installed(&module);
    let crash = || run(&registrar, "fixture.crash", json!({}), &[0.0.into()]).unwrap_err();
    let waits = |s: u64| {
        let e = noisy(&registrar, 0.0).unwrap_err();
        assert!(
            e.message().contains(&format!("starts again, in {s} s.")),
            "in {s} s: {e}"
        );
    };
    let e = crash();
    assert!(e.message().contains("it ended, with exit code 7"), "{e}");
    // Its log's last lines, with what it wrote before it ended.
    assert!(e.message().contains("Its log ends:\ncrashing now"), "{e}");
    // 1 s, then 2 s, then 3 s, the most, after each failure in a row.
    waits(1);
    clock.advance(Duration::from_secs(1));
    crash();
    waits(2);
    clock.advance(Duration::from_secs(1));
    waits(1);
    clock.advance(Duration::from_secs(1));
    crash();
    waits(3);
    clock.advance(Duration::from_secs(3));
    crash();
    waits(3);
    clock.advance(Duration::from_secs(3));
    // A run that succeeds ends the row: the next failure waits 1 s again.
    assert_eq!(noisy(&registrar, 1.0).unwrap(), [Value::Scalar(2.0)]);
    crash();
    waits(1);
    clock.advance(Duration::from_secs(1));
    assert_eq!(noisy(&registrar, 1.0).unwrap(), [Value::Scalar(2.0)]);
}

#[test]
fn a_module_that_doesnt_import_is_refused_in_the_workers_words() {
    let clock = Arc::new(ManualClock::default());
    let e = (python_with(&settings(), &clock).load(about(), &fixture(), "broken")).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.to_string(),
        format!(
            "extension `{ID}`: module `broken` didn't import: ZeroDivisionError: division by zero"
        )
    );
    let e = (python_with(&settings(), &clock).load(about(), &fixture(), "absent")).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.to_string(),
        format!(
            "extension `{ID}`: module `absent` didn't import: ModuleNotFoundError: No module \
             named 'absent'"
        )
    );
}

#[test]
fn a_module_whose_worker_ends_as_it_starts_fails_to_load_saying_how() {
    let clock = Arc::new(ManualClock::default());
    let e = (python_with(&settings(), &clock).load(about(), &fixture(), "crashes")).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(
        e.to_string(),
        format!("extension `{ID}`'s worker failed as it started: it ended, with exit code 5")
    );
}

#[test]
fn a_worker_that_takes_too_long_to_start_is_stopped_on_the_defaults() {
    let clock = Arc::new(ManualClock::default());
    let python = python_with(&settings(), &clock);
    let (tell, loaded) = mpsc::channel();
    thread::spawn(move || tell.send(python.load(about(), &fixture(), "silent").map(drop)));
    assert!(clock.wait_for_waiters(1, NET));
    clock.advance(Settings::default().start - Duration::from_millis(1));
    assert!(matches!(loaded.try_recv(), Err(mpsc::TryRecvError::Empty)));
    clock.advance(Duration::from_millis(1));
    let e = loaded
        .recv_timeout(NET)
        .expect("the load ends")
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Timeout);
    assert_eq!(
        e.to_string(),
        format!("extension `{ID}`'s worker took longer than 120 s to start, and was stopped")
    );
}

#[test]
fn a_node_the_host_wont_take_is_refused_and_so_is_a_worker_of_another_protocol() {
    let clock = Arc::new(ManualClock::default());
    let e = (python_with(&settings(), &clock).load(about(), &fixture(), "liar")).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.to_string(),
        format!(
            "extension `{ID}`: module `liar` describes node `fixture.liar` as running other \
             than on the CPU alone"
        )
    );
    let e = (python_with(&settings(), &clock).load(about(), &fixture(), "stranger")).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert!(
        e.to_string().starts_with(&format!(
            "extension `{ID}`'s worker failed as it started: the channel broke: it says it \
             speaks protocol 2 with SDK `0.1.0` for module `stranger`, and the host speaks \
             protocol 1 with SDK `0.1.0` for module `stranger`, and it was ended, with "
        )),
        "{e}"
    );
}

#[test]
fn a_worker_started_again_must_describe_the_nodes_it_described_as_it_was_loaded() {
    // Where the module marks that its worker has started once, for this test's process: an
    // earlier process of the same ID may have left one, and this one's goes as the test ends.
    let started = Removed(
        super::environments()
            .join(ID)
            .join(format!("changing-{}", std::process::id())),
    );
    let _ = std::fs::remove_file(&started.0);
    let (clock, module) = load("changing");
    let registrar = installed(&module);
    let first = |registrar: &Registrar| run(registrar, "fixture.first", json!({}), &[1.0.into()]);
    let e = first(&registrar).unwrap_err();
    assert!(e.message().contains("it ended, with exit code 9"), "{e}");
    clock.advance(Duration::from_secs(1));
    // Started again, it describes `fixture.second`: it fails again, and waits longer.
    let e = first(&registrar).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(
        e.to_string(),
        format!(
            "`fixture.first` can't run: extension `{ID}`'s worker, started again, describes \
             other nodes than it did as it was loaded"
        )
    );
    assert_eq!(module.worker(), None);
    let e = first(&registrar).unwrap_err();
    assert!(e.message().contains("starts again, in 2 s."), "{e}");
    drop(started);
}

/// A file, removed as it drops.
struct Removed(std::path::PathBuf);

impl Drop for Removed {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn a_ping_is_answered_by_a_worker_that_runs_and_fails_while_it_waits_to_start_again() {
    let (clock, module) = load("behaviour");
    let registrar = installed(&module);
    module.ping().unwrap();
    run(&registrar, "fixture.crash", json!({}), &[0.0.into()]).unwrap_err();
    let e = module.ping().unwrap_err();
    assert!(
        e.message().starts_with(&format!(
            "`ping` can't run until extension `{ID}`'s worker starts again"
        )),
        "{e}"
    );
    clock.advance(Duration::from_secs(1));
    module.ping().unwrap();
    assert!(module.worker().is_some());
}
