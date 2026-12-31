//! The workflow in the tests' own process, over the HAL's fakes on a `ManualClock` (P4.06):
//! the points' times, on the defaults and on others; a late point skipped, never caught up;
//! `autofocus`, faked by its ID, before each frame, and failing; frames written behind the
//! schedule, so that a store that stalls delays no point; a cancel, while it waits, while it
//! focuses and before its first frame, keeping what was taken, the frames still to be
//! written among it; and the camera's failure and the store's, an error or a panic, each
//! ending it. The test steps the clock half a second at a time, once the threads that wait
//! on it wait: every wait of the run's is a whole number of steps. No time taken is asserted.

use serde_json::{Value as Json, json};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;
use tetera_ext_api::core::{Clock, Error, ErrorKind, Frame, Id, MonoTime, Result, SystemClock};
use tetera_ext_api::data::{
    Artifact, ArtifactKind, Change, Dataset, DatasetKind, DatasetReader, DatasetSpec, DatasetState,
    DatasetWriter, FrameEntry, FrameRecord, MemoryStore, NewArtifact, Page, Project, Query, Store,
};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::CameraFault;
use tetera_ext_api::job::{CancelReason, Job, JobId, JobResult, JobService, JobState};
use tetera_ext_api::ui::{Settings, Values};
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_api::workflow::{
    Category, Context, Instrument, Request, Workflow, WorkflowDescriptor, parse, run,
};
use tetera_ext_api::{About, Registrar, extension, version};
use tetera_wf_sequence::{EXTENSION, ID, RECORD, SequenceOutput, SequenceRecord, preview_name};

/// The clock's step, and the camera's exposure: every wait of a run's is a whole number of
/// them, so a step wakes a wait exactly at its deadline.
const STEP: Duration = Duration::from_millis(500);

/// How long, in real time, a test waits for the threads to settle at any one step of the
/// clock before it fails: long, for a machine that builds while it tests.
const SAFETY: Duration = Duration::from_secs(120);

/// How long, in real time, a bench that is dropped with a run still going, as when its test
/// failed part-way, steps the clock for the run to end once cancelled.
const WIND_DOWN: Duration = Duration::from_secs(60);

/// `s` seconds.
fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s)
}

/// `autofocus`, faked by its ID: each run takes the time its script says on the job's clock,
/// then gives back a focus, or fails if its script says so. It keeps the range each run was
/// given.
struct FakeAutofocus {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    script: Mutex<Script>,
}

/// What each run of the fake autofocus does, by its number from 0.
struct Script {
    takes: Box<dyn Fn(u64) -> Duration + Send>,
    fails: Vec<u64>,
    ranges: Vec<f64>,
}

/// The fake autofocus's settings: the range alone.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct FocusSettings {
    /// How far it searches, µm.
    range_um: f64,
}

impl Default for FocusSettings {
    fn default() -> Self {
        Self { range_um: 120.0 }
    }
}

impl FakeAutofocus {
    /// The fake, each run taking `takes(run)`, those numbered in `fails` failing.
    fn new(takes: impl Fn(u64) -> Duration + Send + 'static, fails: &[u64]) -> Arc<Self> {
        let settings = Settings::typed::<FocusSettings>(1).unwrap();
        let descriptor = WorkflowDescriptor::new(
            "autofocus",
            "Autofocus",
            Category::Focus,
            settings.schema().clone(),
        )
        .blurb("A fake of autofocus, by its ID");
        Arc::new(Self {
            descriptor,
            settings,
            script: Mutex::new(Script {
                takes: Box::new(takes),
                fails: fails.to_vec(),
                ranges: Vec::new(),
            }),
        })
    }

    /// The range each run was given, in order.
    fn ranges(&self) -> Vec<f64> {
        locked(&self.script).ranges.clone()
    }
}

impl Workflow for FakeAutofocus {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<FocusSettings>(settings.clone()).map(|_| ())
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: FocusSettings = parse(settings)?;
        let (run, takes, fails) = {
            let mut script = locked(&self.script);
            let run = script.ranges.len() as u64;
            script.ranges.push(settings.range_um);
            (run, (script.takes)(run), script.fails.contains(&run))
        };
        ctx.sleep(takes)?;
        if fails {
            return Err(Error::not_found("no focus: the curve rose by 1 %"));
        }
        Ok(JobResult::summary("Focused").with_output(json!({ "z_um": 10.0 + run as f64 })))
    }
}

/// A gate before the store's writes, which a test closes to stall them, and which fails the
/// write of a frame numbered as it says, or panics in it.
#[derive(Default)]
struct Gate {
    rules: Mutex<Rules>,
    changed: Condvar,
}

#[derive(Default)]
struct Rules {
    closed: bool,
    fail_at: Option<u64>,
    panic_at: Option<u64>,
    /// Whether it refuses to begin a dataset.
    refuses_datasets: bool,
    /// Whether it refuses the sequence's record.
    refuses_record: bool,
    /// The writes that have reached the gate.
    reached: u64,
}

impl Gate {
    /// A gate closed, or open, failing the write of frame `fail_at` if given.
    fn new(closed: bool, fail_at: Option<u64>) -> Arc<Self> {
        Arc::new(Self {
            rules: Mutex::new(Rules {
                closed,
                fail_at,
                ..Rules::default()
            }),
            changed: Condvar::new(),
        })
    }

    /// An open gate that panics in the write of frame `n`, as a store with a bug would.
    fn panicking_at(n: u64) -> Arc<Self> {
        Arc::new(Self {
            rules: Mutex::new(Rules {
                panic_at: Some(n),
                ..Rules::default()
            }),
            changed: Condvar::new(),
        })
    }

    /// An open gate that refuses to begin a dataset, as a store that is full would.
    fn refusing_datasets() -> Arc<Self> {
        Arc::new(Self {
            rules: Mutex::new(Rules {
                refuses_datasets: true,
                ..Rules::default()
            }),
            changed: Condvar::new(),
        })
    }

    /// An open gate that refuses the sequence's record, as a store that is full would.
    fn refusing_the_record() -> Arc<Self> {
        Arc::new(Self {
            rules: Mutex::new(Rules {
                refuses_record: true,
                ..Rules::default()
            }),
            changed: Condvar::new(),
        })
    }

    /// Whether a dataset may be begun.
    fn begins(&self) -> Result<()> {
        match locked(&self.rules).refuses_datasets {
            true => Err(Error::hardware("the store is full")),
            false => Ok(()),
        }
    }

    /// Whether the artifact `name` may be attached.
    fn attaches(&self, name: &str) -> Result<()> {
        match locked(&self.rules).refuses_record && name == RECORD {
            true => Err(Error::hardware("the disk is full")),
            false => Ok(()),
        }
    }

    /// Opens it: every write waiting goes on.
    fn open(&self) {
        locked(&self.rules).closed = false;
        self.changed.notify_all();
    }

    /// How many writes have reached it.
    fn reached(&self) -> u64 {
        locked(&self.rules).reached
    }

    /// Waits until `n` writes have reached it, however late the writer's thread runs:
    /// nothing steps the clock meanwhile. It fails past [`SAFETY`], in real time.
    fn wait_reached(&self, n: u64) {
        let rules = locked(&self.rules);
        let (rules, waited) = (self.changed)
            .wait_timeout_while(rules, SAFETY, |r| r.reached < n)
            .unwrap_or_else(|e| e.into_inner());
        assert!(
            !waited.timed_out(),
            "{} writes reached the gate, not {n}",
            rules.reached
        );
    }

    /// Waits while it is closed, then says whether frame `n`'s write fails, or panics.
    fn pass(&self, n: u64) -> Result<()> {
        let mut rules = locked(&self.rules);
        rules.reached += 1;
        self.changed.notify_all();
        while rules.closed {
            rules = self.changed.wait(rules).unwrap_or_else(|e| e.into_inner());
        }
        if rules.panic_at == Some(n) {
            drop(rules);
            panic!("the store's own bug");
        }
        match rules.fail_at == Some(n) {
            true => Err(Error::hardware("the disk is full")),
            false => Ok(()),
        }
    }
}

/// The store in memory behind a [`Gate`].
struct GatedStore {
    inner: Arc<MemoryStore>,
    gate: Arc<Gate>,
}

/// A dataset's writer behind a [`Gate`].
struct GatedWriter {
    inner: Box<dyn DatasetWriter>,
    gate: Arc<Gate>,
}

impl Store for GatedStore {
    fn create_project(&self, name: &str) -> Result<Project> {
        self.inner.create_project(name)
    }

    fn ensure_project(&self, name: &str) -> Result<Project> {
        self.inner.ensure_project(name)
    }

    fn projects(&self) -> Result<Vec<Project>> {
        self.inner.projects()
    }

    fn begin(&self, project: Id<Project>, spec: DatasetSpec) -> Result<Box<dyn DatasetWriter>> {
        self.gate.begins()?;
        Ok(Box::new(GatedWriter {
            inner: self.inner.begin(project, spec)?,
            gate: self.gate.clone(),
        }))
    }

    fn list(&self, query: &Query) -> Result<Page> {
        self.inner.list(query)
    }

    fn get(&self, id: Id<Dataset>) -> Result<Dataset> {
        self.inner.get(id)
    }

    fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
        self.inner.read(id)
    }

    fn delete(&self, id: Id<Dataset>) -> Result<()> {
        self.inner.delete(id)
    }

    fn subscribe(&self) -> Receiver<Change> {
        self.inner.subscribe()
    }
}

impl DatasetWriter for GatedWriter {
    fn id(&self) -> Id<Dataset> {
        self.inner.id()
    }

    fn written(&self) -> u64 {
        self.inner.written()
    }

    fn write(&mut self, frame: &Frame, record: FrameRecord) -> Result<u64> {
        self.gate.pass(self.inner.written())?;
        self.inner.write(frame, record)
    }

    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact> {
        self.gate.attaches(&artifact.name)?;
        self.inner.attach(artifact, bytes)
    }

    fn finish(&mut self) -> Result<Dataset> {
        self.inner.finish()
    }

    fn abandon(&mut self, reason: &str) -> Result<Dataset> {
        self.inner.abandon(reason)
    }
}

/// How a bench is made: the fake autofocus, if there is one; the store's gate, if it has
/// one; and whether the camera streams.
#[derive(Default)]
struct Setup {
    autofocus: Option<Arc<FakeAutofocus>>,
    gate: Option<Arc<Gate>>,
    streaming: bool,
}

/// The fakes on a ManualClock, `sequence` installed, and `autofocus` faked if asked.
struct Bench {
    /// Taken as the bench drops: dropped once every run has ended, or left, if one won't.
    fake: Option<FakeInstrument>,
    instrument: Instrument,
    gate: Option<Arc<Gate>>,
    streaming: bool,
    submitted: Mutex<Vec<JobId>>,
}

impl Bench {
    /// The bench as `setup` says, the camera exposing for a step.
    fn new(setup: Setup) -> Bench {
        let fake = FakeInstrument::new();
        let mut config = fake.camera.config();
        config.exposure = STEP;
        fake.camera.configure(&config).unwrap();
        if setup.streaming {
            fake.camera.start(fake.frames.sink()).unwrap();
        }
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, "Sequences", version::version());
        registrar
            .install(&extension::from_fn(about, tetera_wf_sequence::register))
            .unwrap();
        if let Some(autofocus) = setup.autofocus {
            let about = About::new("tests.autofocus", "A fake autofocus", version::version());
            let register = move |r: &mut Registrar| r.workflow(autofocus.clone());
            registrar
                .install(&extension::from_fn(about, register))
                .unwrap();
        }
        let store: Arc<dyn Store> = match &setup.gate {
            Some(gate) => Arc::new(GatedStore {
                inner: fake.store.clone(),
                gate: gate.clone(),
            }),
            None => fake.store.clone(),
        };
        let instrument = Instrument::new(
            store,
            fake.settings.clone(),
            Arc::new(registrar.workflows().clone()),
            fake.log.clone(),
        )
        .with_devices(fake.devices())
        .with_frames(fake.frames.clone());
        Bench {
            fake: Some(fake),
            instrument,
            gate: setup.gate,
            streaming: setup.streaming,
            submitted: Mutex::new(Vec::new()),
        }
    }

    /// The fakes.
    fn fake(&self) -> &FakeInstrument {
        self.fake
            .as_ref()
            .expect("the fakes, until the bench drops")
    }

    /// Submits `sequence` with `settings`.
    fn submit(&self, settings: Json) -> JobId {
        let Json::Object(values) = settings else {
            panic!("settings are an object")
        };
        let request = Request::new(ID, self.fake().project, "test").with_settings(values);
        let id = run::submit(&self.fake().jobs, &self.instrument, request)
            .unwrap()
            .id;
        locked(&self.submitted).push(id);
        id
    }

    /// `sequence` with `settings`, run to its end.
    fn run(&self, settings: Json) -> Job {
        let id = self.submit(settings);
        self.drive(id, |_, _| true)
    }

    /// `sequence` with `settings`, which succeeded: its output.
    fn output(&self, settings: Json) -> SequenceOutput {
        let job = self.run(settings);
        assert_eq!(
            job.state,
            JobState::Succeeded,
            "{:?}\n{}",
            job.error,
            self.said()
        );
        serde_json::from_value(job.result.unwrap().output).unwrap()
    }

    /// Job `id`.
    fn job(&self, id: JobId) -> Job {
        self.fake().jobs.get(id).unwrap()
    }

    /// The threads that wait on the clock while nothing happens: the camera's stream, and
    /// job `id` until it ends. None once it has ended, and its end.
    fn waits(&self, id: JobId) -> (usize, Option<Job>) {
        let job = self.job(id);
        if job.state.is_ended() {
            return (0, Some(job));
        }
        (usize::from(self.streaming) + 1, None)
    }

    /// Steps the clock a step at a time, each step once every thread that waits on it
    /// waits, until job `id` ends: its end. `meanwhile` is asked at each step, given the job
    /// as it is, until it says it is done.
    fn drive(&self, id: JobId, mut meanwhile: impl FnMut(&Bench, &Job) -> bool) -> Job {
        let net = SystemClock::new();
        let mut asking = true;
        loop {
            let deadline = net.now().saturating_add(SAFETY);
            if let Some(job) = self.settle(id, &net, deadline) {
                return job;
            }
            if asking {
                asking = !meanwhile(self, &self.job(id));
            }
            self.fake().clock.advance(STEP);
        }
    }

    /// Waits until every thread that waits on the clock while nothing happens waits,
    /// failing past the real time `deadline` on `net`; or until job `id` has ended: then
    /// its end.
    fn settle(&self, id: JobId, net: &SystemClock, deadline: MonoTime) -> Option<Job> {
        let clock = &self.fake().clock;
        loop {
            let (n, ended) = self.waits(id);
            if ended.is_some() {
                return ended;
            }
            let waiting = clock.waiting();
            if waiting == n {
                return None;
            }
            assert!(
                net.now() < deadline,
                "{n} waits on the clock, not {waiting}, at {:?}\n{}",
                clock.now(),
                self.said()
            );
            if waiting < n {
                // Until another waits; and at least every 5 ms of real time, to see whether
                // the job has ended, which no wait tells.
                clock.wait_for_waiters(n, Duration::from_millis(5));
            } else {
                std::thread::yield_now();
            }
        }
    }

    /// Cancels job `id`, and gives its end once it has, without stepping the clock: a run
    /// that waits on it for its next point must wake for the cancel alone.
    fn cancel(&self, id: JobId) -> Job {
        (self.fake().jobs)
            .cancel(id, CancelReason::requested("test"))
            .unwrap();
        self.fake().wait(id)
    }

    /// Cancels job `id` if it hasn't ended, and steps the clock until it has, by the real
    /// time `deadline` on `net`, never failing: whether it ended.
    fn wind_down(&self, id: JobId, net: &SystemClock, deadline: MonoTime) -> bool {
        let jobs = &self.fake().jobs;
        match jobs.get(id) {
            Ok(job) if !job.state.is_ended() => {
                let _ = jobs.cancel(id, CancelReason::requested("the test's end"));
            }
            _ => return true,
        }
        let clock = &self.fake().clock;
        loop {
            let (n, ended) = self.waits(id);
            if ended.is_some() {
                return true;
            }
            if net.now() >= deadline {
                return false;
            }
            let waiting = clock.waiting();
            if waiting >= n {
                clock.advance(STEP);
            } else {
                clock.wait_for_waiters(n, Duration::from_millis(5));
            }
        }
    }

    /// The minutes and seconds on the clock now.
    fn now(&self) -> Duration {
        self.fake().clock.now().as_duration()
    }

    /// Dataset `id`, its frames' entries, and its artifacts.
    fn dataset(&self, id: Id<Dataset>) -> (Dataset, Vec<FrameEntry>, Vec<Artifact>) {
        let reader = self.fake().store.read(id).unwrap();
        let frames = reader.frames(0, 1_000).unwrap();
        let artifacts = reader.artifacts().unwrap();
        (reader.dataset().clone(), frames, artifacts)
    }

    /// The sequence's record, as its dataset `id` keeps it.
    fn record(&self, id: Id<Dataset>) -> SequenceRecord {
        let reader = self.fake().store.read(id).unwrap();
        let artifacts = reader.artifacts().unwrap();
        let record = (artifacts.iter())
            .find(|a| a.name == RECORD)
            .expect("the sequence's record");
        assert_eq!(record.kind, ArtifactKind::Report);
        serde_json::from_slice(&reader.artifact_bytes(record.id).unwrap()).unwrap()
    }

    /// The datasets the job left, by its record.
    fn datasets(&self, job: &Job) -> Vec<Id<Dataset>> {
        let datasets = job.result.as_ref().map(|r| r.datasets.clone());
        (datasets.unwrap_or_default().into_iter())
            .map(Id::from_uuid)
            .collect()
    }

    /// What the log says, as one text.
    fn said(&self) -> String {
        self.fake().log.messages().join("\n")
    }
}

impl Drop for Bench {
    /// A run still going, as when its test failed part-way, is cancelled and stepped to its
    /// end, its store's writes let through, so that its thread ends: the job service waits
    /// for its threads as it drops, and a run waiting on a clock nobody steps, or a write
    /// nobody lets through, would never end. One that won't end within [`WIND_DOWN`] is
    /// left, with the fakes, so that the test fails rather than hangs.
    fn drop(&mut self) {
        if let Some(gate) = &self.gate {
            gate.open();
        }
        let ids = match self.submitted.lock() {
            Ok(ids) => ids.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let net = SystemClock::new();
        let deadline = net.now().saturating_add(WIND_DOWN);
        let mut ended = true;
        for id in ids {
            ended &= self.wind_down(id, &net, deadline);
        }
        if !ended {
            std::mem::forget(self.fake.take());
        }
    }
}

/// `mutex`, locked, even if a thread that held it panicked.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Each frame's point and the time from the start to its exposure, s, as its record says.
fn points(frames: &[FrameEntry]) -> Vec<(u32, f64)> {
    (frames.iter())
        .map(|e| {
            let point = e
                .record
                .place
                .point
                .expect("a sequence's frame has a point");
            (point.index, point.elapsed.as_secs_f64())
        })
        .collect()
}

#[test]
fn on_its_defaults_a_sequence_takes_21_frames_30_s_apart_each_at_its_point() {
    let bench = Bench::new(Setup::default());
    let output = bench.output(json!({}));
    assert_eq!((output.frames, output.points), (21, 21));
    assert!(output.skipped.is_empty() && output.autofocus_failed.is_empty());
    let (dataset, frames, artifacts) = bench.dataset(output.dataset);
    assert_eq!(dataset.kind, DatasetKind::Sequence);
    assert_eq!(dataset.state, DatasetState::Complete);
    assert_eq!((dataset.frames, dataset.planned), (21, Some(21)));
    assert_eq!(dataset.workflow.as_deref(), Some(ID));
    assert!(
        dataset.name.starts_with("Sequence 1970-01-01 00:00:00 UTC"),
        "{}",
        dataset.name
    );
    // Each frame at its point, exposed as it was due: on the clock, the frame's own time.
    let expected: Vec<(u32, f64)> = (0..21).map(|k| (k, 30.0 * f64::from(k))).collect();
    assert_eq!(points(&frames), expected);
    for entry in &frames {
        let at = entry.meta.exposure_start.mono.as_duration();
        let point = entry.record.place.point.unwrap();
        assert_eq!(at, point.elapsed, "the start was the clock's origin");
    }
    // Each its preview, named by its point, and the first's thumbnail.
    for (k, entry) in frames.iter().enumerate() {
        let preview = (artifacts.iter())
            .find(|a| a.kind == ArtifactKind::Preview && a.frame == Some(entry.index))
            .unwrap_or_else(|| panic!("frame {k}'s preview"));
        assert_eq!(preview.name, preview_name(k as u64));
    }
    let thumbnails = (artifacts.iter()).filter(|a| a.kind == ArtifactKind::Thumbnail);
    assert_eq!(thumbnails.count(), 1);
    // Its record: the settings, each point taken as it was due, and how it ended.
    let record = bench.record(output.dataset);
    assert_eq!(record.points, 21);
    assert_eq!(record.taken.len(), 21);
    assert_eq!(record.ended, tetera_wf_sequence::record::Ended::Complete);
    assert_eq!(record.reason, None);
    for (k, taken) in record.taken.iter().enumerate() {
        assert_eq!(taken.point, k as u64);
        assert_eq!(taken.due_ms, secs(30.0 * k as f64));
        assert_eq!(taken.exposed_ms, taken.due_ms);
        assert_eq!(taken.frame, Some(k as u64));
        assert_eq!((taken.focus_um, &taken.autofocus_error), (None, &None));
    }
    assert_eq!(
        record.settings,
        tetera_wf_sequence::SequenceSettings::default()
    );
    // The metadata, the settings among it.
    assert_eq!(dataset_metadata(&bench, output.dataset)["points"], 21);
    let said = bench.said();
    assert!(
        said.contains("A sequence of 21 points, every 30 s for 10 min 00 s, without autofocus"),
        "{said}"
    );
    assert!(said.contains("Point 20 taken on its time"), "{said}");
    assert!(
        said.contains("Took 21 frames of its 21 points in 10 min 00 s, skipping none"),
        "{said}"
    );
}

/// Dataset `id`'s metadata, as it was begun.
fn dataset_metadata(bench: &Bench, id: Id<Dataset>) -> Json {
    let reader = bench.fake().store.read(id).unwrap();
    let metadata = reader.spec().metadata.clone();
    assert_eq!(metadata["settings"]["interval_s"], 30.0);
    metadata
}

#[test]
fn each_point_is_due_a_whole_number_of_intervals_from_the_start_autofocused_first() {
    // A minute every 10 s, Checkpoint D's, each autofocus taking 1.5 s.
    let autofocus = FakeAutofocus::new(|_| secs(1.5), &[]);
    let bench = Bench::new(Setup {
        autofocus: Some(autofocus.clone()),
        ..Setup::default()
    });
    let output = bench.output(json!({
        "interval_s": 10.0,
        "duration_s": 60.0,
        "autofocus": true,
        "autofocus_range_um": 42.0,
        "name": "Kidney over a minute",
    }));
    assert_eq!((output.frames, output.points), (7, 7));
    let (dataset, frames, _) = bench.dataset(output.dataset);
    assert_eq!(dataset.name, "Kidney over a minute");
    // Each frame exposed once its point's autofocus had taken its 1.5 s.
    let expected: Vec<(u32, f64)> = (0..7).map(|k| (k, 10.0 * f64::from(k) + 1.5)).collect();
    assert_eq!(points(&frames), expected);
    // Autofocus ran by its ID before each, given the range.
    assert_eq!(autofocus.ranges(), [42.0; 7]);
    let record = bench.record(output.dataset);
    let focus: Vec<Option<f64>> = record.taken.iter().map(|t| t.focus_um).collect();
    let expected: Vec<Option<f64>> = (0..7).map(|k| Some(10.0 + f64::from(k))).collect();
    assert_eq!(focus, expected);
    let due: Vec<Duration> = record.taken.iter().map(|t| t.due_ms).collect();
    let expected: Vec<Duration> = (0..7).map(|k| secs(10.0 * f64::from(k))).collect();
    assert_eq!(due, expected);
    assert!(
        bench
            .said()
            .contains("Point 3 taken 1.5 s after its time, focused at z = 13.00 µm"),
        "{}",
        bench.said()
    );
    // A duration shorter than the interval is one point, at the start.
    let one = bench.output(json!({"interval_s": 10.0, "duration_s": 9.5}));
    assert_eq!((one.frames, one.points), (1, 1));
}

#[test]
fn a_late_point_is_skipped_and_never_caught_up() {
    // The third autofocus takes 25 s: point 3's interval passes while it runs, and point 4
    // runs a little late, within its own.
    let autofocus = FakeAutofocus::new(|run| secs(if run == 2 { 25.0 } else { 0.5 }), &[]);
    let bench = Bench::new(Setup {
        autofocus: Some(autofocus),
        ..Setup::default()
    });
    let job = bench.run(json!({"interval_s": 10.0, "duration_s": 60.0, "autofocus": true}));
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let result = job.result.clone().unwrap();
    let output: SequenceOutput = serde_json::from_value(result.output).unwrap();
    assert_eq!((output.frames, output.points), (6, 7));
    assert_eq!(output.skipped, [3]);
    let (dataset, frames, _) = bench.dataset(output.dataset);
    assert_eq!(dataset.state, DatasetState::Complete);
    // Point 2's frame at 45 s, once its autofocus had taken 25 s; point 4's a second later,
    // its own autofocus and point 2's exposure taken, and then 5 and 6 on their times:
    // never 3 and 4 one after the other.
    assert_eq!(
        points(&frames),
        [
            (0, 0.5),
            (1, 10.5),
            (2, 45.0),
            (4, 46.0),
            (5, 50.5),
            (6, 60.5)
        ]
    );
    assert_eq!(bench.record(output.dataset).skipped, [3]);
    let said = bench.said();
    assert!(
        said.contains("Skipped point 3: its interval passed while the work before it ran"),
        "{said}"
    );
    assert_eq!(
        result.summary,
        "Took 6 frames of its 7 points in 1 min 01 s, skipping point 3"
    );
}

#[test]
fn points_whose_intervals_pass_at_the_end_are_skipped_and_said() {
    // The first autofocus takes past the last point's interval: the sequence ends there.
    let autofocus = FakeAutofocus::new(|_| secs(35.0), &[]);
    let bench = Bench::new(Setup {
        autofocus: Some(autofocus),
        ..Setup::default()
    });
    let output = bench.output(json!({"interval_s": 10.0, "duration_s": 20.0, "autofocus": true}));
    assert_eq!((output.frames, output.points), (1, 3));
    assert_eq!(output.skipped, [1, 2]);
    let (dataset, frames, _) = bench.dataset(output.dataset);
    assert_eq!(dataset.state, DatasetState::Complete);
    assert_eq!(points(&frames), [(0, 35.0)]);
    assert!(
        bench.said().contains(
            "Skipped points 1 and 2: their intervals passed while the work before them ran"
        ),
        "{}",
        bench.said()
    );
}

#[test]
fn a_failed_autofocus_is_said_and_its_frame_taken_all_the_same() {
    let autofocus = FakeAutofocus::new(|_| secs(1.0), &[1]);
    let bench = Bench::new(Setup {
        autofocus: Some(autofocus),
        ..Setup::default()
    });
    let job = bench.run(json!({"interval_s": 5.0, "duration_s": 10.0, "autofocus": true}));
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let result = job.result.clone().unwrap();
    let output: SequenceOutput = serde_json::from_value(result.output).unwrap();
    assert_eq!(output.frames, 3);
    assert_eq!(output.autofocus_failed, [1]);
    let (_, frames, _) = bench.dataset(output.dataset);
    assert_eq!(points(&frames), [(0, 1.0), (1, 6.0), (2, 11.0)]);
    let record = bench.record(output.dataset);
    assert_eq!(record.taken[1].focus_um, None);
    assert_eq!(
        record.taken[1].autofocus_error.as_deref(),
        Some("no focus: the curve rose by 1 %")
    );
    assert_eq!(record.taken[2].focus_um, Some(12.0));
    let said = bench.said();
    assert!(
        said.contains(
            "Point 1: autofocus failed, so its frame is taken where the stage is: no focus: \
             the curve rose by 1 %"
        ),
        "{said}"
    );
    assert!(
        result
            .summary
            .ends_with("; autofocus failed at point 1, and its frame was taken all the same"),
        "{}",
        result.summary
    );
}

#[test]
fn without_an_autofocus_to_run_each_frame_is_taken_where_the_stage_is() {
    let bench = Bench::new(Setup::default());
    let output = bench.output(json!({"interval_s": 5.0, "duration_s": 5.0, "autofocus": true}));
    assert_eq!(output.frames, 2);
    assert_eq!(output.autofocus_failed, [0, 1]);
    let record = bench.record(output.dataset);
    assert_eq!(
        record.taken[0].autofocus_error.as_deref(),
        Some("no workflow `autofocus` is registered")
    );
}

#[test]
fn a_cancel_while_it_waits_ends_it_at_once_and_keeps_its_frames() {
    let bench = Bench::new(Setup::default());
    let id = bench.submit(json!({"interval_s": 600.0, "duration_s": 3600.0}));
    // Once two frames are taken, it waits for the third, at 20 minutes.
    let mut waiting = false;
    let job = bench.drive(id, |bench, job| {
        let taken = job.progress.items.map(|i| i.done);
        if taken == Some(2) && job.progress.phase.as_deref() == Some("waiting") {
            let job = bench.cancel(id);
            waiting = job.state.is_ended();
            return true;
        }
        false
    });
    assert!(waiting, "it ended for the cancel alone, the clock unmoved");
    assert_eq!(job.state, JobState::Cancelled);
    assert!(bench.now() < secs(1_200.0), "{:?}", bench.now());
    let error = job.error.clone().unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert_eq!(
        error.message,
        "cancelled by test: the sequence kept 2 frames of its 7 points, skipping none, and ran \
         10 min 00 s"
    );
    let datasets = bench.datasets(&job);
    assert_eq!(datasets.len(), 1, "the dataset is the job's");
    let (dataset, frames, artifacts) = bench.dataset(datasets[0]);
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!(dataset.reason.as_deref(), Some(error.message.as_str()));
    assert_eq!(points(&frames), [(0, 0.0), (1, 600.0)]);
    let previews = artifacts.iter().filter(|a| a.kind == ArtifactKind::Preview);
    assert_eq!(previews.count(), 2);
    let record = bench.record(datasets[0]);
    assert_eq!(record.ended, tetera_wf_sequence::record::Ended::Cancelled);
    assert_eq!(record.reason.as_deref(), Some(error.message.as_str()));
}

#[test]
fn a_cancel_while_it_focuses_ends_it_and_keeps_its_frames() {
    let autofocus = FakeAutofocus::new(|_| secs(5.0), &[]);
    let bench = Bench::new(Setup {
        autofocus: Some(autofocus.clone()),
        ..Setup::default()
    });
    let id = bench.submit(json!({"interval_s": 10.0, "duration_s": 60.0, "autofocus": true}));
    let mut cancelled = None;
    let job = bench.drive(id, |bench, job| {
        // Point 1's autofocus has begun once it is given its range a second time.
        if autofocus.ranges().len() == 2 && job.progress.phase.as_deref() == Some("focusing") {
            cancelled = Some(bench.cancel(id));
            return true;
        }
        false
    });
    assert!(cancelled.is_some_and(|j| j.state.is_ended()));
    assert_eq!(job.state, JobState::Cancelled);
    let error = job.error.clone().unwrap();
    assert!(
        error
            .message
            .starts_with("cancelled by test: the sequence kept 1 frame of its 7 points"),
        "{}",
        error.message
    );
    let datasets = bench.datasets(&job);
    let (dataset, frames, _) = bench.dataset(datasets[0]);
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!(points(&frames), [(0, 5.0)]);
}

#[test]
fn frames_are_written_behind_so_a_store_that_stalls_delays_no_point() {
    let gate = Gate::new(true, None);
    let bench = Bench::new(Setup {
        gate: Some(gate.clone()),
        ..Setup::default()
    });
    let id = bench.submit(json!({"interval_s": 10.0, "duration_s": 60.0}));
    let mut stalled = None;
    let job = bench.drive(id, |bench, job| {
        // Five frames taken, on their times, though none is written: the first waits at the
        // gate, and four in the queue behind it, as the run waits for point 5.
        if job.progress.items.map(|i| i.done) == Some(5) {
            gate.wait_reached(1);
            stalled = Some((gate.reached(), bench.now()));
            gate.open();
            return true;
        }
        false
    });
    assert_eq!(
        stalled,
        Some((1, secs(40.5))),
        "five frames taken by point 4's end, while one write waited at the gate"
    );
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let output: SequenceOutput = serde_json::from_value(job.result.unwrap().output).unwrap();
    let (_, frames, _) = bench.dataset(output.dataset);
    let expected: Vec<(u32, f64)> = (0..7).map(|k| (k, 10.0 * f64::from(k))).collect();
    assert_eq!(points(&frames), expected);
}

#[test]
fn a_write_that_fails_ends_the_sequence_at_once_even_while_it_waits() {
    let gate = Gate::new(false, Some(1));
    let bench = Bench::new(Setup {
        gate: Some(gate),
        ..Setup::default()
    });
    let id = bench.submit(json!({"interval_s": 600.0, "duration_s": 3600.0}));
    // Once point 1 is taken, at 10 minutes, its frame fails to be written, and the run ends
    // for that alone, at once: before it waits for point 2, at 20, or as it waits, the
    // clock held still until it has ended.
    let job = bench.drive(id, |bench, job| {
        if job.progress.items.map(|i| i.done) == Some(2) {
            bench.fake().wait(id);
            return true;
        }
        false
    });
    assert_eq!(job.state, JobState::Failed);
    assert!(bench.now() < secs(1_200.0), "{:?}", bench.now());
    let error = job.error.clone().unwrap();
    assert_eq!(error.kind, ErrorKind::Hardware);
    assert_eq!(
        error.message,
        "the sequence kept 1 frame of its 7 points, skipping none, and ran 10 min 00 s: \
         writing point 1's frame: the disk is full"
    );
    let datasets = bench.datasets(&job);
    let (dataset, frames, _) = bench.dataset(datasets[0]);
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!(points(&frames), [(0, 0.0)]);
    let record = bench.record(datasets[0]);
    assert_eq!(record.ended, tetera_wf_sequence::record::Ended::Failed);
    assert_eq!(record.taken.len(), 2, "point 1 was taken");
    assert_eq!(record.taken[1].frame, None, "and not written");
}

#[test]
fn a_camera_that_fails_ends_the_sequence_keeping_its_frames() {
    let bench = Bench::new(Setup::default());
    let id = bench.submit(json!({"interval_s": 10.0, "duration_s": 60.0}));
    let job = bench.drive(id, |bench, job| {
        if job.progress.items.map(|i| i.done) == Some(2) {
            bench.fake().camera.inject(CameraFault::Disconnect);
            return true;
        }
        false
    });
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.clone().unwrap();
    assert_eq!(error.kind, ErrorKind::Hardware);
    assert!(
        error.message.starts_with(
            "the sequence kept 2 frames of its 7 points, skipping none, and ran 20 s: taking \
             point 2's frame: "
        ),
        "{}",
        error.message
    );
    let datasets = bench.datasets(&job);
    let (dataset, frames, _) = bench.dataset(datasets[0]);
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!(points(&frames), [(0, 0.0), (1, 10.0)]);
}

#[test]
fn while_the_camera_streams_each_frame_is_the_previews_first_after_its_point() {
    let bench = Bench::new(Setup {
        streaming: true,
        ..Setup::default()
    });
    let output = bench.output(json!({"interval_s": 10.0, "duration_s": 30.0}));
    assert_eq!(output.frames, 4);
    let (_, frames, _) = bench.dataset(output.dataset);
    for (k, (point, elapsed)) in points(&frames).into_iter().enumerate() {
        assert_eq!(point, k as u32);
        let due = 10.0 * k as f64;
        // The first frame exposed at or after the point's time, as the stream gives them.
        assert!(
            (due..=due + STEP.as_secs_f64()).contains(&elapsed),
            "point {k}'s frame at {elapsed} s"
        );
    }
}

#[test]
fn a_cancel_keeps_the_frames_still_waiting_to_be_written() {
    let gate = Gate::new(true, None);
    let bench = Bench::new(Setup {
        gate: Some(gate.clone()),
        ..Setup::default()
    });
    let id = bench.submit(json!({"interval_s": 10.0, "duration_s": 60.0}));
    let mut ended = false;
    let job = bench.drive(id, |bench, job| {
        // Three frames taken, and none written, as the run waits for point 3: the first at
        // the gate, two in the queue. The run ends once they are written, the clock unmoved.
        if job.progress.items.map(|i| i.done) == Some(3) {
            gate.wait_reached(1);
            (bench.fake().jobs)
                .cancel(id, CancelReason::requested("test"))
                .unwrap();
            gate.open();
            ended = bench.fake().wait(id).state.is_ended();
            return true;
        }
        false
    });
    assert!(ended);
    assert_eq!(job.state, JobState::Cancelled);
    let error = job.error.clone().unwrap();
    assert_eq!(
        error.message,
        "cancelled by test: the sequence kept 3 frames of its 7 points, skipping none, and ran \
         20.5 s"
    );
    let datasets = bench.datasets(&job);
    let (dataset, frames, artifacts) = bench.dataset(datasets[0]);
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!(points(&frames), [(0, 0.0), (1, 10.0), (2, 20.0)]);
    let previews = artifacts.iter().filter(|a| a.kind == ArtifactKind::Preview);
    assert_eq!(previews.count(), 3);
    let record = bench.record(datasets[0]);
    let written: Vec<Option<u64>> = record.taken.iter().map(|t| t.frame).collect();
    assert_eq!(written, [Some(0), Some(1), Some(2)]);
}

#[test]
fn a_cancel_before_the_first_frame_leaves_no_dataset() {
    let autofocus = FakeAutofocus::new(|_| secs(5.0), &[]);
    let bench = Bench::new(Setup {
        autofocus: Some(autofocus.clone()),
        ..Setup::default()
    });
    let id = bench.submit(json!({"interval_s": 10.0, "duration_s": 60.0, "autofocus": true}));
    let mut cancelled = None;
    let job = bench.drive(id, |bench, job| {
        if autofocus.ranges().len() == 1 && job.progress.phase.as_deref() == Some("focusing") {
            cancelled = Some(bench.cancel(id));
            return true;
        }
        false
    });
    assert!(cancelled.is_some_and(|j| j.state.is_ended()));
    assert_eq!(job.state, JobState::Cancelled);
    let error = job.error.clone().unwrap();
    assert!(
        error.message.starts_with(
            "cancelled by test: the sequence kept 0 frames of its 7 points, skipping none, and \
             ran "
        ),
        "{}",
        error.message
    );
    assert!(bench.datasets(&job).is_empty(), "no dataset was begun");
    let said = bench.said();
    assert!(
        said.contains("The sequence ended: cancelled by test"),
        "{said}"
    );
}

#[test]
fn a_write_that_panics_ends_the_sequence_and_closes_its_dataset() {
    let bench = Bench::new(Setup {
        gate: Some(Gate::panicking_at(1)),
        ..Setup::default()
    });
    let id = bench.submit(json!({"interval_s": 600.0, "duration_s": 3600.0}));
    // Once point 1 is taken, its frame's write panics, and the run ends for that alone, at
    // once, as for a write that fails.
    let job = bench.drive(id, |bench, job| {
        if job.progress.items.map(|i| i.done) == Some(2) {
            bench.fake().wait(id);
            return true;
        }
        false
    });
    assert_eq!(job.state, JobState::Failed);
    assert!(bench.now() < secs(1_200.0), "{:?}", bench.now());
    let error = job.error.clone().unwrap();
    assert_eq!(error.kind, ErrorKind::Internal);
    assert_eq!(
        error.message,
        "the sequence kept 1 frame of its 7 points, skipping none, and ran 10 min 00 s: \
         writing point 1's frame panicked: the store's own bug"
    );
    let datasets = bench.datasets(&job);
    let (dataset, frames, _) = bench.dataset(datasets[0]);
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!(dataset.reason.as_deref(), Some(error.message.as_str()));
    assert_eq!(points(&frames), [(0, 0.0)]);
    let record = bench.record(datasets[0]);
    assert_eq!(record.ended, tetera_wf_sequence::record::Ended::Failed);
}

#[test]
fn a_dataset_the_store_refuses_fails_the_sequence_at_its_first_frame() {
    let bench = Bench::new(Setup {
        gate: Some(Gate::refusing_datasets()),
        ..Setup::default()
    });
    let job = bench.run(json!({"interval_s": 10.0, "duration_s": 20.0}));
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.clone().unwrap();
    assert_eq!(error.kind, ErrorKind::Hardware);
    assert_eq!(
        error.message,
        "the sequence kept 0 frames of its 3 points, skipping none, and ran 0.5 s: beginning \
         the sequence's dataset: the store is full"
    );
    assert!(bench.datasets(&job).is_empty(), "no dataset was begun");
}

#[test]
fn a_record_the_store_refuses_fails_the_sequence_and_leaves_its_dataset_incomplete() {
    let bench = Bench::new(Setup {
        gate: Some(Gate::refusing_the_record()),
        ..Setup::default()
    });
    let job = bench.run(json!({"interval_s": 10.0, "duration_s": 20.0}));
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.clone().unwrap();
    assert_eq!(error.kind, ErrorKind::Hardware);
    assert_eq!(
        error.message,
        "the sequence kept 3 frames of its 3 points, skipping none, and ran 20.5 s: closing \
         the sequence's dataset: the disk is full"
    );
    let datasets = bench.datasets(&job);
    let (dataset, frames, artifacts) = bench.dataset(datasets[0]);
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!(dataset.reason.as_deref(), Some(error.message.as_str()));
    assert_eq!(points(&frames), [(0, 0.0), (1, 10.0), (2, 20.0)]);
    assert!(!artifacts.iter().any(|a| a.name == RECORD));
}
