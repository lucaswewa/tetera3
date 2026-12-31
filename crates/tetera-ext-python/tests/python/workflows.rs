//! P2.12b's tests: the fixture's workflows, in `tests/fixtures/nodes/flows.py`, each run as a
//! job on an instrument, on a worker of its own started for the run, the host answering its
//! calls to the instrument as it goes.
//!
//! Most run on the HAL's fakes on the system's clock; a cancel's grace, and a move cancelled
//! on its way, on a clock the test moves; a stack, on the simulator's stage and camera. Each
//! test has a copy of the fixture's package of its own, with the same environment, its module
//! given the `instrument` permission, or not, as the host gives a manifest's. Every wait is
//! for what is waited for, the net catching only what would otherwise hang.
//!
//! Ported from Tetera's `crates/tetera-ext/src/tests/python_workflows.rs`.

use super::ends::ends;
use super::supervision::{kill, listener, told};
use super::{NET, about, fixture, hint, python_on, settings};
use serde_json::{Value as Json, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tetera_ext_api::core::{Cancel, Clock, ErrorKind, Id, ManualClock, StagePos, SystemClock, Um};
use tetera_ext_api::data::{Dataset, DatasetKind, DatasetState, MemoryStore, Project, Store};
use tetera_ext_api::hal::fake::{FakeCamera, FakeIllumination, FakeStage, FakeTurret, Pace};
use tetera_ext_api::hal::stage::{Stage, StageEvent, StageState};
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{CancelReason, Job, JobId, JobService, JobState};
use tetera_ext_api::ui::{MemorySettings, Values};
use tetera_ext_api::workflow::fake::MemoryLog;
use tetera_ext_api::workflow::{Device, Devices, Instrument, Request, run};
use tetera_ext_api::{Permission, Provides, Registrar};
use tetera_ext_python::{Module, Settings};
use tetera_sim_camera::{Rig as SimRig, SimCameraSettings, VirtualCamera};
use tetera_sim_stage::{VirtualStage, VirtualStageConfig};

/// The fixture's workflows, as its module registers them.
pub const WORKFLOWS: [&str; 13] = [
    "stack", "each", "frames", "obeys", "deaf", "sleeps", "blocks", "exits", "moves", "fails",
    "oops", "fibs", "parts",
];

/// Its panel's ID, and its card type's name.
const STACK: &str = "fixture.stack";

/// What the fixture's manifest provides for its module `flows`.
fn provides() -> Provides {
    let mut provides = Provides::default();
    provides.workflows = WORKFLOWS.map(String::from).to_vec();
    provides.panels = vec![STACK.to_owned()];
    provides.card_types = vec![STACK.to_owned()];
    provides
}

/// What a module given the instrument is permitted.
const LENT: Option<&[Permission]> = Some(&[Permission::Instrument]);

/// A copy of the fixture's package, in a folder of its own, removed when it drops: its
/// project, its lock and its modules.
struct Package(PathBuf);

impl Package {
    fn new() -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let n = MADE.fetch_add(1, Ordering::Relaxed);
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("packages")
            .join(format!("{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        for entry in fs::read_dir(fixture()).unwrap() {
            let path = entry.unwrap().path();
            let ours = matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("py" | "toml" | "lock")
            );
            if ours && path.is_file() {
                fs::copy(&path, folder.join(path.file_name().unwrap())).unwrap();
            }
        }
        Self(folder)
    }

    /// Holds the start of each worker started for it from now, as `flows.py` says: each tells
    /// the test on `port`, and waits until it is let go.
    fn hold(&self, port: u16) {
        fs::write(self.0.join("hold"), port.to_string()).unwrap();
    }

    /// Lets each worker held start, and each started from now.
    fn release(&self) {
        let _ = fs::remove_file(self.0.join("hold"));
    }

    /// Makes each worker started for it from now name its stack otherwise.
    fn change(&self) {
        fs::write(self.0.join("other"), "").unwrap();
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The HAL's fakes, on `clock`: the stage moving at `pace`.
fn fakes(clock: &Arc<dyn Clock>, pace: Pace) -> (Arc<FakeStage>, Devices) {
    let stage = Arc::new(FakeStage::new(clock.clone(), pace));
    let devices = Devices::new()
        .with(Device::Stage(stage.clone()))
        .with(Device::Objective(Arc::new(FakeTurret::new(clock.clone()))))
        .with(Device::Illumination(Arc::new(FakeIllumination::new(
            clock.clone(),
        ))))
        .with(Device::Camera(Arc::new(FakeCamera::new(
            clock.clone(),
            1_000.0,
        ))));
    (stage, devices)
}

/// An instrument of `devices`, on `clock`, with the fixture's module `flows` loaded on it as
/// the server loads it, its workflows in the registry; jobs, and a store, settings and a log
/// in memory.
struct Bench {
    jobs: FakeJobService,
    instrument: Instrument,
    store: Arc<MemoryStore>,
    project: Id<Project>,
    log: Arc<MemoryLog>,
    registrar: Registrar,
    module: Module,
    package: Package,
}

impl Drop for Bench {
    fn drop(&mut self) {
        // A worker held as it starts goes on, so that a test that fails doesn't hang as its
        // jobs end.
        self.package.release();
    }
}

impl Bench {
    /// The fakes on the system's clock, its stage moving at once, the instrument lent.
    fn new() -> Self {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let (_, devices) = fakes(&clock, Pace::Instant);
        Self::of(&clock, devices, LENT, &settings())
    }

    /// `devices` on `clock`, the module given `permissions`, or never given any, the workers'
    /// times as `python` says.
    fn of(
        clock: &Arc<dyn Clock>,
        devices: Devices,
        permissions: Option<&[Permission]>,
        python: &Settings,
    ) -> Self {
        let package = Package::new();
        let loaded = python_on(python, clock.clone()).load(about(), &package.0, "flows");
        let module =
            loaded.unwrap_or_else(|e| panic!("`flows` doesn't load: {e}{}", hint(&e.to_string())));
        module.check(&provides()).unwrap();
        if let Some(permissions) = permissions {
            module.permit(permissions);
        }
        let mut registrar = Registrar::new();
        registrar.install(&module).unwrap();
        let store = Arc::new(MemoryStore::new(clock.clone()));
        let project = store.ensure_project("Bench").unwrap().id;
        let log = Arc::new(MemoryLog::new());
        let instrument = Instrument::new(
            store.clone(),
            Arc::new(MemorySettings::new()),
            Arc::new(registrar.workflows().clone()),
            log.clone(),
        )
        .with_devices(devices);
        Self {
            jobs: FakeJobService::new(clock.clone()),
            instrument,
            store,
            project,
            log,
            registrar,
            module,
            package,
        }
    }

    /// Submits a run of the workflow `id` with `settings`.
    fn submit(&self, id: &str, settings: Json) -> Job {
        let request = Request::new(id, self.project, "test").with_settings(values(settings));
        run::submit(&self.jobs, &self.instrument, request).unwrap()
    }

    /// The job `id`, once it has ended.
    fn wait(&self, id: JobId) -> Job {
        ended(&self.jobs, id)
    }

    /// Runs the workflow `id` with `settings`: its job, once it has ended.
    fn run(&self, id: &str, settings: Json) -> Job {
        let job = self.submit(id, settings);
        self.wait(job.id)
    }

    /// Cancels job `id`, as the app's user would.
    fn cancel(&self, id: JobId) {
        self.jobs
            .cancel(id, CancelReason::requested("the test"))
            .unwrap();
    }

    /// What dataset `id` holds: the dataset, and its frames' records.
    fn dataset(&self, id: &str) -> (Dataset, Vec<tetera_ext_api::data::FrameEntry>) {
        let reader = self.store.read(id.parse().unwrap()).unwrap();
        let frames = reader.frames(0, 100).unwrap();
        (reader.dataset().clone(), frames)
    }
}

/// `json`, an object, as settings.
fn values(json: Json) -> Values {
    match json {
        Json::Object(values) => values,
        other => panic!("settings are an object, not {other}"),
    }
}

/// The job `id` of `jobs`, once it has ended: a panic if it hasn't within the net, in real
/// time, as a clock the test moves may never reach it.
fn ended(jobs: &FakeJobService, id: JobId) -> Job {
    let (net, done) = (Cancel::new(), Cancel::new());
    let watchdog = std::thread::spawn({
        let (net, done) = (net.clone(), done.clone());
        move || {
            if SystemClock::new().wait_for(NET, &done).is_ok() {
                net.cancel();
            }
        }
    });
    let ended = jobs.wait(id, Duration::MAX, &net);
    done.cancel();
    let _ = watchdog.join();
    ended.unwrap_or_else(|e| panic!("job {id} didn't end: {e}"))
}

/// What a job that failed says: its error's kind, and its words.
fn failed(job: &Job) -> (ErrorKind, &str) {
    let error = job
        .error
        .as_ref()
        .unwrap_or_else(|| panic!("no error: {job:?}"));
    (error.kind, error.message.as_str())
}

/// The output of a job that succeeded.
fn output(job: &Job) -> &Json {
    assert_eq!(job.state, JobState::Succeeded, "{job:?}");
    &job.result.as_ref().unwrap().output
}

#[test]
fn its_workflows_panels_and_card_types_are_registered_as_its_manifest_provides() {
    let bench = Bench::new();
    let ids: Vec<&str> = bench.module.workflows().map(|w| w.id.as_str()).collect();
    assert_eq!(ids, WORKFLOWS);
    let stack = bench.registrar.workflows().get("stack").unwrap();
    assert_eq!(stack.item.descriptor().name, "Z-stack");
    let schema = &stack.item.descriptor().settings;
    assert_eq!(schema.version, 1);
    assert_eq!(
        schema.defaults,
        values(json!({ "frames": 3, "step_um": 2.0 }))
    );
    assert_eq!(
        bench.registrar.panels().get(STACK).unwrap().item.thing,
        "stack"
    );
    let card = &bench.registrar.card_types().get(STACK).unwrap().item;
    assert_eq!(card.workflow.as_deref(), Some("stack"));
    // A manifest that provides otherwise refuses it, saying what differs.
    let mut other = provides();
    other.workflows.retain(|id| id != "fibs");
    other.panels.clear();
    let e = bench.module.check(&other).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert!(
        e.message()
            .contains("doesn't register what its manifest provides"),
        "{e}"
    );
    assert!(
        e.message().contains("fibs") && e.message().contains(STACK),
        "{e}"
    );
}

#[test]
fn each_call_reaches_the_instrument_and_its_answer_the_workflow() {
    let bench = Bench::new();
    let job = bench.run("each", json!({}));
    let seen = output(&job);
    // How the instrument was, then what each call made of it.
    let before = &seen["before"];
    assert_eq!(before["position"], json!([0.0, 0.0, 0.0]));
    assert_eq!(
        before["travel"],
        json!([[0.0, 100_000.0], [0.0, 75_000.0], [0.0, 10_000.0]])
    );
    assert_eq!(before["camera"]["streaming"], false);
    assert_eq!(
        before["lights"],
        json!([
            { "channel": "transmitted", "on": false, "level": 0.0 },
            { "channel": "reflected", "on": false, "level": 0.0 },
        ])
    );
    assert!(
        before["objective"]["magnification"].as_f64().unwrap() > 0.0,
        "{seen}"
    );
    assert_eq!(seen["to"], json!([1_000.0, 2_000.0, 300.0]));
    assert_eq!(seen["by"], json!([500.0, 2_000.0, 300.0]));
    assert_eq!(
        seen["light"],
        json!({ "channel": "transmitted", "on": true, "level": 0.25 })
    );
    assert_eq!(seen["camera"]["exposure_ms"], 4.0);
    let frame = &seen["frame"];
    assert_eq!(
        (&frame["raw"], &frame["shape"], &frame["dtype"]),
        (&json!("RGGB"), &json!([480, 640]), &json!("uint16")),
        "the camera's 12-bit mosaic, lent as it is: {frame}"
    );
    assert_eq!(frame["exposure_ms"], 4.0);
    assert_eq!(frame["position"], json!([500.0, 2_000.0, 300.0]));
    assert_eq!(seen["added"], 0);
    assert_eq!(seen["after"]["position"], json!([500.0, 2_000.0, 300.0]));
    assert_eq!(seen["after"]["lights"][0]["on"], true);
    assert_eq!(
        seen["refused"],
        json!({
            "kind": "not_found",
            "message": "there is no light `infrared`: there are `transmitted`, `reflected`",
        })
    );
    // Its dataset, written with what the instrument was as the frame was taken.
    let made = &seen["made"];
    assert_eq!(made["frames"], 1);
    let (dataset, frames) = bench.dataset(made["id"].as_str().unwrap());
    assert_eq!(
        (dataset.kind, dataset.state, dataset.frames, dataset.planned),
        (DatasetKind::Capture, DatasetState::Complete, 1, Some(1))
    );
    assert_eq!(dataset.workflow.as_deref(), Some("each"));
    let record = &frames[0].record;
    assert_eq!(record.name.as_deref(), Some("first"));
    let at = StagePos::new(Um(500.0), Um(2_000.0), Um(300.0));
    assert_eq!(record.stage, Some(at));
    assert_eq!(frames[0].meta.exposure, Duration::from_millis(4));
    // The job's: its dataset, its summary, its log.
    let result = job.result.as_ref().unwrap();
    assert_eq!(result.datasets, [dataset.id.uuid()]);
    assert_eq!(result.summary, "Each call finished");
    let log = bench.log.messages();
    assert!(log.iter().any(|m| m.contains("All is well")), "{log:?}");
    assert!(log.iter().any(|m| m.contains("Too dark")), "{log:?}");
}

/// A Python workflow writes an artifact in parts as a Rust one does (P4.11, ADR-0047): its
/// parts in base64, one refused, one artifact abandoned and one left open, the one finished
/// read back; and the one left open is abandoned as the run ends, before its dataset is
/// finished, which it couldn't be otherwise.
#[test]
fn an_artifact_in_parts_is_written_and_read_back_and_one_left_open_abandoned_first() {
    let bench = Bench::new();
    let job = bench.run("parts", json!({}));
    let seen = output(&job);
    assert_eq!(seen["twice"]["kind"], "invalid_argument", "{seen}");
    let twice = seen["twice"]["message"].as_str().unwrap();
    assert!(
        twice.contains("is written already, whatever its case"),
        "{twice}"
    );
    let made = &seen["made"];
    assert_eq!(
        (
            &made["name"],
            &made["folder"],
            &made["count"],
            &made["bytes"]
        ),
        (
            &json!("mosaic.dzi"),
            &json!("mosaic_files"),
            &json!(3),
            &json!(17)
        )
    );
    assert_eq!(
        seen["listed"],
        json!([
            { "name": "mosaic_files/0/0_0.jpeg", "bytes": 3 },
            { "name": "mosaic_files/1/1_0.jpeg", "bytes": 8 },
        ]),
        "from the second, in the order written"
    );
    assert_eq!(seen["top"], "top", "found whatever its case");
    assert_eq!(seen["none"]["kind"], "not_found", "{seen}");
    assert_eq!(seen["left"], 1);

    // The dataset finished as the run succeeded, holding no frames and the pyramid alone.
    let (dataset, frames) = bench.dataset(made["dataset"].as_str().unwrap());
    assert_eq!(
        (dataset.kind, dataset.state, frames.len()),
        (DatasetKind::Scan, DatasetState::Complete, 0)
    );
    let reader = bench.store.read(dataset.id).unwrap();
    let names: Vec<String> = (reader.artifacts().unwrap().into_iter())
        .map(|a| a.name)
        .collect();
    assert_eq!(names, ["mosaic.dzi"]);
    let parts = reader.parts().unwrap();
    assert_eq!(parts.len(), 1);
    let id = parts[0].artifact.id;
    assert_eq!(made["id"], json!(id));
    assert_eq!(reader.artifact_bytes(id).unwrap(), b"<Image/>");
    let tile = reader.artifact_part(id, "mosaic_files/1/1_0.jpeg").unwrap();
    assert_eq!(tile, b"tile two");
    // The job's: the dataset, and the artifact it finished.
    let result = job.result.as_ref().unwrap();
    assert_eq!(result.datasets, [dataset.id.uuid()]);
    assert_eq!(result.artifacts, [id.uuid()]);
}

#[test]
fn a_run_has_a_worker_of_its_own_which_ends_with_it() {
    let bench = Bench::new();
    let first = output(&bench.run("each", json!({})))["worker"]
        .as_u64()
        .unwrap() as u32;
    let second = output(&bench.run("each", json!({})))["worker"]
        .as_u64()
        .unwrap() as u32;
    let module = bench.module.worker().unwrap();
    assert!(first != module && second != module && first != second);
    assert!(ends(first) && ends(second), "a run's worker outlives it");
    // The module's own stays, for its nodes.
    assert_eq!(bench.module.worker(), Some(module));
}

#[test]
fn frames_are_lent_until_they_go_and_only_so_many() {
    let bench = Bench::new();
    let seen = output(&bench.run("frames", json!({}))).clone();
    assert_eq!(
        seen["busy"],
        json!({
            "kind": "busy",
            "message": "8 frames are lent already: release one before taking another",
            "kept": 8,
        })
    );
    assert_eq!(
        seen["unsaid"],
        json!({
            "kind": "invalid_argument",
            "message": "there is no dataset to add a frame to: say one with `dataset` first",
        })
    );
    assert_eq!(seen["kept"], 8);
}

#[test]
fn without_the_permission_the_instrument_isnt_lent() {
    // A module never given a permission has none, and one given another has only that.
    for permissions in [None, Some(&[Permission::Gpu][..])] {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let (_, devices) = fakes(&clock, Pace::Instant);
        let bench = Bench::of(&clock, devices, permissions, &settings());
        let job = bench.run("each", json!({}));
        assert_eq!(job.state, JobState::Failed, "given {permissions:?}");
        assert_eq!(
            failed(&job),
            (
                ErrorKind::InvalidArgument,
                "the instrument isn't lent: the manifest doesn't name the `instrument` permission"
            )
        );
        // What isn't the instrument's it may do.
        let job = bench.run("fails", json!({}));
        assert_eq!(failed(&job), (ErrorKind::Hardware, "the lamp is out"));
    }
}

#[test]
fn what_goes_wrong_in_it_is_its_runs_error_of_its_kind() {
    let bench = Bench::new();
    let job = bench.run(
        "fails",
        json!({ "kind": "busy", "words": "every lamp is in use" }),
    );
    assert_eq!(job.state, JobState::Failed);
    assert_eq!(failed(&job), (ErrorKind::Busy, "every lamp is in use"));
    let job = bench.run("oops", json!({}));
    assert_eq!(
        failed(&job),
        (ErrorKind::Internal, "ZeroDivisionError: division by zero")
    );
    // A workflow that says it was cancelled, when it wasn't, is wrong.
    let job = bench.run("fibs", json!({}));
    assert_eq!(job.state, JobState::Failed);
    assert_eq!(
        failed(&job),
        (
            ErrorKind::Internal,
            "`fibs` says it was cancelled, and it wasn't: it was not"
        )
    );
}

#[test]
fn bad_settings_are_refused_before_a_run_and_by_one() {
    let bench = Bench::new();
    let request =
        Request::new("stack", bench.project, "test").with_settings(values(json!({ "frames": 0 })));
    let e = run::submit(&bench.jobs, &bench.instrument, request).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert!(e.to_string().contains("frames"), "{e}");
    // The worker checks them again, as a run is asked for: a port beyond any is refused there
    // only if the host let it by, which it doesn't.
    let request = Request::new("obeys", bench.project, "test")
        .with_settings(values(json!({ "port": 70_000 })));
    assert!(run::submit(&bench.jobs, &bench.instrument, request).is_err());
}

#[test]
fn cancelled_its_next_call_raises_and_it_ends() {
    let bench = Bench::new();
    let (listener, port) = listener();
    let job = bench.submit("obeys", json!({ "port": port }));
    let (_told, pid) = told(listener);
    bench.cancel(job.id);
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Cancelled, "{job:?}");
    // Its own end, not its grace's.
    assert_eq!(
        failed(&job),
        (ErrorKind::Cancelled, "cancelled by the test")
    );
    assert!(ends(pid), "a cancelled run's worker outlives it");
}

#[test]
fn a_move_under_way_is_halted_by_a_cancel() {
    let manual = Arc::new(ManualClock::default());
    let clock: Arc<dyn Clock> = manual.clone();
    let (stage, devices) = fakes(&clock, Pace::Timed);
    let bench = Bench::of(&clock, devices, LENT, &settings());
    let events = stage.subscribe();
    let job = bench.submit("moves", json!({ "x_um": 50_000.0 }));
    // Once it moves, and waits on the clock for the stage to arrive, 5 s away at 10 mm/s.
    loop {
        match events.recv_timeout(NET) {
            Ok(StageEvent::State {
                state: StageState::Moving,
                ..
            }) => break,
            Ok(_) => {}
            Err(e) => panic!("the stage didn't move: {e}"),
        }
    }
    let waiting = manual.waiting();
    assert!(waiting >= 1 || manual.wait_for_waiters(1, NET));
    manual.advance(Duration::from_secs(1));
    bench.cancel(job.id);
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Cancelled, "{job:?}");
    assert_eq!(
        failed(&job),
        (ErrorKind::Cancelled, "cancelled by the test")
    );
    let still = stage.reading().unwrap();
    assert_eq!(still.state, StageState::Idle, "halted, not in alarm");
    let x = still.position.x.0;
    assert!(0.0 < x && x < 50_000.0, "halted on its way, at x {x} µm");
}

/// Runs the workflow `id`, which tells the test it runs and then goes on whatever its cancel,
/// on a clock the test moves: cancelled, it is stopped once its grace has passed on the clock,
/// and its worker with it.
fn stopped_after_its_grace(id: &str) {
    let manual = Arc::new(ManualClock::default());
    let clock: Arc<dyn Clock> = manual.clone();
    let (_, devices) = fakes(&clock, Pace::Instant);
    let bench = Bench::of(&clock, devices, LENT, &settings());
    let (listener, port) = listener();
    let job = bench.submit(id, json!({ "port": port }));
    let (_told, pid) = told(listener);
    let before = manual.waiting();
    bench.cancel(job.id);
    // The run's grace, on the clock: not yet passed, the worker goes on.
    assert!(manual.wait_for_waiters(before + 1, NET), "no grace is kept");
    manual.advance(Settings::default().grace - Duration::from_millis(1));
    assert!(super::ends::runs(pid), "stopped before its grace passed");
    manual.advance(Duration::from_millis(1));
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Cancelled, "{job:?}");
    assert_eq!(
        failed(&job),
        (
            ErrorKind::Cancelled,
            &*format!("`{id}` was cancelled, and was stopped: it still ran 10 s later")
        )
    );
    assert!(ends(pid), "a stopped run's worker outlives it");
}

#[test]
fn one_that_goes_on_after_a_cancel_is_stopped_with_its_worker() {
    // One that makes calls, and catches what each raises.
    stopped_after_its_grace("deaf");
    // One that makes none.
    stopped_after_its_grace("sleeps");
}

#[test]
fn cancelled_while_its_worker_starts_it_is_stopped_at_once() {
    // On a clock that moves only when the test moves it: at once is without its grace.
    let manual = Arc::new(ManualClock::default());
    let clock: Arc<dyn Clock> = manual.clone();
    let (_, devices) = fakes(&clock, Pace::Instant);
    let bench = Bench::of(&clock, devices, LENT, &settings());
    let (listener, port) = listener();
    bench.package.hold(port);
    let job = bench.submit("blocks", json!({}));
    let (_told, pid) = told(listener);
    bench.cancel(job.id);
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Cancelled, "{job:?}");
    assert_eq!(
        failed(&job),
        (ErrorKind::Cancelled, "cancelled by the test")
    );
    assert!(ends(pid), "a worker stopped as it started outlives its run");
    // None of the workflow's own ran.
    assert!(
        bench
            .store
            .list(&Default::default())
            .unwrap()
            .datasets
            .is_empty()
    );
    bench.package.release();
    let job = bench.run("fails", json!({}));
    assert_eq!(failed(&job), (ErrorKind::Hardware, "the lamp is out"));
}

#[test]
fn a_run_whose_worker_describes_its_workflow_otherwise_fails() {
    let bench = Bench::new();
    bench.package.change();
    let job = bench.run("stack", json!({}));
    assert_eq!(
        failed(&job),
        (
            ErrorKind::Internal,
            "extension `fixture.nodes`'s worker, started for `stack`, describes it otherwise \
             than its module did as it was loaded"
        )
    );
    assert!(
        bench
            .store
            .list(&Default::default())
            .unwrap()
            .datasets
            .is_empty()
    );
}

#[test]
fn a_worker_killed_mid_run_fails_its_job_and_the_next_runs() {
    let bench = Bench::new();
    let (listener, port) = listener();
    let job = bench.submit("blocks", json!({ "port": port }));
    let (_told, pid) = told(listener);
    kill(pid);
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Failed, "{job:?}");
    let (kind, words) = failed(&job);
    assert_eq!(kind, ErrorKind::Internal);
    assert!(
        words.starts_with("extension `fixture.nodes`'s worker failed during `blocks`: "),
        "{words}"
    );
    // The dataset it left open is kept, incomplete, saying why.
    let page = bench.store.list(&Default::default()).unwrap();
    let blocked = &page.datasets[0];
    assert_eq!(
        (blocked.state, blocked.frames, blocked.name.as_str()),
        (DatasetState::Incomplete, 1, "Blocked")
    );
    assert!(
        blocked.reason.as_deref().unwrap().contains(words),
        "{blocked:?}"
    );
    // The host goes on, and so does the module's own worker.
    assert_eq!(bench.run("each", json!({})).state, JobState::Succeeded);
    bench.module.ping().unwrap();
}

#[test]
fn a_worker_that_ends_mid_run_fails_its_job_saying_how() {
    let bench = Bench::new();
    let job = bench.run("exits", json!({}));
    assert_eq!(job.state, JobState::Failed, "{job:?}");
    let (kind, words) = failed(&job);
    assert_eq!(kind, ErrorKind::Internal);
    assert!(
        words.starts_with("extension `fixture.nodes`'s worker failed during `exits`: ")
            && words.contains('7'),
        "{words}"
    );
}

#[test]
fn a_stack_on_the_simulators_stage_and_camera_is_written_as_a_dataset() {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let stage = VirtualStage::new(clock.clone(), VirtualStageConfig::default()).unwrap();
    let stage = Arc::new(stage);
    let camera = VirtualCamera::new(
        clock.clone(),
        SimRig::stage(stage.clone()),
        &SimCameraSettings::default(),
    );
    let devices = Devices::new()
        .with(Device::Stage(stage.clone()))
        .with(Device::Camera(Arc::new(camera.unwrap())));
    let bench = Bench::of(&clock, devices, LENT, &settings());
    let start = stage.reading().unwrap().position;
    let job = bench.run("stack", json!({ "frames": 3, "step_um": 2.0 }));
    let made = output(&job);
    assert_eq!(made["frames"], 3);
    assert_eq!(job.result.as_ref().unwrap().summary, "Took 3 frames");
    let (dataset, frames) = bench.dataset(made["dataset"].as_str().unwrap());
    assert_eq!(
        (dataset.kind, dataset.state, dataset.frames, dataset.planned),
        (DatasetKind::Stack, DatasetState::Complete, 3, Some(3))
    );
    for (i, frame) in frames.iter().enumerate() {
        let plane = frame.record.place.plane.as_ref().unwrap();
        assert_eq!((plane.index, plane.offset), (i as u32, Um(2.0 * i as f64)));
        let z = frame.record.stage.unwrap().z.0;
        assert!(
            (z - (start.z.0 + 2.0 * i as f64)).abs() < 0.5,
            "frame {i} at z {z} µm"
        );
    }
    // And the stage back where it began.
    let back = stage.reading().unwrap().position;
    assert!(
        (back.z.0 - start.z.0).abs() < 0.5,
        "{back:?} after {start:?}"
    );
}
