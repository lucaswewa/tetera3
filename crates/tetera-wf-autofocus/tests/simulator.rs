//! The three workflows on the simulator, in the tests' own process (P3.03): the simulated
//! camera streaming its slide on the simulated stage, as the preview's frames, on a
//! `ManualClock` that the test steps a millisecond at a time once every thread that waits on
//! it waits. Autofocus from 50 µm away either way, sweeping and by steps, on a flat slide, a
//! tilted one, and with the focus drifting, and on a stage that sweeps no slower than some
//! speed; each frame of a sweep put where the stage truly was as it was exposed; the stacks'
//! datasets and planes; and each way a run fails putting the stage back, or leaving it where a
//! halt stopped it. No time taken is asserted.

use serde_json::{Value as Json, json};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_ext_api::core::{
    Cancel, Clock, ErrorKind, Frame, Id, ManualClock, MonoTime, StagePos, SystemClock, Um,
};
use tetera_ext_api::data::{Dataset, DatasetKind, DatasetState, MemoryStore, Project, Store};
use tetera_ext_api::hal::camera::{Camera, FrameSink};
use tetera_ext_api::hal::stage::{
    Backlash, Stage, StageCapabilities, StageEvent, StageReading, Velocity,
};
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{CancelReason, Job, JobId, JobService, JobState};
use tetera_ext_api::ui::{MemorySettings, Settings, Values};
use tetera_ext_api::workflow::fake::{FakeFrames, MemoryLog};
use tetera_ext_api::workflow::{Device, Devices, Instrument, Request, run};
use tetera_ext_api::{About, Registrar, extension};
use tetera_imaging::focus::{Measure, sharpness};
use tetera_sim_camera::{CameraFault, Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_sample::{BlobConfig, SpecimenConfig, Surface};
use tetera_sim_stage::{GrblState, VirtualStage, VirtualStageConfig};
use tetera_wf_autofocus::search::{Pass, faster, too_few};
use tetera_wf_autofocus::settings::{AutofocusSettings, VERSION};
use tetera_wf_autofocus::stacks::{SmartTaken, ZStackTaken};
use tetera_wf_autofocus::{AUTOFOCUS, Focus, Mode, SMART_STACK, Z_STACK};

/// How long, in real time, a test waits for the threads to settle, at any one step of the
/// clock, before it fails: long, for a machine that builds while it tests. A run may take
/// far longer in all.
const SAFETY: Duration = Duration::from_secs(120);

/// How long, in real time, a bench that is dropped with a run still going, as when its test
/// failed part-way, steps the clock for the run to end once cancelled.
const WIND_DOWN: Duration = Duration::from_secs(60);

/// The depth of field of the simulator's 10× NA 0.28 on its 2.4 µm sites, µm:
/// `λ n / NA² + n e / (M NA)`.
fn depth_of_field() -> f64 {
    0.55 / (0.28 * 0.28) + 2.4 / (10.0 * 0.28)
}

/// What the camera's sink saw of each frame as it came: its sharpness, and where the stage
/// truly was at the middle of its middle row's exposure, as the stage's plan says.
#[derive(Debug, Clone, Copy)]
struct Seen {
    sharpness: f64,
    /// The stage's z, as its motors had it, continuous.
    true_z: f64,
}

/// The simulator on a ManualClock, the three workflows installed.
struct Bench {
    clock: ManualClock,
    stage: Arc<VirtualStage>,
    camera: Arc<VirtualCamera>,
    seen: Arc<Mutex<Vec<Seen>>>,
    store: Arc<MemoryStore>,
    project: Id<Project>,
    settings: Arc<MemorySettings>,
    /// Taken as the bench drops: dropped once every run has ended, or left, if one won't.
    jobs: Option<FakeJobService>,
    /// The runs submitted.
    submitted: Mutex<Vec<JobId>>,
    instrument: Instrument,
    log: Arc<MemoryLog>,
}

impl Bench {
    /// The stage at `z`, µm, the camera of `camera`'s settings streaming the slide.
    fn new(z: f64, camera: &SimCameraSettings) -> Bench {
        Bench::rigged(starting(z), camera)
    }

    /// The stage made as `config` says, the camera of `camera`'s settings streaming the
    /// slide.
    fn rigged(config: VirtualStageConfig, camera: &SimCameraSettings) -> Bench {
        Bench::made(config, camera, None)
    }

    /// The stage at `z`, µm, sweeping no slower than `slowest` µm/s as the workflows drive it
    /// ([`Unslowed`]), the camera of `camera`'s settings streaming the slide.
    fn unslowed(z: f64, camera: &SimCameraSettings, slowest: f64) -> Bench {
        Bench::made(starting(z), camera, Some(slowest))
    }

    /// The stage made as `config` says, driven as [`Unslowed`] where `slowest` is given, the
    /// camera of `camera`'s settings streaming the slide.
    fn made(config: VirtualStageConfig, camera: &SimCameraSettings, slowest: Option<f64>) -> Bench {
        let clock = ManualClock::default();
        let time: Arc<dyn Clock> = Arc::new(clock.clone());
        let stage = Arc::new(VirtualStage::new(time.clone(), config).unwrap());
        let rig = Rig::stage(stage.clone());
        let camera = Arc::new(VirtualCamera::new(time.clone(), rig, camera).unwrap());
        let frames = Arc::new(FakeFrames::new(time.clone()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        camera.start(recorder(&stage, &frames, &seen)).unwrap();
        let mut registrar = Registrar::new();
        let about = About::new(
            tetera_wf_autofocus::EXTENSION,
            "Autofocus",
            tetera_ext_api::version::version(),
        );
        registrar
            .install(&extension::from_fn(about, tetera_wf_autofocus::register))
            .unwrap();
        let store = Arc::new(MemoryStore::new(time.clone()));
        let project = store.ensure_project("Bench").unwrap().id;
        let driven: Arc<dyn Stage> = match slowest {
            Some(slowest) => Arc::new(Unslowed {
                stage: stage.clone(),
                slowest,
            }),
            None => stage.clone(),
        };
        let devices = Devices::new()
            .with(Device::Stage(driven))
            .with(Device::Camera(camera.clone()));
        let settings = Arc::new(MemorySettings::new());
        let log = Arc::new(MemoryLog::new());
        let instrument = Instrument::new(
            store.clone(),
            settings.clone(),
            Arc::new(registrar.workflows().clone()),
            log.clone(),
        )
        .with_devices(devices)
        .with_frames(frames);
        Bench {
            jobs: Some(FakeJobService::new(time)),
            submitted: Mutex::new(Vec::new()),
            clock,
            stage,
            camera,
            seen,
            store,
            project,
            settings,
            instrument,
            log,
        }
    }

    /// The stage at `z`, µm, the simulator's own camera streaming.
    fn at(z: f64) -> Bench {
        Bench::new(z, &SimCameraSettings::default())
    }

    /// Where the stage says it is, µm.
    fn z(&self) -> f64 {
        self.stage.reading().unwrap().position.z.um()
    }

    /// The stage's z that puts the slide in focus at the sensor's middle now, µm.
    fn in_focus(&self) -> f64 {
        self.camera.truth().unwrap().in_focus_z
    }

    /// Submits workflow `id` with `settings`.
    fn submit(&self, id: &str, settings: Json) -> JobId {
        self.submitted(id, settings).unwrap()
    }

    /// Workflow `id` with `settings`, submitted, or refused.
    fn submitted(&self, id: &str, settings: Json) -> tetera_ext_api::core::Result<JobId> {
        let Json::Object(values) = settings else {
            panic!("settings are an object")
        };
        let request = Request::new(id, self.project, "test").with_settings(values as Values);
        let id = run::submit(self.jobs(), &self.instrument, request)?.id;
        self.submitted.lock().unwrap().push(id);
        Ok(id)
    }

    /// The job service.
    fn jobs(&self) -> &FakeJobService {
        self.jobs
            .as_ref()
            .expect("the job service, until the bench drops")
    }

    /// Workflow `id` with `settings`, run to its end.
    fn run(&self, id: &str, settings: Json) -> Job {
        let job = self.submit(id, settings);
        self.drive(job, |_| false)
    }

    /// The threads that wait on the clock while nothing happens: the camera's stream, job
    /// `id` while it runs, and the stage's motion while it moves. None of `id` once it has
    /// ended, and its end.
    fn waits(&self, id: JobId) -> (usize, Option<Job>) {
        let job = self.jobs().get(id).unwrap();
        if job.state.is_ended() {
            return (0, Some(job));
        }
        let moving = !matches!(self.stage.grbl_state(), GrblState::Idle | GrblState::Alarm);
        let n = usize::from(self.camera.is_streaming())
            + usize::from(job.state == JobState::Running)
            + usize::from(moving);
        (n, None)
    }

    /// Steps the clock a millisecond at a time, each step once every thread that waits on it
    /// waits, until job `id` ends: its end. `meanwhile` is asked at each step, and stops
    /// asking once it says it is done.
    fn drive(&self, id: JobId, mut meanwhile: impl FnMut(&Bench) -> bool) -> Job {
        let net = SystemClock::new();
        let mut asking = true;
        loop {
            let deadline = net.now().saturating_add(SAFETY);
            if let Some(job) = self.settle(id, &net, deadline) {
                return job;
            }
            if asking {
                asking = !meanwhile(self);
            }
            self.clock.advance(Duration::from_millis(1));
        }
    }

    /// Waits until every thread that waits on the clock while nothing happens waits, failing
    /// past the real time `deadline` on `net`; or until job `id` has ended: then its end.
    fn settle(&self, id: JobId, net: &SystemClock, deadline: MonoTime) -> Option<Job> {
        loop {
            let (n, ended) = self.waits(id);
            if ended.is_some() {
                return ended;
            }
            let waiting = self.clock.waiting();
            if waiting == n {
                return None;
            }
            assert!(
                net.now() < deadline,
                "{n} waits on the clock, not {waiting}, at {:?}",
                self.clock.now()
            );
            if waiting < n {
                // Until another waits; and at least every 5 ms of real time, to see whether
                // the job has ended, which no wait tells.
                self.clock.wait_for_waiters(n, Duration::from_millis(5));
            } else {
                std::thread::yield_now();
            }
        }
    }

    /// Cancels job `id` if it hasn't ended, and steps the clock until it has, by the real
    /// time `deadline` on `net`, as [`Bench::drive`] does, but never failing: whether it
    /// ended.
    fn wind_down(&self, id: JobId, net: &SystemClock, deadline: MonoTime) -> bool {
        let jobs = self.jobs();
        match jobs.get(id) {
            Ok(job) if !job.state.is_ended() => {
                let _ = jobs.cancel(id, CancelReason::requested("the test's end"));
            }
            _ => return true,
        }
        loop {
            let (n, ended) = self.waits(id);
            if ended.is_some() {
                return true;
            }
            if net.now() >= deadline {
                return false;
            }
            let waiting = self.clock.waiting();
            if waiting == n {
                self.clock.advance(Duration::from_millis(1));
            } else if waiting < n {
                self.clock.wait_for_waiters(n, Duration::from_millis(5));
            } else {
                std::thread::yield_now();
            }
        }
    }

    /// A run of `id` that succeeded: its output.
    fn output(&self, id: &str, settings: Json) -> Json {
        let job = self.run(id, settings);
        assert_eq!(
            job.state,
            JobState::Succeeded,
            "{id}: {:?}\n{}",
            job.error,
            self.said()
        );
        job.result.unwrap().output
    }

    /// Autofocus with `settings`, which succeeded: what it found.
    fn focus(&self, settings: Json) -> Focus {
        serde_json::from_value(self.output(AUTOFOCUS, settings)).unwrap()
    }

    /// A dataset and its frames' records' stage z and plane, in the order written.
    fn planes(&self, dataset: Id<Dataset>) -> (Dataset, Vec<(f64, u32, f64)>) {
        let reader = self.store.read(dataset).unwrap();
        let entries = reader.frames(0, 10_000).unwrap();
        let planes = (entries.iter())
            .map(|e| {
                let plane = e.record.place.plane.expect("a stack's frame has a plane");
                let z = e.record.stage.expect("the stage's position").z.um();
                (z, plane.index, plane.offset.um())
            })
            .collect();
        (reader.dataset().clone(), planes)
    }

    /// What the log says, as one text.
    fn said(&self) -> String {
        self.log.messages().join("\n")
    }
}

impl Drop for Bench {
    /// A run still going, as when its test failed part-way, is cancelled and stepped to its
    /// end, so that it puts the stage back and its thread ends: the job service waits for
    /// its threads as it drops, and a run waiting on a clock that nobody steps would never
    /// end. One that won't end within [`WIND_DOWN`] is left, with the service, so that the
    /// test fails rather than hangs.
    fn drop(&mut self) {
        let ids = match self.submitted.lock() {
            Ok(ids) => ids.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let net = SystemClock::new();
        let deadline = net.now().saturating_add(WIND_DOWN);
        // Each run wound down, even after one that won't end.
        let mut ended = true;
        for id in ids {
            ended &= self.wind_down(id, &net, deadline);
        }
        if !ended {
            std::mem::forget(self.jobs.take());
        }
    }
}

/// The simulator's stage as a stage that goes no slower than `slowest` µm/s drives it: a move
/// asked to go more slowly goes at that, as grblHAL's simulator's moves go no slower than
/// about 120 µm/s; all else the simulator's own.
struct Unslowed {
    stage: Arc<VirtualStage>,
    slowest: f64,
}

impl Stage for Unslowed {
    fn capabilities(&self) -> StageCapabilities {
        self.stage.capabilities()
    }

    fn reading(&self) -> tetera_ext_api::core::Result<StageReading> {
        self.stage.reading()
    }

    fn move_to(&self, target: StagePos, speed: Option<f64>) -> tetera_ext_api::core::Result<()> {
        self.stage
            .move_to(target, speed.map(|s| s.max(self.slowest)))
    }

    fn jog(&self, velocity: Velocity) -> tetera_ext_api::core::Result<()> {
        self.stage.jog(velocity)
    }

    fn stop_jog(&self) -> tetera_ext_api::core::Result<()> {
        self.stage.stop_jog()
    }

    fn halt(&self) -> tetera_ext_api::core::Result<()> {
        self.stage.halt()
    }

    fn home(&self) -> tetera_ext_api::core::Result<()> {
        self.stage.home()
    }

    fn wait(
        &self,
        timeout: Duration,
        cancel: &Cancel,
    ) -> tetera_ext_api::core::Result<StageReading> {
        self.stage.wait(timeout, cancel)
    }

    fn backlash(&self) -> Backlash {
        self.stage.backlash()
    }

    fn set_backlash(&self, backlash: Backlash) -> tetera_ext_api::core::Result<()> {
        self.stage.set_backlash(backlash)
    }

    fn subscribe(&self) -> Receiver<StageEvent> {
        self.stage.subscribe()
    }
}

/// The camera's sink: each frame's sharpness and where the stage truly was as it was
/// exposed, reckoned from the frame's own timing and the stage's plan, then the frame on to
/// the preview's frames.
fn recorder(
    stage: &Arc<VirtualStage>,
    frames: &Arc<FakeFrames>,
    seen: &Arc<Mutex<Vec<Seen>>>,
) -> Arc<dyn FrameSink> {
    let (stage, frames, seen) = (stage.clone(), frames.clone(), seen.clone());
    Arc::new(move |frame: Frame| {
        let meta = frame.meta();
        let rows = frame.layout().height;
        // The middle row's exposure, the middle of it, from the first row's start.
        let line = meta.line_time.unwrap_or_default().as_secs_f64();
        let middle = line * f64::from(rows - 1) / 2.0 + meta.exposure.as_secs_f64() / 2.0;
        let t: MonoTime =
            (meta.exposure_start.mono).saturating_add(Duration::from_secs_f64(middle));
        let true_z = stage.truth_at(t).position.z.um();
        let sharpness = sharpness(&frame, Measure::NormalisedVariance).unwrap();
        seen.lock().unwrap().push(Seen { sharpness, true_z });
        frames.push(frame);
    })
}

/// The simulated stage as it is made, at `z`, µm: on one of its whole steps, 0.3125 µm
/// apart, as it would snap it to one.
fn starting(z: f64) -> VirtualStageConfig {
    assert_eq!((z / 0.3125).fract(), 0.0, "{z} µm isn't on a whole step");
    VirtualStageConfig {
        start: StagePos {
            x: Um(0.0),
            y: Um(0.0),
            z: Um(z),
        },
        starts_in_alarm: false,
        ..VirtualStageConfig::default()
    }
}

/// A smaller camera, of the same sites and optics, for the tests whose point isn't the
/// defaults: a sixth of the pixels to draw.
fn small() -> SimCameraSettings {
    SimCameraSettings {
        width: 640,
        height: 480,
        ..SimCameraSettings::default()
    }
}

/// Asserts that the stage is within half the depth of field of the focus.
fn in_focus(bench: &Bench, said: &str) {
    let (z, focus) = (bench.z(), bench.in_focus());
    let off = z - focus;
    assert!(
        off.abs() <= depth_of_field() / 2.0,
        "{said}: the stage at {z:.2} µm, {off:+.2} µm from the focus at {focus:.2} µm"
    );
}

#[test]
fn autofocus_on_its_defaults_finds_focus_from_50_um_either_side() {
    for start in [50.0, -50.0] {
        let bench = Bench::at(start);
        let focus = bench.focus(json!({}));
        assert_eq!(focus.mode, Mode::Fast, "it sweeps while the camera streams");
        in_focus(&bench, &format!("from {start} µm"));
        let z = focus.z_um.unwrap();
        assert!(
            (bench.z() - z).abs() <= 0.3125,
            "at the focus it found, {z}"
        );
        assert_eq!(focus.start_um, start);
        // Its curve: the coarse sweep through 120 µm, frames 4 µm apart, then the fine one.
        let coarse = focus.of(Pass::Coarse);
        let fine = focus.of(Pass::Fine);
        assert!(coarse.len() >= 25, "{} coarse frames", coarse.len());
        assert!(fine.len() >= 15, "{} fine frames", fine.len());
        let first = coarse.first().unwrap().0;
        let last = coarse.last().unwrap().0;
        assert!(
            first < start - 50.0 && last > start + 50.0,
            "{first} to {last}"
        );
        assert!(coarse.windows(2).all(|w| w[1].0 > w[0].0), "rising");
        assert!(focus.rise > 0.1, "{}", focus.rise);
        // The stage kept to the speed each sweep asked, so none went faster: no pass stepped.
        let sweeps = &focus.sweeps;
        assert!(
            (sweeps.iter()).all(|s| !faster(s.took_s, s.planned_s)),
            "{sweeps:?}"
        );
        assert!(focus.stepped.is_empty(), "{sweeps:?}");
        let summary = bench.said();
        assert!(summary.contains("in focus at"), "{summary}");
    }
}

#[test]
fn autofocus_by_steps_finds_focus_from_50_um_either_side() {
    for start in [50.0, -50.0] {
        let bench = Bench::new(start, &small());
        let focus = bench.focus(json!({"mode": "looping"}));
        assert_eq!(focus.mode, Mode::Looping);
        in_focus(&bench, &format!("from {start} µm, by steps"));
        // ±60 µm in steps of 4, then ±12 in steps of 1, each still.
        assert_eq!(focus.of(Pass::Coarse).len(), 31);
        assert!(focus.of(Pass::Fine).len() >= 20);
    }
}

#[test]
fn autofocus_finds_focus_on_a_tilted_slide_and_while_the_focus_drifts() {
    // A slope of 10 µm a mm across the field: 1.9 µm from its middle to its edges.
    let tilted = SimCameraSettings {
        specimen: SpecimenConfig::Blobs(BlobConfig {
            surface: Surface {
                tilt: [10.0, 4.0],
                ..Surface::FLAT
            },
            ..BlobConfig::default()
        }),
        ..SimCameraSettings::default()
    };
    let bench = Bench::new(40.0, &tilted);
    bench.focus(json!({}));
    in_focus(&bench, "on a tilted slide");
    // The focus rising 10 µm a minute, the fastest P3.08's drift goes: a sixth of a µm a
    // second, through the run.
    let drifting = SimCameraSettings {
        focus_drift_um_min: 10.0,
        ..small()
    };
    let bench = Bench::new(-45.0, &drifting);
    let focus = bench.focus(json!({}));
    let drift = bench.camera.truth().unwrap().focus_drift;
    assert!(drift > 0.5, "it drifted {drift} µm while it ran");
    in_focus(&bench, "while the focus drifts");
    assert!(focus.z_um.is_some());
}

#[test]
fn autofocus_steps_a_pass_whose_stage_sweeps_faster_than_asked_and_finds_focus() {
    // The stage going no slower than 90 µm/s, where grblHAL's simulator goes no slower than
    // about 120. Asked for 60 µm/s through the range, as the camera's 15 frames a second ask
    // for on the defaults, the coarse sweep sees about 20 of its 30 frames, enough. Asked for
    // 15 about its focus, the fine one sees a few of its 24, in a fraction of the time it
    // planned, and the fine pass steps instead. No slower than 240, the coarse pass steps too.
    // From 30 µm out, so that the fine pass lies wholly within the range.
    for (slowest, stepped) in [
        (90.0, vec![Pass::Fine]),
        (240.0, vec![Pass::Coarse, Pass::Fine]),
    ] {
        let bench = Bench::unslowed(30.0, &small(), slowest);
        let focus = bench.focus(json!({}));
        let said = format!("no slower than {slowest} µm/s");
        assert_eq!(focus.mode, Mode::Fast, "{said}");
        in_focus(&bench, &said);
        let sweeps = &focus.sweeps;
        assert_eq!(focus.stepped, stepped, "{said}: {sweeps:?}");
        assert_eq!(
            sweeps.len(),
            2,
            "{said}: a sweep a pass, none again: {sweeps:?}"
        );
        for s in sweeps.iter().filter(|s| focus.stepped.contains(&s.pass)) {
            assert!(too_few(s.seen, s.planned), "{said}: {s:?}");
            assert!(faster(s.took_s, s.planned_s), "{said}: {s:?}");
        }
        // The fine pass's samples are its steps': ±12 µm a micrometre apart, each still.
        assert_eq!(focus.of(Pass::Fine).len(), 25, "{said}");
        let coarse = focus.of(Pass::Coarse).len();
        match focus.stepped.contains(&Pass::Coarse) {
            true => assert_eq!(coarse, 31, "{said}"),
            false => assert!(!too_few(coarse, 30), "{said}: {coarse} coarse frames"),
        }
        let log = bench.said();
        assert!(
            log.contains("stepped as the stage swept faster than asked"),
            "{said}: {log}"
        );
    }
}

#[test]
fn autofocus_sweeps_a_step_for_each_frame_as_frames_come_when_most_are_lost() {
    // Two of every three frames lost, as a camera that can't make them as fast loses them:
    // a frame every 200 ms of the clock, not every 67.
    let bench = Bench::new(-30.0, &small());
    let id = bench.submit(AUTOFOCUS, json!({}));
    let mut delivered = 0;
    let job = bench.drive(id, |b| {
        let seen = b.seen.lock().unwrap().len();
        if seen > delivered {
            delivered = seen;
            b.camera.inject(CameraFault::DropFrames(2));
        }
        false
    });
    assert_eq!(
        job.state,
        JobState::Succeeded,
        "{:?}\n{}",
        job.error,
        bench.said()
    );
    let focus: Focus = serde_json::from_value(job.result.unwrap().output).unwrap();
    assert_eq!(focus.mode, Mode::Fast);
    in_focus(&bench, "with two frames in three lost");
    // The sweep a third as fast, so a frame a step still: about 30 through the coarse
    // range, 4 µm apart.
    let coarse = focus.of(Pass::Coarse);
    assert!(
        coarse.len() >= 25,
        "{} coarse frames: {coarse:?}",
        coarse.len()
    );
    assert!(
        coarse.windows(2).all(|w| w[1].0 - w[0].0 < 6.0),
        "{coarse:?}"
    );
    assert!(focus.stepped.is_empty(), "{:?}", focus.sweeps);
}

#[test]
fn autofocus_takes_up_the_stages_play_and_leaves_its_carriage_in_focus() {
    // 6 µm of play in z: turned back, the motor turns 6 µm before the carriage follows, and
    // the carriage trails it by half that either way. Frames are put at the motor's z, as
    // the stage reads, so the focus found is 3 µm above the carriage's: only reached from
    // below is the carriage there.
    let mut config = starting(-40.0);
    config.axes[2].play_um = 6.0;
    for mode in ["fast", "looping"] {
        let bench = Bench::rigged(config.clone(), &small());
        bench.focus(json!({ "mode": mode }));
        let carriage = bench.stage.truth().position.z.um();
        let focus = bench.in_focus();
        let off = carriage - focus;
        assert!(
            off.abs() <= depth_of_field() / 2.0,
            "{mode}: the carriage at {carriage:.2} µm, {off:+.2} µm from the focus"
        );
        // Reached from below: the carriage half a play below the motor.
        let behind = bench.z() - carriage;
        assert!((behind - 3.0).abs() <= 0.32, "{mode}: {behind}");
    }
}

#[test]
fn each_frame_of_a_sweep_is_put_where_the_stage_was_as_it_was_exposed() {
    let bench = Bench::at(30.0);
    let focus = bench.focus(json!({}));
    let seen = bench.seen.lock().unwrap().clone();
    let mut checked = 0;
    for point in &focus.curve {
        // The frame the point was measured from, by its sharpness, which the sink measured
        // as it came.
        let frame = (seen.iter())
            .find(|s| (s.sharpness / point.sharpness - 1.0).abs() < 1e-9)
            .unwrap_or_else(|| panic!("no frame was {}", point.sharpness));
        let off = point.z_um - frame.true_z;
        assert!(
            off.abs() <= 0.4,
            "{:?} at {:.3} µm, where the stage was at {:.3} µm",
            point.pass,
            point.z_um,
            frame.true_z
        );
        checked += 1;
    }
    assert!(checked >= 40, "{checked} frames");
}

#[test]
fn autofocus_on_an_empty_slide_finds_nothing_and_puts_the_stage_back() {
    let bench = Bench::new(12.5, &small());
    bench.camera.set_specimen(None);
    let job = bench.run(AUTOFOCUS, json!({}));
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.unwrap();
    assert_eq!(error.kind, ErrorKind::NotFound, "{}", error.message);
    assert!(
        error.message.contains("nothing to focus on"),
        "{}",
        error.message
    );
    assert_eq!(bench.z(), 12.5, "back where it started");
    assert!(bench.said().contains("no focus"), "{}", bench.said());
}

#[test]
fn autofocus_refuses_a_range_beyond_the_stage_before_it_moves() {
    // The simulated stage's z travel is ±5 mm.
    let bench = Bench::new(4_990.0, &small());
    let job = bench.run(AUTOFOCUS, json!({}));
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{}", error.message);
    assert!(
        error.message.contains("beyond the stage's z travel"),
        "{}",
        error.message
    );
    assert_eq!(bench.z(), 4_990.0);
    // And settings it can't run, refused as they are submitted.
    let refused = bench.submitted(AUTOFOCUS, json!({"fine_step_um": 30.0}));
    let error = refused.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidArgument);
    assert!(
        error.message().contains("longer than the fine range"),
        "{error}"
    );
    assert_eq!(bench.z(), 4_990.0);
}

#[test]
fn a_cancelled_autofocus_puts_the_stage_back_from_below() {
    let bench = Bench::new(20.0, &small());
    let id = bench.submit(AUTOFOCUS, json!({}));
    // Cancelled once it is sweeping up through its range.
    let job = bench.drive(id, |b| {
        let sweeping = b.stage.grbl_state() == GrblState::Run && b.z() > 0.0;
        if sweeping {
            b.jobs()
                .cancel(id, CancelReason::requested("test"))
                .unwrap();
        }
        sweeping
    });
    assert_eq!(job.state, JobState::Cancelled, "{:?}", job.error);
    assert_eq!(bench.z(), 20.0, "back where it started");
    assert!(
        bench.said().contains("back at 20.00 µm"),
        "{}",
        bench.said()
    );
}

#[test]
fn a_cancel_as_autofocus_sweeps_again_halts_the_sweep_at_once_and_puts_the_stage_back() {
    // Five frames in six lost from the stage's first move, once the sweep's pace is timed:
    // the coarse sweep sees too few, and sweeps again four times more slowly. Cancelled 10 µm
    // into that sweep, the clock held still, its wait for a frame ends for the cancel alone
    // and the stage is halted there (ADR-0050, 14); then it goes back where it started.
    let bench = Bench::new(20.0, &small());
    let id = bench.submit(AUTOFOCUS, json!({}));
    let (mut moved, mut delivered, mut below) = (false, 0, false);
    let (mut again, mut halted) = (None, None);
    let job = bench.drive(id, |b| {
        let (z, state) = (b.z(), b.stage.grbl_state());
        moved |= state == GrblState::Run;
        let seen = b.seen.lock().unwrap().len();
        if moved && seen > delivered {
            delivered = seen;
            b.camera.inject(CameraFault::DropFrames(5));
        }
        let said = b.jobs().get(id).unwrap().progress.message;
        if again.is_none() && said.contains("sweeping again") {
            again = Some(said);
        }
        // Back below the range's bottom, at -40 µm, then up into the range again.
        below |= again.is_some() && z < -40.0;
        if !(below && state == GrblState::Run && z > -30.0) {
            return false;
        }
        let now = b.clock.now();
        b.jobs()
            .cancel(id, CancelReason::requested("test"))
            .unwrap();
        let net = SystemClock::new();
        let deadline = net.now().saturating_add(SAFETY);
        while b.stage.grbl_state() != GrblState::Hold && net.now() < deadline {
            std::thread::yield_now();
        }
        halted = Some((b.stage.grbl_state(), b.clock.now() == now));
        true
    });
    let again = again.expect("it swept again");
    assert!(
        again.contains(" of 30 frames came: sweeping again"),
        "{again}"
    );
    assert_eq!(
        halted,
        Some((GrblState::Hold, true)),
        "halted at once, the clock held still"
    );
    assert_eq!(job.state, JobState::Cancelled, "{:?}", job.error);
    assert_eq!(bench.z(), 20.0, "back where it started");
    assert!(
        bench.said().contains("back at 20.00 µm"),
        "{}",
        bench.said()
    );
}

#[test]
fn a_halt_stops_autofocus_and_leaves_the_stage_where_it_stopped() {
    let bench = Bench::new(20.0, &small());
    let id = bench.submit(AUTOFOCUS, json!({}));
    let mut halted_at = None;
    let job = bench.drive(id, |b| {
        let sweeping = b.stage.grbl_state() == GrblState::Run && b.z() > 10.0;
        if sweeping {
            b.stage.halt().unwrap();
            halted_at = Some(b.z());
        }
        sweeping
    });
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.unwrap();
    assert_eq!(error.kind, ErrorKind::Hardware, "{}", error.message);
    assert!(
        error.message.contains("short of its target"),
        "{}",
        error.message
    );
    let halted = halted_at.unwrap();
    let z = bench.z();
    assert!(
        z >= halted && z < halted + 5.0,
        "left at {z}, halted at {halted}"
    );
    assert!(bench.said().contains("left there"), "{}", bench.said());
}

#[test]
fn autofocus_without_frames_times_out_and_puts_the_stage_back() {
    let bench = Bench::new(15.0, &small());
    let id = bench.submit(AUTOFOCUS, json!({}));
    let job = bench.drive(id, |b| {
        let sweeping = b.stage.grbl_state() == GrblState::Run && b.z() > 0.0;
        if sweeping {
            b.camera.inject(CameraFault::Stall);
        }
        sweeping
    });
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.unwrap();
    assert_eq!(error.kind, ErrorKind::Timeout, "{}", error.message);
    assert_eq!(bench.z(), 15.0, "back where it started");
}

#[test]
fn a_z_stack_writes_its_planes_into_a_stack_and_goes_back() {
    let bench = Bench::new(2.5, &small());
    let out: ZStackTaken = serde_json::from_value(bench.output(Z_STACK, json!({}))).unwrap();
    assert_eq!(bench.z(), 2.5, "back where it started");
    let (dataset, planes) = bench.planes(out.dataset);
    assert_eq!(dataset.kind, DatasetKind::Stack);
    assert_eq!(dataset.state, DatasetState::Complete);
    assert_eq!(dataset.workflow.as_deref(), Some(Z_STACK));
    assert_eq!((dataset.frames, dataset.planned), (9, Some(9)));
    assert!(dataset.name.starts_with("Z-stack "), "{}", dataset.name);
    // Nine planes 2 µm apart about where it stood, each recorded where it was taken.
    assert_eq!(planes.len(), 9);
    for (k, &(z, index, offset)) in planes.iter().enumerate() {
        let planned = 2.5 + (k as f64 - 4.0) * 2.0;
        assert_eq!(index, k as u32);
        assert!((z - planned).abs() <= 0.16, "plane {k} at {z}");
        assert!(
            (offset - (z - 2.5)).abs() < 1e-9,
            "plane {k}'s offset {offset}"
        );
        assert!((out.planes[k].z_um - z).abs() < 1e-9);
    }
    // From the start, by its origin.
    let out: ZStackTaken = serde_json::from_value(bench.output(
        Z_STACK,
        json!({"planes": 3, "step_um": 5.0, "origin": "start", "name": "Mine"}),
    ))
    .unwrap();
    let (dataset, planes) = bench.planes(out.dataset);
    assert_eq!(dataset.name, "Mine");
    let zs: Vec<f64> = planes.iter().map(|p| p.0).collect();
    assert!(
        (zs[0] - 2.5).abs() <= 0.16 && (zs[2] - 12.5).abs() <= 0.16,
        "{zs:?}"
    );
    assert_eq!(bench.z(), 2.5);
}

#[test]
fn a_cancelled_z_stack_keeps_its_planes_incomplete_and_goes_back() {
    let bench = Bench::new(-5.0, &small());
    let id = bench.submit(Z_STACK, json!({"planes": 20}));
    let job = bench.drive(id, |b| {
        let written = (b.store.list(&Default::default()).unwrap().datasets)
            .first()
            .is_some_and(|d| d.frames >= 3);
        if written {
            b.jobs()
                .cancel(id, CancelReason::requested("test"))
                .unwrap();
        }
        written
    });
    assert_eq!(job.state, JobState::Cancelled);
    assert_eq!(bench.z(), -5.0, "back where it started");
    let page = bench.store.list(&Default::default()).unwrap();
    let dataset = &page.datasets[0];
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert!(
        dataset.frames >= 3 && dataset.frames < 20,
        "{}",
        dataset.frames
    );
}

#[test]
fn a_smart_stack_keeps_the_plane_in_focus_and_ends_there() {
    let bench = Bench::at(6.25);
    let out: SmartTaken =
        serde_json::from_value(bench.output(SMART_STACK, json!({"planes": 3}))).unwrap();
    assert!(out.focused);
    assert_eq!(out.attempts.len(), 1);
    in_focus(&bench, "after a smart stack");
    let (dataset, planes) = bench.planes(out.dataset.unwrap());
    assert_eq!(dataset.kind, DatasetKind::Stack);
    assert_eq!(dataset.state, DatasetState::Complete);
    assert_eq!(dataset.workflow.as_deref(), Some(SMART_STACK));
    assert_eq!(planes.len(), 3);
    // The middle plane in focus, at no offset; its neighbours 2 µm either side.
    let focus = bench.in_focus();
    let (z, index, offset) = planes[1];
    assert_eq!((index, offset), (1, 0.0));
    assert!(
        (z - focus).abs() <= 1.2,
        "the middle plane at {z}, the focus at {focus}"
    );
    assert!((planes[0].2 + 2.0).abs() <= 0.32 && (planes[2].2 - 2.0).abs() <= 0.32);
    // What it tried, in the dataset's record.
    let reader = bench.store.read(dataset.id).unwrap();
    let metadata = &reader.spec().metadata;
    assert_eq!(metadata["focused"], true);
    assert_eq!(metadata["attempts"].as_array().unwrap().len(), 1);
}

#[test]
fn a_smart_stack_of_one_plane_says_where_it_is_and_where_the_focus_is_as_its_card_does() {
    // As Checkpoint C's step 3 keeps it: one plane, the one nearest the focus, within half a
    // step of it. Its card's position is its frame's, where the stage stood for it, and the
    // summary says that place and the focus apart (P4.12).
    let bench = Bench::at(6.25);
    let job = bench.run(SMART_STACK, json!({"planes": 1}));
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let result = job.result.unwrap();
    let out: SmartTaken = serde_json::from_value(result.output).unwrap();
    let (focus, plane) = (out.focus_um.unwrap(), out.planes[0]);
    assert_eq!(out.planes.len(), 1);
    assert!(
        (plane.z_um - focus).abs() <= 1.0,
        "{plane:?}, the focus at {focus}"
    );
    // Its frame's record holds the plane's place.
    let id = out.dataset.unwrap();
    let (dataset, planes) = bench.planes(id);
    assert_eq!(planes, [(plane.z_um, 0, 0.0)]);
    // The card shows it, as the Gallery's does.
    let card = tetera_ext_api::data::card_for(&[], &dataset);
    let position = card.fields.iter().find(|f| f.label == "Position").unwrap();
    let place = format!("(0.0, 0.0, {:.1}) µm", plane.z_um);
    assert_eq!(
        position.value,
        tetera_ext_api::data::card::Shown::Text(place)
    );
    assert_eq!(
        result.summary,
        format!(
            "Took a smart stack of 1 plane at {:.2} µm, about the focus at {focus:.2} µm",
            plane.z_um
        )
    );
    // The stage ends at the focus.
    in_focus(&bench, "after a smart stack of one plane");
}

#[test]
fn a_smart_stack_far_below_focus_refocuses_and_tries_again() {
    let bench = Bench::new(-35.0, &small());
    let out: SmartTaken = serde_json::from_value(bench.output(SMART_STACK, json!({}))).unwrap();
    assert!(out.focused, "{:?}", out.attempts);
    assert!(out.attempts.len() >= 2, "{:?}", out.attempts);
    assert!(out.attempts[0].refocused_um.is_some());
    in_focus(&bench, "after a smart stack that refocused");
    assert!(bench.said().contains("in focus at"), "{}", bench.said());
}

#[test]
fn a_smart_stack_on_an_empty_slide_finds_nothing_and_puts_the_stage_back() {
    let bench = Bench::new(7.5, &small());
    bench.camera.set_specimen(None);
    let job = bench.run(SMART_STACK, json!({}));
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.unwrap();
    assert_eq!(error.kind, ErrorKind::NotFound, "{}", error.message);
    assert!(
        error.message.contains("no plane was in focus"),
        "{}",
        error.message
    );
    assert_eq!(bench.z(), 7.5, "back where it started");
    assert!(
        bench
            .store
            .list(&Default::default())
            .unwrap()
            .datasets
            .is_empty()
    );
    // Asked to, it keeps the planes about the sharpest even so: up to 3, as many as it held
    // either side of it, which noise puts anywhere. Each a step above the last.
    let out: SmartTaken = serde_json::from_value(
        bench.output(SMART_STACK, json!({"save_on_failure": true, "planes": 3})),
    )
    .unwrap();
    assert!(!out.focused);
    let (_, planes) = bench.planes(out.dataset.unwrap());
    assert!((2..=3).contains(&planes.len()), "{planes:?}");
    assert!(
        planes
            .windows(2)
            .all(|w| (w[1].0 - w[0].0 - 2.0).abs() < 0.32),
        "{planes:?}"
    );
    assert_eq!(bench.z(), 7.5);
}

#[test]
fn the_workflows_read_their_kept_settings() {
    let bench = Bench::new(50.0, &small());
    let owner = tetera_ext_api::ui::OwnerId::new("workflow.autofocus").unwrap();
    let mut kept = Values::new();
    kept.insert("mode".to_owned(), json!("looping"));
    let settings = Settings::typed::<AutofocusSettings>(VERSION).unwrap();
    settings.write(&*bench.settings, &owner, kept).unwrap();
    let focus = bench.focus(json!({}));
    assert_eq!(focus.mode, Mode::Looping, "as kept");
    let focus = bench.focus(json!({"mode": "fast"}));
    assert_eq!(focus.mode, Mode::Fast, "as given");
}
