//! The workers' job: a child in it ends when the job drops, with every process it started, and
//! when its host ends without dropping it; a child outside it runs on.

use super::*;

/// A host: a job of its own, and a worker in it, whose number it says; then it waits on the
/// worker, which waits to be ended, holding the job until it is ended itself.
pub(super) fn host() {
    let job = Job::new().unwrap();
    let mut worker = parked();
    job.assign(&worker).unwrap();
    say(&format!("worker {}", worker.id()));
    let ended = worker.wait();
    panic!("the worker ended before its host: {ended:?}");
}

/// A worker that, once told to, starts a child of its own, as a Python worker might, and says
/// its number; then it waits on it until both are ended.
pub(super) fn spawner() {
    let mut line = String::new();
    io::stdin().read_line(&mut line).unwrap();
    let mut started = parked();
    say(&format!("started {}", started.id()));
    let ended = started.wait();
    panic!("the worker's child ended before it: {ended:?}");
}

/// This test binary again as a child that waits to be ended, saying nothing.
fn parked() -> Child {
    command("park")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
fn a_child_in_the_job_ends_when_the_job_drops_and_no_other_does() {
    let job = Job::new().unwrap();
    let mut inside = Spawned::start("park");
    let outside = Spawned::start("park");
    inside.said("parked");
    outside.said("parked");
    job.assign(&inside.child).unwrap();
    assert!(job.holds(&inside.child).unwrap());
    assert!(!job.holds(&outside.child).unwrap());
    assert!(inside.runs(), "a child runs in the job");
    drop(job);
    assert_eq!(
        inside.ends(),
        Some(0),
        "ended by the job, as Windows ends one"
    );
    assert!(outside.runs(), "a child outside the job runs on");
}

#[test]
fn a_worker_ends_with_its_host_however_the_host_ends() {
    let mut host = Spawned::start("host");
    let worker = Process::open(host.said("worker").parse().unwrap());
    assert!(
        !worker.ends(Duration::ZERO),
        "the worker runs while its host does"
    );
    // Killed, as a server that crashes ends: it drops nothing, and Windows closes its handles.
    host.kill();
    assert!(worker.ends(NET), "the worker outlived its host");
}

#[test]
fn what_a_worker_starts_is_in_the_job_and_ends_with_it() {
    let job = Job::new().unwrap();
    let mut worker = Spawned::start("spawner");
    job.assign(&worker.child).unwrap();
    worker.tell();
    let started = Process::open(worker.said("started").parse().unwrap());
    assert!(started.in_job(&job), "in the job from its start");
    drop(job);
    assert_eq!(worker.ends(), Some(0));
    assert!(started.ends(NET), "the worker's own child outlived the job");
}

#[test]
fn a_child_that_has_ended_cant_be_put_in_the_job() {
    let job = Job::new().unwrap();
    let mut ended = Spawned::start("end");
    assert_eq!(ended.ends(), Some(0));
    let error = job.assign(&ended.child).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(
        error.message(),
        format!(
            "process {} has ended: it can't be put in the workers' job",
            ended.child.id()
        )
    );
}
