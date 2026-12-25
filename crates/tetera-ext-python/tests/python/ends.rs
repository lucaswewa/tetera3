//! No worker outlives the module that holds it, nor what its nodes start; and none outlives a
//! server that is killed, which can't stop its workers itself: their jobs end them.

use super::{NET, installed, load, run};
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use tetera_node_api::Value;

/// Whether process `pid` ends, waiting for it as long as the safety net: it has, or ends
/// before then.
pub fn ends(pid: u32) -> bool {
    // PowerShell's own wait, which says whether the process ended or the wait ran out.
    let script = format!(
        "try {{ Wait-Process -Id {pid} -Timeout {} -ErrorAction Stop }} catch {{ \
         if ($_.FullyQualifiedErrorId -like 'ProcessNotTerminated*') {{ exit 1 }}; \
         if ($_.FullyQualifiedErrorId -notlike 'NoProcessFoundForGivenId*') {{ \
         Write-Error $_; exit 2 }} }}; exit 0",
        NET.as_secs()
    );
    match powershell(&script) {
        0 => true,
        1 => false,
        code => panic!("whether process {pid} ended can't be known: PowerShell ended with {code}"),
    }
}

/// Whether process `pid` runs.
pub fn runs(pid: u32) -> bool {
    let script =
        format!("if (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ exit 0 }}; exit 1");
    powershell(&script) == 0
}

/// The exit code of PowerShell, run on `script`.
fn powershell(script: &str) -> i32 {
    let status = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .expect("PowerShell runs");
    status.code().expect("PowerShell ends with a code")
}

/// The process ID of the program that `fixture.spawn`, run on `registrar`, started.
fn spawned(registrar: &tetera_ext_api::Registrar) -> u32 {
    match &run(registrar, "fixture.spawn", json!({}), &[0.0.into()]).unwrap()[..] {
        [Value::Scalar(pid)] => *pid as u32,
        other => panic!("not a process ID: {other:?}"),
    }
}

#[test]
fn a_module_dropped_ends_its_worker_and_what_its_nodes_started() {
    let (_, module) = load("behaviour");
    let registrar = installed(&module);
    let worker = module.worker().unwrap();
    let started = spawned(&registrar);
    assert!(runs(worker) && runs(started));
    // Its nodes hold its worker too: it stops once neither is held.
    drop(module);
    assert!(runs(worker));
    drop(registrar);
    assert!(ends(worker), "its worker outlives it");
    assert!(ends(started), "what its node started outlives it");
}

#[test]
fn a_module_dropped_ends_its_worker_though_a_node_left_it_a_thread_that_never_ends() {
    let (_, module) = load("behaviour");
    let registrar = installed(&module);
    let worker = module.worker().unwrap();
    run(&registrar, "fixture.linger", json!({}), &[0.0.into()]).unwrap();
    // Its standard input closed, the worker returns, and Python waits for the thread: only its
    // job ends it, and the drop waits until it has.
    let (tell, dropped) = mpsc::channel();
    thread::spawn(move || {
        drop((module, registrar));
        let _ = tell.send(());
    });
    dropped.recv_timeout(NET).expect("the module drops");
    assert!(ends(worker), "its worker outlives it");
}

/// The variable that makes [`a_host_that_is_killed`] a host.
const HOST: &str = "TETERA_PYTHON_TEST_HOST";

/// A host, as [`no_worker_outlives_a_server_that_is_killed`] runs it: loads a module, has its
/// node start a program, says their process IDs, and waits until its standard input closes,
/// unless it is killed first.
#[test]
#[ignore = "the host that `no_worker_outlives_a_server_that_is_killed` runs, and kills"]
fn a_host_that_is_killed() {
    if std::env::var_os(HOST).is_none() {
        return;
    }
    let (_, module) = load("behaviour");
    let registrar = installed(&module);
    let started = spawned(&registrar);
    println!("pids {} {started}", module.worker().unwrap());
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
}

#[test]
fn no_worker_outlives_a_server_that_is_killed() {
    let test = "ends::a_host_that_is_killed";
    let mut host = Command::new(std::env::current_exe().unwrap())
        .args([
            test,
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(HOST, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(host.stdout.take().unwrap()).lines();
    let pids: Vec<u32> = loop {
        let line = (lines.next())
            .expect("the host says its workers' process IDs")
            .unwrap();
        // After libtest's own `test … ... `, on the same line.
        if let Some((_, pids)) = line.rsplit_once("pids ") {
            break pids.split(' ').map(|pid| pid.parse().unwrap()).collect();
        }
    };
    assert_eq!(pids.len(), 2);
    assert!(pids.iter().all(|&pid| runs(pid)));
    // Ended at once, as the task manager ends it: it stops nothing itself.
    host.kill().unwrap();
    host.wait().unwrap();
    for pid in pids {
        assert!(ends(pid), "process {pid} outlives its host");
    }
}
