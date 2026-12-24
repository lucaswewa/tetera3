//! `spiral_scan` on the HAL's fakes, on a manual clock. Each frame takes its exposure on the
//! clock, which each test moves itself once the snap is waiting, so every frame, fault and
//! cancel lands where the test puts it. The fake stage moves at once, unless a test gives
//! it one that takes its time.

mod common;

use common::{SAFETY, installed, its_dataset, output, points, read, values};
use ext_spiral_scan::ID;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_ext_api::core::{Cancel, Error, ErrorKind, Result, StagePos, Um};
use tetera_ext_api::data::{DatasetKind, DatasetState, Place};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::camera::CameraFault;
use tetera_ext_api::hal::fake::stage::{FakeStage, Pace, StageFault};
use tetera_ext_api::hal::stage::{
    Backlash, Stage, StageCapabilities, StageEvent, StageReading, StageState, Velocity,
};
use tetera_ext_api::job::{CancelReason, Job, JobId, JobService, JobState};
use tetera_ext_api::prelude::Registrar;
use tetera_ext_api::serde_json::{Value, json};
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_api::workflow::{Device, Devices, Instrument, Request, run};

/// The middle of the fake stage's travel, where its spirals fit. Its origin is a corner.
const MIDDLE: StagePos = StagePos::new(Um(50_000.0), Um(37_500.0), Um(5_000.0));

/// How long each of the fake camera's frames is exposed.
const EXPOSURE: Duration = Duration::from_millis(10);

/// The HAL's fakes with `spiral_scan` among their workflows, installed as the server
/// installs it, the camera exposing each frame for [`EXPOSURE`].
struct Bench {
    bench: FakeInstrument,
    registrar: Registrar,
}

impl Bench {
    /// The fakes, the stage at its origin.
    fn new() -> Self {
        let bench = FakeInstrument::new();
        let registrar = installed();
        let workflow = registrar.workflows().get(ID).expect("installed");
        bench.add(workflow.item.clone());
        let mut config = bench.camera.config();
        config.exposure = EXPOSURE;
        bench.camera.configure(&config).unwrap();
        Self { bench, registrar }
    }

    /// The same, the stage in the middle of its travel.
    fn in_the_middle() -> Self {
        let bench = Self::new();
        bench.bench.stage.move_to(MIDDLE, None).unwrap();
        bench.bench.stage.wait(SAFETY, &Cancel::new()).unwrap();
        bench
    }

    /// A run of `spiral_scan` with `settings`.
    fn request(&self, settings: Value) -> Request {
        self.bench.request(ID).with_settings(values(settings))
    }

    /// Submits a run of `spiral_scan` with `settings`.
    fn submit(&self, settings: Value) -> Result<Job> {
        self.bench.submit(self.request(settings))
    }

    /// The instrument, with `stage` in place of the fake's.
    fn with_stage(&self, stage: Arc<dyn Stage>) -> Instrument {
        let devices = Devices::new()
            .with(Device::Stage(stage))
            .with(Device::Camera(self.bench.camera.clone()));
        Instrument::new(
            self.bench.store.clone(),
            self.bench.settings.clone(),
            Arc::new(self.registrar.workflows().clone()),
            self.bench.log.clone(),
        )
        .with_devices(devices)
    }

    /// Steps the clock `by` once `n` waits are on it.
    fn step(&self, n: usize, by: Duration) {
        let clock = &self.bench.clock;
        let waiting = clock.wait_for_waiters(n, SAFETY);
        assert!(waiting, "{n} waits on the clock, not {}", clock.waiting());
        clock.advance(by);
    }

    /// Exposes `n` frames, one after another, each once its snap is waiting.
    fn expose(&self, n: usize) {
        for _ in 0..n {
            self.step(1, EXPOSURE);
        }
    }

    /// The job `id`, once it has ended: a panic if it hasn't in [`SAFETY`], in real time,
    /// as the clock moves only when the test moves it.
    fn wait(&self, id: JobId) -> Job {
        let (net, done) = (Cancel::new(), Cancel::new());
        let watchdog = std::thread::spawn({
            let (net, done) = (net.clone(), done.clone());
            move || {
                let clock = tetera_ext_api::core::SystemClock::new();
                if tetera_ext_api::core::Clock::wait_for(&clock, SAFETY, &done).is_ok() {
                    net.cancel();
                }
            }
        });
        let ended = self.bench.jobs.wait(id, Duration::MAX, &net);
        done.cancel();
        let _ = watchdog.join();
        ended.unwrap_or_else(|e| panic!("job {id} didn't end in {SAFETY:?}: {e}"))
    }

    /// Where the stage is.
    fn here(&self) -> StagePos {
        self.bench.stage.reading().unwrap().position
    }
}

#[test]
fn on_the_defaults_it_takes_each_frame_at_its_point_of_the_spiral_and_goes_back() {
    let bench = Bench::in_the_middle();
    let job = bench.submit(json!({})).unwrap();
    bench.expose(10);
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let took = output(&job);
    assert_eq!(
        (took.frames, took.centre, took.spacing),
        (10, MIDDLE, 250.0)
    );
    let result = job.result.as_ref().unwrap();
    assert_eq!(result.summary, "Took 10 frames along a spiral");
    assert_eq!(its_dataset(&job), took.dataset);
    assert_eq!(bench.here(), MIDDLE, "back in the middle");

    let (dataset, spec, frames) = read(&*bench.bench.store, took.dataset);
    assert_eq!(dataset.kind, DatasetKind::Scan);
    assert_eq!(dataset.state, DatasetState::Complete);
    assert_eq!((dataset.frames, dataset.planned), (10, Some(10)));
    assert_eq!(dataset.workflow.as_deref(), Some(ID));
    assert_eq!(dataset.name, "Spiral scan 1970-01-01 00:00:00 UTC");
    let plan = &spec.metadata["plan"];
    assert_eq!(
        plan,
        &json!({
            "kind": "spiral",
            "centre": { "x": 50_000.0, "y": 37_500.0, "z": 5_000.0 },
            "spacing": 250.0,
            "frames": 10,
        })
    );
    assert_eq!(spec.metadata["settings"]["frames"], 10);
    let expected = points(MIDDLE, 250.0, 10);
    for (index, (frame, at)) in (0_u32..).zip(frames.iter().zip(&expected)) {
        let record = &frame.record;
        assert_eq!(record.place, Place::site(index));
        let name = format!("point {}", index + 1);
        assert_eq!(record.name.as_deref(), Some(name.as_str()));
        let stage = record.stage.expect("where the stage was");
        assert!(
            stage.distance(at).um() < 1e-6,
            "{name}: {stage:?}, not {at:?}"
        );
    }
    // Each a quarter of a millimetre from the last, or nearly, as the spiral curls.
    for pair in expected.windows(2) {
        let apart = pair[0].distance(&pair[1]).um();
        assert!((125.0..=250.0 + 1e-6).contains(&apart), "{apart}");
    }
}

#[test]
fn a_name_and_a_spacing_given_are_kept() {
    let bench = Bench::in_the_middle();
    let given = json!({ "frames": 3, "spacing": 40.5, "name": "Slide 4, around the cell" });
    let job = bench.submit(given).unwrap();
    bench.expose(3);
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let (dataset, spec, frames) = read(&*bench.bench.store, output(&job).dataset);
    assert_eq!(dataset.name, "Slide 4, around the cell");
    assert_eq!(spec.metadata["plan"]["spacing"], 40.5);
    let last = frames[2].record.stage.unwrap();
    let expected = points(MIDDLE, 40.5, 3)[2];
    assert!(last.distance(&expected).um() < 1e-6, "{last:?}");
}

#[test]
fn a_spiral_that_leaves_the_stages_travel_is_refused_before_anything_moves() {
    // From the origin, a corner of the travel.
    let bench = Bench::new();
    let moves = bench.bench.stage.subscribe();
    let job = bench.submit(json!({})).unwrap();
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.as_ref().unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert!(
        (error.message).starts_with("the spiral leaves the stage's travel at frame 2 of 10: x: -"),
        "{}",
        error.message
    );
    assert!(
        error
            .message
            .contains("µm is beyond the stage's travel, 0 to 100000 µm"),
        "{}",
        error.message
    );
    assert_eq!(bench.here(), StagePos::default(), "it didn't move");
    assert!(moves.try_recv().is_err(), "nothing moved");
    let result = job.result.as_ref();
    assert!(result.is_none_or(|r| r.datasets.is_empty()), "{result:?}");
    // And a spiral of one frame, the middle alone, takes it where the stage is.
    let job = bench.submit(json!({ "frames": 1 })).unwrap();
    bench.expose(1);
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    assert_eq!(output(&job).frames, 1);
}

#[test]
fn settings_it_cant_run_with_are_refused_before_a_job_is_queued() {
    let bench = Bench::in_the_middle();
    let refused = |settings: Value, says: &str| {
        let e = bench.submit(settings).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
        assert!(e.message().contains(says), "{e}");
    };
    refused(json!({ "frames": 0 }), "frames: 1 to 10000, not 0");
    refused(json!({ "spacing": 0.0 }), "spacing: 0.1 to 10000 µm, not 0");
    refused(json!({ "name": " leading" }), "name: ");
    refused(json!({ "spacng": 2.0 }), "no setting is named spacng");
    let queued = bench.bench.jobs.list(&Default::default()).unwrap();
    assert!(queued.is_empty(), "{queued:?}");
}

#[test]
fn cancelled_as_it_moves_it_halts_the_stage_and_keeps_its_frames_marked_incomplete() {
    let bench = Bench::new();
    // A stage that takes its time, in the middle.
    let clock = Arc::new(bench.bench.clock.clone());
    let stage = Arc::new(FakeStage::new(clock, Pace::Timed));
    stage.move_to(MIDDLE, None).unwrap();
    bench.bench.clock.advance(Duration::from_secs(60));
    stage.wait(Duration::ZERO, &Cancel::new()).unwrap();
    let instrument = bench.with_stage(stage.clone());
    let request = bench.request(json!({}));
    let job = run::submit(&bench.bench.jobs, &instrument, request).unwrap();
    // The first frame, where the stage is; then the move to the second's point is waiting.
    bench.expose(1);
    bench.step(1, Duration::from_millis(5));
    let reason = CancelReason::requested("test");
    bench.bench.jobs.cancel(job.id, reason).unwrap();
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Cancelled, "{:?}", job.error);
    assert_eq!(job.error.as_ref().unwrap().message, "cancelled by test");
    let (dataset, _, frames) = read(&*bench.bench.store, its_dataset(&job));
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!((frames.len(), dataset.planned), (1, Some(10)));
    assert!(
        (dataset.reason.as_deref()).is_some_and(|r| r.contains("cancelled by test")),
        "{:?}",
        dataset.reason
    );
    // Halted part of the way, with no time passing since.
    let reading = stage.reading().unwrap();
    assert_eq!(reading.state, StageState::Idle);
    let second = points(MIDDLE, 250.0, 2)[1];
    let (gone, left) = (
        reading.position.distance(&MIDDLE).um(),
        reading.position.distance(&second).um(),
    );
    assert!(gone > 0.0 && left > 0.0, "{:?}", reading.position);
}

#[test]
fn a_stage_that_stalls_fails_the_scan_which_keeps_its_frames_marked_incomplete() {
    let bench = Bench::in_the_middle();
    // The first move, to the second frame's point.
    bench.bench.stage.inject(StageFault::Stall);
    let job = bench.submit(json!({})).unwrap();
    bench.expose(1);
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.as_ref().unwrap();
    assert_eq!(error.kind, ErrorKind::Hardware, "{}", error.message);
    let (dataset, _, frames) = read(&*bench.bench.store, its_dataset(&job));
    assert_eq!((dataset.state, frames.len()), (DatasetState::Incomplete, 1));
    assert!(
        (dataset.reason.as_deref()).is_some_and(|r| r.contains("alarm")),
        "{:?}",
        dataset.reason
    );
    let reading = bench.bench.stage.reading().unwrap();
    assert_eq!(
        reading.state,
        StageState::Alarm,
        "left for the user to home"
    );
}

#[test]
fn a_camera_gone_part_way_fails_the_scan_which_keeps_its_frames_marked_incomplete() {
    let bench = Bench::in_the_middle();
    let job = bench.submit(json!({ "frames": 5 })).unwrap();
    bench.expose(2);
    // The third snap is waiting.
    assert!(bench.bench.clock.wait_for_waiters(1, SAFETY));
    bench.bench.camera.inject(CameraFault::Disconnect);
    bench.bench.clock.advance(EXPOSURE);
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Failed);
    assert_eq!(job.error.as_ref().unwrap().kind, ErrorKind::Hardware);
    let (dataset, _, frames) = read(&*bench.bench.store, its_dataset(&job));
    assert_eq!((dataset.state, frames.len()), (DatasetState::Incomplete, 2));
    assert_eq!(bench.here(), points(MIDDLE, 250.0, 3)[2], "where it failed");
}

/// The fake stage, but each wait for a move runs out at once, as a stage that never gets
/// there would: the move keeps going until it is halted.
struct Unending(Arc<FakeStage>);

impl Stage for Unending {
    fn capabilities(&self) -> StageCapabilities {
        self.0.capabilities()
    }

    fn reading(&self) -> Result<StageReading> {
        self.0.reading()
    }

    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        self.0.move_to(target, speed)
    }

    fn jog(&self, velocity: Velocity) -> Result<()> {
        self.0.jog(velocity)
    }

    fn stop_jog(&self) -> Result<()> {
        self.0.stop_jog()
    }

    fn halt(&self) -> Result<()> {
        self.0.halt()
    }

    fn home(&self) -> Result<()> {
        self.0.home()
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        match self.0.reading()?.state {
            StageState::Moving => Err(Error::timeout(format!(
                "the stage didn't get there in {timeout:?}"
            ))),
            _ => self.0.wait(timeout, cancel),
        }
    }

    fn backlash(&self) -> Backlash {
        self.0.backlash()
    }

    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        self.0.set_backlash(backlash)
    }

    fn subscribe(&self) -> Receiver<StageEvent> {
        self.0.subscribe()
    }
}

#[test]
fn a_move_that_never_gets_there_is_halted_and_fails_the_scan() {
    let bench = Bench::new();
    let clock = Arc::new(bench.bench.clock.clone());
    let stage = Arc::new(FakeStage::new(clock, Pace::Timed));
    stage.move_to(MIDDLE, None).unwrap();
    bench.bench.clock.advance(Duration::from_secs(60));
    stage.wait(Duration::ZERO, &Cancel::new()).unwrap();
    let instrument = bench.with_stage(Arc::new(Unending(stage.clone())));
    let request = bench.request(json!({}));
    let job = run::submit(&bench.bench.jobs, &instrument, request).unwrap();
    // The first frame, where the stage is; then the move to the second's point runs out.
    bench.expose(1);
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.as_ref().unwrap();
    assert_eq!(error.kind, ErrorKind::Timeout, "{}", error.message);
    let (dataset, _, frames) = read(&*bench.bench.store, its_dataset(&job));
    assert_eq!((dataset.state, frames.len()), (DatasetState::Incomplete, 1));
    let reading = stage.reading().unwrap();
    assert_eq!(reading.state, StageState::Idle, "halted");
}
