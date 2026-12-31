//! A library's workflows, panels and card types as the host's registries hold them, run
//! across ABI 1 in the process: the test extension's, through the glue `export!` uses, on an
//! instrument of fakes, as a server's own workflows run; and a crafted workflow that breaks
//! ABI 1's rules, each caught as its run's error.
//!
//! Ported from Tetera's `tetera-ext/src/tests/workflows.rs` and `src/tests/panels.rs`, and
//! its SDK's `tetera-ext-sdk/src/tests/workflow.rs`, here with the workflow API's own runs.

use super::about;
use super::crafted::{
    self, Describe, RESULT, Work, cancelled, describing, description, migrations, replies, started,
    working,
};
use super::devices::Narrows;
use crate::abi::{ExtensionTable, Kind, Status};
use crate::calls::{About, Request, frame};
use crate::workflows::NOT_LENT;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tetera_core::{
    Clock, Error, ErrorKind, Frame, FrameLayout, FrameMeta, Id, PixelFormat, Result, StagePos, Um,
};
use tetera_ext_api::data::{
    ArtifactKind, CardType, DatasetKind, DatasetSpec, DatasetState, FrameShape, NewArtifact, Parts,
    Place, Query, Store,
};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::FakeCamera;
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::{
    CancelReason, CancelToken, Claim, InstrumentLock, JobContext, JobEvent, JobResult, JobService,
    JobState, Progress, WorkId,
};
use tetera_ext_api::panels::{PanelEntry, PanelPlace};
use tetera_ext_api::schemars::JsonSchema;
use tetera_ext_api::ui::{Button, Number, OwnerId, Panel, Settings, SettingsStore, Stored, Values};
use tetera_ext_api::workflow::fake::{FakeInstrument, WAIT};
use tetera_ext_api::workflow::{
    Category, Context, Device, Instrument, Workflow, WorkflowDescriptor, job, parse,
};
use tetera_ext_api::{Extension, Permission, Provides, Registrar};

/// The workflows' test extension's ID.
pub(super) const WALKS: &str = "org.example.walks";

/// The crafted library's ID.
const CRAFTED: &str = "org.example.crafted";

/// Longer than any test runs: a wait only a cancel ends.
const HOUR: Duration = Duration::from_secs(3600);

/// The walk's settings: how many steps, and how far each goes in x.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Steps {
    /// How many steps.
    steps: u32,
    /// How far each goes, in µm.
    dx: f64,
}

impl Default for Steps {
    fn default() -> Self {
        Self { steps: 2, dx: 10.0 }
    }
}

/// The settings of the workflow `versioned`, at version 3: version 1 called `speed` `rate`,
/// and version 2 `pace`.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Speed {
    /// How fast.
    speed: f64,
}

impl Default for Speed {
    fn default() -> Self {
        Self { speed: 1.0 }
    }
}

type Body = dyn Fn(&Context, Values) -> Result<JobResult> + Send + Sync;

/// A test workflow: its descriptor and settings, and what it runs. Its own check refuses
/// a walk of no steps.
struct Walking {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    body: Box<Body>,
}

impl Workflow for Walking {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        match settings.get("steps") {
            Some(steps) if steps == 0 => Err(Error::invalid_argument("steps: it is 0")),
            _ => Ok(()),
        }
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        (self.body)(ctx, settings)
    }
}

/// The workflow `id`, its settings `settings`, its panel binding `bound`, running `body`.
fn workflow(
    id: &str,
    settings: Settings,
    bound: &str,
    body: impl Fn(&Context, Values) -> Result<JobResult> + Send + Sync + 'static,
) -> Walking {
    let panel = Panel::new(vec![Number::new(bound, "How much").into()]);
    let descriptor = WorkflowDescriptor::new(id, id, Category::Scan, settings.schema().clone())
        .blurb("A test's walk.")
        .panel(panel);
    Walking {
        descriptor,
        settings,
        body: Box::new(body),
    }
}

/// The workflow `id`, its settings [`Steps`], running `body`.
fn walking(
    id: &str,
    body: impl Fn(&Context, Values) -> Result<JobResult> + Send + Sync + 'static,
) -> Walking {
    workflow(id, Settings::typed::<Steps>(1).unwrap(), "steps", body)
}

/// The workflow `id`, its settings [`Speed`] at version 3, migrated from 1 and 2, which
/// gives its settings as its output.
fn versioned(id: &str) -> Walking {
    let rename = |from: &'static str, to: &'static str| {
        move |mut values: Values| {
            if let Some(value) = values.remove(from) {
                values.insert(to.to_owned(), value);
            }
            Ok(values)
        }
    };
    let settings = (Settings::typed::<Speed>(3).unwrap())
        .migration(1, rename("rate", "pace"))
        .migration(2, rename("pace", "speed"));
    workflow(id, settings, "speed", |_, settings| {
        Ok(JobResult::summary("Ran").with_output(serde_json::Value::Object(settings)))
    })
}

/// The test extension's panel.
fn panel() -> PanelEntry {
    let panel = Panel::new(vec![Button::new("run", "Walk").into()]);
    PanelEntry::new("walks.view", "Walks", PanelPlace::View, "walk", panel)
}

/// The test extension's card type.
fn card() -> CardType {
    let mut card = CardType::standard(DatasetKind::Burst);
    card.name = "walks.walks".into();
    card.title = "Walks".into();
    card.workflow = Some("walk".into());
    card
}

/// The stage a run kept past its end.
static KEPT: Mutex<Option<Arc<dyn Stage>>> = Mutex::new(None);

/// The workflows' test extension, made in the process: `walk`, which walks the stage its
/// steps, snapping a frame at each into a dataset it writes, saying how far it has got and
/// logging that it walked; `sleeps` an hour on the clock; `waits` for its cancel, which its
/// waker is told of, and which calls the host's clock as it is; `fails`, busy; `panics`;
/// `fibs`, saying it was cancelled; `reads` the datasets saved, and the stage, which it may
/// not be lent; `keeps` the stage past its run; `threads` calls from threads of its own;
/// `leaves` a dataset begun and a hold on the lock; `logs` through the host of its call, on
/// its own thread and another; `narrows`, which sets a vendor feature of the camera's and
/// says the longest exposure it took before and after; `parts`, which writes an artifact in
/// parts and reads its parts back; `leaves_parts`, an artifact in parts and its dataset
/// begun; and `versioned`, whose settings migrate. With a panel and a card type.
pub(super) struct Walks;

impl Extension for Walks {
    fn about(&self) -> tetera_ext_api::About {
        about(WALKS)
    }

    fn register(&self, r: &mut Registrar) -> Result<()> {
        let workflows = [
            walking("walk", walk),
            walking("sleeps", |ctx, _| {
                ctx.sleep(HOUR)?;
                Ok(JobResult::summary("Slept"))
            }),
            walking("waits", waits),
            walking("fails", |_, _| {
                Err(Error::busy("the stage is busy").context("walking"))
            }),
            walking("panics", |_, _| panic!("a test's walk panics")),
            walking("fibs", |_, _| Err(Error::cancelled("it says so"))),
            walking("reads", reads),
            walking("keeps", |ctx, _| {
                let stage = ctx.stage()?.clone();
                *KEPT.lock().unwrap_or_else(PoisonError::into_inner) = Some(stage);
                Ok(JobResult::summary("Kept"))
            }),
            walking("threads", threads),
            walking("leaves", leaves),
            walking("logs", logs),
            walking("narrows", narrows),
            walking("parts", parts),
            walking("leaves_parts", leaves_parts),
            versioned("versioned"),
        ];
        for workflow in workflows {
            r.workflow(Arc::new(workflow))?;
        }
        r.panel(panel())?;
        r.card_type(card())
    }
}

/// Walks the stage its steps in x, snapping a frame at each, into a dataset.
fn walk(ctx: &Context, settings: Values) -> Result<JobResult> {
    let Steps { steps, dx } = parse(settings)?;
    let stage = ctx.stage()?;
    let mut writer = None;
    for step in 1..=steps {
        stage.move_by(StagePos::new(Um(dx), Um(0.0), Um(0.0)), None)?;
        stage.wait(WAIT, ctx.cancel())?;
        let frame = ctx.snap(WAIT)?;
        let writer = match &mut writer {
            Some(writer) => writer,
            None => {
                let shape = FrameShape::of(frame.layout());
                let spec = DatasetSpec::new("Walk", DatasetKind::Burst).with_shape(shape);
                writer.insert(ctx.begin(spec)?)
            }
        };
        writer.write(&frame, ctx.record(&frame, Place::burst(step - 1))?)?;
        let progress = Progress::new(format!("step {step} of {steps}"));
        ctx.progress(progress.with_fraction(f64::from(step) / f64::from(steps)));
    }
    if let Some(mut writer) = writer {
        writer.finish()?;
    }
    ctx.info(format!("walked {steps} steps"));
    Ok(JobResult::summary(format!("Walked {steps} steps")))
}

/// Waits for its cancel, told by its cancel's own waker, which calls the host's clock as it
/// is told: the run itself calls nothing of the host's once it has said it waits.
fn waits(ctx: &Context, _: Values) -> Result<JobResult> {
    let (told, woken) = sync_channel(1);
    let clock = ctx.clock().clone();
    let _waking = ctx.cancel().on_cancel(move || {
        clock.now();
        let _ = told.try_send(());
    });
    ctx.progress(Progress::new("waiting"));
    woken
        .recv_timeout(WAIT)
        .map_err(|_| Error::internal("its cancel never came"))?;
    ctx.check()?;
    Ok(JobResult::summary("Waited"))
}

/// Reads the datasets saved, and the stage: what it found, and why the stage wouldn't be
/// read, if it wouldn't.
fn reads(ctx: &Context, _: Values) -> Result<JobResult> {
    let page = ctx.store().list(&Query::default())?;
    let first = (page.datasets.first()).ok_or_else(|| Error::not_found("no dataset is saved"))?;
    let reader = ctx.store().read(first.id)?;
    let pixels = reader.pixels(0)?;
    let stage = match ctx.stage()?.reading() {
        Ok(_) => "read".to_owned(),
        Err(e) => e.message().to_owned(),
    };
    Ok(JobResult::summary("Read").with_output(json!({
        "datasets": page.datasets.len(),
        "name": reader.dataset().name,
        "pixels": pixels,
        "stage": stage,
    })))
}

/// Calls the host from four threads of its own, 25 times each.
fn threads(ctx: &Context, _: Values) -> Result<JobResult> {
    let stage = ctx.stage()?;
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..4)
            .map(|thread| {
                s.spawn(move || -> Result<()> {
                    for call in 0..25 {
                        ctx.progress(Progress::new(format!("thread {thread}, call {call}")));
                        stage.reading()?;
                        ctx.now();
                    }
                    Ok(())
                })
            })
            .collect();
        (threads.into_iter()).try_for_each(|t| t.join().expect("a thread of its own panicked"))
    })?;
    Ok(JobResult::summary("Called from 4 threads"))
}

/// Begins a dataset and holds the lock, and forgets both: neither is ended by the library.
fn leaves(ctx: &Context, _: Values) -> Result<JobResult> {
    let shape = FrameShape::new(PixelFormat::Mono8, 4, 4)?;
    let writer = ctx.begin(DatasetSpec::new("Left", DatasetKind::Burst).with_shape(shape))?;
    let hold = ctx.hold(WAIT)?;
    std::mem::forget(writer);
    std::mem::forget(hold);
    Ok(JobResult::summary("Left"))
}

/// A pyramid's tiles, written in an order of their own.
const TILES: [(&str, &[u8]); 3] = [
    ("mosaic_files/1/0_0.jpeg", b"tile 1"),
    ("mosaic_files/0/0_0.jpeg", b"top"),
    ("mosaic_files/1/1_0.jpeg", b"tile two"),
];

/// A pyramid's descriptor, `name`.
fn pyramid(name: &str) -> NewArtifact {
    NewArtifact::new(name, ArtifactKind::Pyramid, "application/xml")
}

/// Writes a pyramid in parts into a dataset of its own, beside one it drops and one it
/// abandons, and reads its parts back through the host: what it found.
fn parts(ctx: &Context, _: Values) -> Result<JobResult> {
    let shape = FrameShape::new(PixelFormat::Mono8, 2, 2)?;
    let mut writer = ctx.begin(DatasetSpec::new("Mosaic", DatasetKind::Burst).with_shape(shape))?;
    let mut dropped = writer.attach_parts(pyramid("dropped.dzi"))?;
    dropped.part("dropped_files/0/0_0.jpeg", b"dropped")?;
    drop(dropped);
    let mut abandoned = writer.attach_parts(pyramid("abandoned.dzi"))?;
    abandoned.part("abandoned_files/0/0_0.jpeg", b"abandoned")?;
    abandoned.abandon()?;
    drop(abandoned);
    let mut parts = writer.attach_parts(pyramid("mosaic.dzi"))?;
    for (name, bytes) in TILES {
        parts.part(name, bytes)?;
    }
    let twice = parts.part("mosaic_files/1/0_0.JPEG", b"again").unwrap_err();
    let written = parts.written();
    let finished = parts.finish(b"<Image/>")?;
    drop(parts);
    let dataset = writer.finish()?;
    let reader = ctx.store().read(dataset.id)?;
    let id = finished.artifact.id;
    let names: Vec<String> = (reader.artifact_parts(id, 1, 10)?.into_iter())
        .map(|part| part.name)
        .collect();
    let top = reader.artifact_part(id, "Mosaic_Files/0/0_0.JPEG")?;
    let none = reader
        .artifact_part(id, "mosaic_files/9/0_0.jpeg")
        .unwrap_err();
    Ok(JobResult::summary("Parted").with_output(json!({
        "written": written,
        "twice": [format!("{:?}", twice.kind()), twice.message()],
        "finished": finished,
        "listed": reader.parts()?,
        "names": names,
        "top": String::from_utf8_lossy(&top),
        "none": [format!("{:?}", none.kind()), none.message()],
    })))
}

/// Begins a dataset and an artifact in parts of it, and forgets both: neither is ended by
/// the library.
fn leaves_parts(ctx: &Context, _: Values) -> Result<JobResult> {
    let shape = FrameShape::new(PixelFormat::Mono8, 4, 4)?;
    let mut writer = ctx.begin(DatasetSpec::new("Left", DatasetKind::Burst).with_shape(shape))?;
    let mut parts = writer.attach_parts(pyramid("left.dzi"))?;
    parts.part("left_files/0/0_0.jpeg", b"left")?;
    std::mem::forget(parts);
    std::mem::forget(writer);
    Ok(JobResult::summary("Left"))
}

/// Logs through the host of the call its thread is in, and from a thread of its own, which
/// is in none: whether each was taken.
fn logs(_: &Context, _: Values) -> Result<JobResult> {
    let here = crate::glue::log(crate::abi::level::INFO, "logged on its thread");
    let there = std::thread::scope(|s| {
        let there = s.spawn(|| crate::glue::log(crate::abi::level::INFO, "logged elsewhere"));
        there.join().expect("its thread logs")
    });
    Ok(JobResult::summary("Logged").with_output(json!({ "here": here, "there": there })))
}

/// Sets the camera's vendor feature `Gamma`, and says the longest exposure the camera took,
/// in ms, before and after.
fn narrows(ctx: &Context, _: Values) -> Result<JobResult> {
    let camera = ctx.camera()?;
    let longest = || {
        camera.capabilities().modes[0].formats[0]
            .exposure_ms
            .span
            .max
    };
    let before = longest();
    camera.set_feature("Gamma", &json!(2.0))?;
    let after = longest();
    let output = json!({ "before": before, "after": after });
    Ok(JobResult::summary("Narrowed").with_output(output))
}

/// The test extension's table, through the glue, in a slot of its own.
fn walks() -> *const ExtensionTable {
    crate::__table!(|| -> Box<dyn Extension> { Box::new(Walks) })
}

/// The workflows of the library `table` is, of the extension `id`, lent `permissions`, as
/// the host's registry holds them.
fn workflows(
    table: *const ExtensionTable,
    id: &str,
    permissions: &[Permission],
) -> Vec<Arc<dyn Workflow>> {
    let mut library = crafted::from(about(id), table).unwrap();
    library.permit(permissions);
    let mut registrar = Registrar::new();
    registrar.install(&library).unwrap();
    let workflows = registrar.workflows().iter();
    workflows
        .map(|(_, registered)| registered.item.clone())
        .collect()
}

/// An instrument of fakes, with the test extension's workflows, its library lent
/// `permissions`.
fn bench(permissions: &[Permission]) -> FakeInstrument {
    let bench = FakeInstrument::new();
    for workflow in workflows(walks(), WALKS, permissions) {
        bench.add(workflow);
    }
    bench
}

/// The crafted library's description: the workflow `crafted`, described as the test
/// extension's `walk`, or as `versioned` if `versioned`.
fn crafted_description(versioned: bool) -> serde_json::Value {
    let workflow = if versioned {
        self::versioned("crafted")
    } else {
        walking("crafted", |_, _| {
            unreachable!("the crafted library runs it")
        })
    };
    let mut described = description(&about(CRAFTED), json!([]));
    described["workflows"] = json!([workflow.descriptor]);
    described
}

/// An instrument of fakes, with the crafted library's workflow, as `crafted_description`
/// describes it, lent the instrument.
fn crafted_bench(versioned: bool) -> FakeInstrument {
    describing(Describe::Gives(crafted_description(versioned).to_string()));
    let bench = FakeInstrument::new();
    let instrument = [Permission::Instrument];
    for workflow in workflows(&crafted::TABLE, CRAFTED, &instrument) {
        bench.add(workflow);
    }
    working(Work::Keeps);
    bench
}

/// Runs the workflow `id` of `bench`'s on this thread, as a job `token` cancels, as the job
/// service runs it but for the lock, which it doesn't take: how it ended.
fn run_here(bench: &FakeInstrument, id: &str, token: &CancelToken) -> Result<JobResult> {
    run_on(bench, &bench.instrument(), id, token)
}

/// The work of the workflow `id` run on `instrument`, `bench`'s, here, as the job's thread
/// would run it.
fn run_on(
    bench: &FakeInstrument,
    instrument: &Instrument,
    id: &str,
    token: &CancelToken,
) -> Result<JobResult> {
    let (spec, work) = job(instrument, bench.request(id))?;
    let job_id = Id::new();
    let claim = Claim::new(
        WorkId::Job { id: job_id },
        spec.kind,
        spec.title,
        spec.owner,
    );
    let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
    let lock: Arc<dyn InstrumentLock> = bench.jobs.lock();
    let ctx = JobContext::new(job_id, claim, token.clone(), clock, lock, Arc::new(|_| {}));
    work(&ctx)
}

/// `json`, as settings.
fn values(json: serde_json::Value) -> Values {
    serde_json::from_value(json).unwrap()
}

/// A frame of `width` × `height` samples of `Mono8`, `samples`, row by row: each row padded
/// to the layout's stride.
fn mono8(width: u32, height: u32, samples: &[u8]) -> Frame {
    let layout = FrameLayout::new(PixelFormat::Mono8, width, height).unwrap();
    let mut padded = vec![0; layout.stride * height as usize];
    let rows = samples.chunks(width as usize);
    for (row, samples) in padded.chunks_mut(layout.stride).zip(rows) {
        row[..samples.len()].copy_from_slice(samples);
    }
    let meta = FrameMeta::default();
    frame(About { layout, meta }, &padded).unwrap()
}

/// `request`, as ABI 1's JSON.
fn call(request: &Request) -> Vec<u8> {
    serde_json::to_vec(request).unwrap()
}

/// The first event of `events` that `found` finds something in: a panic if none comes in
/// [`WAIT`].
fn first<T>(events: &Receiver<JobEvent>, found: impl Fn(JobEvent) -> Option<T>) -> T {
    loop {
        let event = (events.recv_timeout(WAIT)).expect("an event of the job's within WAIT");
        if let Some(found) = found(event) {
            return found;
        }
    }
}

#[test]
fn a_librarys_workflow_runs_as_a_servers_own_moving_snapping_and_writing_its_dataset() {
    let bench = bench(&[Permission::Instrument]);
    let events = bench.jobs.subscribe();
    let job = bench.submit(bench.request("walk")).unwrap();
    for _ in 0..2 {
        let exposing = bench.clock.wait_for_waiters(1, WAIT);
        assert!(exposing, "the snap exposes: {:?}", bench.jobs.get(job.id));
        bench.clock.advance(bench.camera.config().exposure);
    }
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    assert_eq!(ended.spec.kind, "walk");

    // The stage moved, the dataset is the job's, and each frame is recorded where it was.
    assert_eq!(bench.stage.reading().unwrap().position.x, Um(20.0));
    let result = ended.result.unwrap();
    assert_eq!(result.summary, "Walked 2 steps");
    assert_eq!(result.datasets.len(), 1, "the job's dataset");
    let reader = bench.store.read(Id::from_uuid(result.datasets[0])).unwrap();
    assert_eq!(reader.spec().workflow.as_deref(), Some("walk"));
    assert_eq!(reader.dataset().state, DatasetState::Complete);
    let frames = reader.frames(0, 10).unwrap();
    let xs: Vec<Um> = (frames.iter())
        .map(|entry| entry.record.stage.unwrap().x)
        .collect();
    assert_eq!(xs, [Um(10.0), Um(20.0)]);
    assert_eq!(frames[0].record.camera.name, "camera");
    assert_eq!(frames[0].record.objective.as_ref().unwrap().name, "5x");
    let pixels = reader.pixels(1).unwrap();
    let shape = reader.spec().shape.unwrap();
    let samples = u64::from(shape.width) * u64::from(shape.height);
    assert!(pixels.len() as u64 >= samples, "{} bytes", pixels.len());

    // How far it got, as the job's progress, and what it logged, as the server's log.
    let said = first(&events, |event| match event {
        JobEvent::Progress { id, progress } if id == job.id && progress.fraction == Some(1.0) => {
            Some(progress.message)
        }
        _ => None,
    });
    assert_eq!(said, "step 2 of 2");
    let entries = bench.log.entries();
    assert_eq!(bench.log.messages(), ["walked 2 steps"]);
    assert_eq!(
        (entries[0].job, entries[0].workflow.as_str()),
        (job.id, "walk")
    );
}

#[test]
fn without_the_permission_a_workflow_is_refused_the_instrument_and_asks_it_nothing() {
    let bench = bench(&[]);
    let ended = bench.run(bench.request("walk")).unwrap();
    assert_eq!(ended.state, JobState::Failed);
    let error = ended.error.unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert_eq!(error.message, NOT_LENT);
    assert_eq!(
        bench.stage.reading().unwrap().position.x,
        Um(0.0),
        "it never moved"
    );
    assert_eq!(bench.clock.waiting(), 0, "nothing snapped");
}

#[test]
fn without_the_permission_a_workflow_still_reads_the_datasets_saved() {
    let bench = bench(&[]);
    let shape = FrameShape::new(PixelFormat::Mono8, 2, 2).unwrap();
    let spec = DatasetSpec::new("Saved", DatasetKind::Capture).with_shape(shape);
    let mut writer = bench.store.begin(bench.project, spec).unwrap();
    let frame = mono8(2, 2, &[1, 2, 3, 4]);
    writer.write(&frame, Default::default()).unwrap();
    writer.finish().unwrap();

    let saved = bench
        .store
        .list(&Query::default())
        .unwrap()
        .datasets
        .remove(0);
    let pixels = bench.store.read(saved.id).unwrap().pixels(0).unwrap();

    let ended = bench.run(bench.request("reads")).unwrap();
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    let output = ended.result.unwrap().output;
    assert_eq!(
        output,
        json!({ "datasets": 1, "name": "Saved", "pixels": pixels, "stage": NOT_LENT })
    );
}

#[test]
fn a_cancel_reaches_a_run_waiting_on_its_own_whose_waker_calls_the_host_and_says_who() {
    let bench = bench(&[Permission::Instrument]);
    let events = bench.jobs.subscribe();
    let job = bench.submit(bench.request("waits")).unwrap();
    first(&events, |event| match event {
        JobEvent::Progress { id, progress } if id == job.id => Some(progress),
        _ => None,
    });
    let reason = CancelReason::requested("test");
    bench.jobs.cancel(job.id, reason.clone()).unwrap();
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Cancelled, "{:?}", ended.error);
    let error = ended.error.unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert_eq!(
        error.message,
        reason.to_string(),
        "the job's cancel says who"
    );
}

#[test]
fn a_cancel_ends_a_runs_wait_on_the_hosts_clock_at_once() {
    let bench = bench(&[Permission::Instrument]);
    let job = bench.submit(bench.request("sleeps")).unwrap();
    assert!(
        bench.clock.wait_for_waiters(1, WAIT),
        "it sleeps on the host's clock"
    );
    bench
        .jobs
        .cancel(job.id, CancelReason::requested("test"))
        .unwrap();
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Cancelled, "{:?}", ended.error);
    assert_eq!(bench.clock.waiting(), 0);
}

#[test]
fn what_goes_wrong_in_a_run_is_its_jobs_error_as_in_the_server() {
    let bench = bench(&[Permission::Instrument]);
    let error = |id: &str| {
        let ended = bench.run(bench.request(id)).unwrap();
        assert_eq!(ended.state, JobState::Failed, "{id}");
        let error = ended.error.unwrap();
        (error.kind, error.message)
    };
    let (kind, message) = error("fails");
    assert_eq!(kind, ErrorKind::Busy);
    assert!(message.contains("the stage is busy"), "{message}");
    assert_eq!(
        error("panics"),
        (
            ErrorKind::Internal,
            "`panics` panicked: a test's walk panics".to_owned()
        )
    );
    let (kind, message) = error("fibs");
    assert_eq!(kind, ErrorKind::Internal);
    assert!(
        message.starts_with("`fibs` says it was cancelled, and it wasn't"),
        "{message}"
    );
}

#[test]
fn a_librarys_settings_are_checked_by_their_schema_and_by_the_library() {
    let bench = bench(&[Permission::Instrument]);
    let refused = |settings: serde_json::Value| {
        let request = bench.request("walk").with_settings(values(settings));
        bench.submit(request).unwrap_err()
    };
    // By the schema, on the host.
    let e = refused(json!({ "steps": "two" }));
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert!(e.message().starts_with("`walk`'s settings: "), "{e}");
    // By the workflow's own check, in the library.
    let e = refused(json!({ "steps": 0 }));
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(e.message(), "`walk`'s settings: steps: it is 0");
}

#[test]
fn settings_kept_in_an_older_version_are_migrated_by_the_librarys_own_migrations() {
    let bench = bench(&[Permission::Instrument]);
    let owner = OwnerId::new("workflow.versioned").unwrap();
    let old = Stored::new(1, json!({ "rate": 2.5 })).unwrap();
    bench.settings.save(&owner, old).unwrap();
    let ended = bench.run(bench.request("versioned")).unwrap();
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    assert_eq!(ended.result.unwrap().output, json!({ "speed": 2.5 }));
    let kept = bench.settings.load(&owner).unwrap().unwrap();
    assert_eq!(kept, Stored::new(3, json!({ "speed": 2.5 })).unwrap());

    // One kept at version 2 is migrated the rest of the way, by the library too.
    let older = Stored::new(2, json!({ "pace": 4.0 })).unwrap();
    bench.settings.save(&owner, older).unwrap();
    let ended = bench.run(bench.request("versioned")).unwrap();
    assert_eq!(ended.result.unwrap().output, json!({ "speed": 4.0 }));
}

#[test]
fn a_runs_calls_from_its_threads_reach_the_host_one_at_a_time() {
    let bench = bench(&[Permission::Instrument]);
    let ended = bench.run(bench.request("threads")).unwrap();
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    assert_eq!(ended.result.unwrap().summary, "Called from 4 threads");
}

#[test]
fn a_proxy_kept_past_its_run_is_refused() {
    let bench = bench(&[Permission::Instrument]);
    let ended = bench.run(bench.request("keeps")).unwrap();
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    let kept = KEPT.lock().unwrap().take().expect("the stage it kept");
    let e = kept.reading().unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert!(
        e.message()
            .starts_with("a call of the host after its run ended"),
        "{e}"
    );
}

#[test]
fn what_a_run_leaves_is_dropped_as_it_ends() {
    let bench = bench(&[Permission::Instrument]);
    let ended = run_here(&bench, "leaves", &CancelToken::new()).unwrap();
    assert_eq!(ended.summary, "Left");
    assert!(
        bench.jobs.lock().status().holder.is_none(),
        "its hold is let go"
    );
    let page = bench.store.list(&Query::default()).unwrap();
    assert_eq!(page.datasets.len(), 1);
    assert_eq!(
        page.datasets[0].state,
        DatasetState::Incomplete,
        "its writer dropped"
    );
}

/// A library writes an artifact in parts as a workflow in the server does, without the
/// `instrument` permission, as they are the store's: its parts written, one refused, two
/// left unfinished, and the one finished read back through the host (ADR-0047).
#[test]
fn a_librarys_workflow_writes_an_artifact_in_parts_and_reads_it_back_through_the_host() {
    let bench = bench(&[]);
    let ended = bench.run(bench.request("parts")).unwrap();
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    let result = ended.result.unwrap();
    let output = &result.output;
    assert_eq!(output["written"], 3, "{output}");
    assert_eq!(output["twice"][0], "InvalidArgument");
    let twice = output["twice"][1].as_str().unwrap();
    assert!(
        twice.contains("is written already, whatever its case"),
        "{twice}"
    );
    let finished: Parts = serde_json::from_value(output["finished"].clone()).unwrap();
    let mosaic = (
        &finished.artifact.name,
        &finished.folder,
        finished.count,
        finished.bytes,
    );
    assert_eq!(
        mosaic,
        (&"mosaic.dzi".to_owned(), &"mosaic_files".to_owned(), 3, 17)
    );
    assert_eq!(
        output["listed"],
        json!([finished]),
        "the one finished alone"
    );
    assert_eq!(
        output["names"],
        json!(["mosaic_files/0/0_0.jpeg", "mosaic_files/1/1_0.jpeg"]),
        "from the second, in the order written"
    );
    assert_eq!(output["top"], "top", "found whatever its case");
    assert_eq!(output["none"][0], "NotFound", "{output}");

    // The host's job made the dataset and the artifact it finished, and the store holds
    // them, the artifacts dropped and abandoned gone.
    assert_eq!(result.artifacts, [finished.artifact.id.uuid()]);
    let reader = bench.store.read(Id::from_uuid(result.datasets[0])).unwrap();
    assert_eq!(reader.dataset().state, DatasetState::Complete);
    let artifacts: Vec<String> = (reader.artifacts().unwrap().into_iter())
        .map(|a| a.name)
        .collect();
    assert_eq!(artifacts, ["mosaic.dzi"]);
    assert_eq!(
        reader.artifact_bytes(finished.artifact.id).unwrap(),
        b"<Image/>"
    );
    for (name, bytes) in TILES {
        assert_eq!(
            reader.artifact_part(finished.artifact.id, name).unwrap(),
            bytes
        );
    }
}

/// An artifact in parts the run leaves is abandoned as it ends, before its dataset, which
/// is kept incomplete.
#[test]
fn an_artifact_in_parts_a_run_leaves_is_abandoned_as_it_ends() {
    let bench = bench(&[]);
    let ended = run_here(&bench, "leaves_parts", &CancelToken::new()).unwrap();
    assert_eq!(ended.summary, "Left");
    let page = bench.store.list(&Query::default()).unwrap();
    assert_eq!(page.datasets.len(), 1);
    assert_eq!(page.datasets[0].state, DatasetState::Incomplete);
    let reader = bench.store.read(page.datasets[0].id).unwrap();
    assert!(reader.artifacts().unwrap().is_empty(), "nothing of it kept");
    assert!(reader.parts().unwrap().is_empty());
}

#[test]
fn a_librarys_panels_and_card_types_are_registered_as_the_hosts_own() {
    let library = crafted::from(about(WALKS), walks()).unwrap();
    assert_eq!(library.panels(), [panel()]);
    assert_eq!(library.card_types(), [card()]);
    let mut ids: Vec<&str> = library.workflows().iter().map(|w| w.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(
        ids,
        [
            "fails",
            "fibs",
            "keeps",
            "leaves",
            "leaves_parts",
            "logs",
            "narrows",
            "panics",
            "parts",
            "reads",
            "sleeps",
            "threads",
            "versioned",
            "waits",
            "walk"
        ]
    );
    let mut provides = Provides::default();
    provides.workflows = ids.iter().map(|&id| id.to_owned()).collect();
    provides.panels = vec!["walks.view".into()];
    provides.card_types = vec!["walks.walks".into()];
    library.check(&provides).unwrap();
    let e = library.check(&Provides::default()).unwrap_err();
    assert!(
        e.message()
            .ends_with(r#"it registers card types ["walks.walks"], and its manifest provides []"#),
        "{e}"
    );

    let mut registrar = Registrar::new();
    registrar.install(&library).unwrap();
    let registered = registrar.panels().get("walks.view").unwrap();
    assert_eq!(
        (&registered.item, registered.by.as_str()),
        (&panel(), WALKS)
    );
    let registered = registrar.card_types().get("walks.walks").unwrap();
    assert_eq!((&registered.item, registered.by.as_str()), (&card(), WALKS));
    let registered = registrar.workflows().get("walk").unwrap();
    assert_eq!(
        registered.item.descriptor(),
        &walking("walk", walk).descriptor
    );
    assert_eq!(registered.by, WALKS);
}

/// Why the crafted library, describing itself as `described`, is refused.
fn refused(described: serde_json::Value) -> String {
    describing(Describe::Gives(described.to_string()));
    let e = crafted::from(about(CRAFTED), &crafted::TABLE).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    let prefix = r"extension `org.example.crafted`'s library `C:\crafted\crafted.dll` ";
    e.message().strip_prefix(prefix).unwrap().to_owned()
}

#[test]
fn a_panel_that_breaks_the_hosts_rules_is_refused_saying_which_and_why() {
    let crossed = Panel::new(vec![Number::new("x", "x").range(1.0, 0.0).into()]);
    let bad = PanelEntry::new("crafted.bad", "Bad", PanelPlace::Tab, "walk", crossed);
    let mut described = description(&about(CRAFTED), json!([]));
    described["panels"] = json!([bad]);
    let said = refused(described);
    assert!(
        said.starts_with("describes panel `crafted.bad`, which the host refuses: "),
        "{said}"
    );
    assert!(
        !said.contains("panel `crafted.bad`: "),
        "named once: {said}"
    );
    assert!(
        said.ends_with("panel: /elements/0: its least, 1, is more than its most, 0"),
        "{said}"
    );

    let mut described = description(&about(CRAFTED), json!([]));
    described["panels"] = json!([{ "id": "crafted.half" }]);
    let said = refused(described);
    assert!(
        said.starts_with(
            "describes panel `crafted.half`, which isn't one as this Tetera reads it: "
        ),
        "{said}"
    );
}

#[test]
fn a_workflow_or_card_type_that_breaks_the_hosts_rules_is_refused_saying_which_and_why() {
    // A descriptor the host refuses: no blurb.
    let mut described = crafted_description(false);
    described["workflows"][0]["blurb"] = json!(" ");
    let said = refused(described);
    assert_eq!(
        said,
        "describes workflow `crafted`, which the host refuses: blurb: it is empty: say what the \
         workflow does"
    );
    // Settings whose schema the host can't check: a keyword outside its subset.
    let mut described = crafted_description(false);
    described["workflows"][0]["settings"]["schema"]["properties"]["dx"]["unit"] = json!("µm");
    let said = refused(described);
    assert!(
        said.starts_with("describes workflow `crafted`, which the host refuses: "),
        "{said}"
    );
    assert!(said.contains("unit"), "{said}");
    // What isn't a descriptor.
    let mut described = crafted_description(false);
    described["workflows"] = json!([{ "id": "crafted", "steps": 3 }]);
    let said = refused(described);
    assert!(
        said.starts_with("describes workflow `crafted`, which isn't one as this Tetera reads it: "),
        "{said}"
    );
    // A card type the host refuses: a name that isn't one.
    let mut bad = card();
    bad.name = "Not A Name".into();
    let mut described = description(&about(CRAFTED), json!([]));
    described["card_types"] = json!([bad]);
    let said = refused(described);
    assert!(
        said.starts_with("describes card type `Not A Name`, which the host refuses: "),
        "{said}"
    );
    // A card type with a standard type's name, which no registry takes.
    let mut standard = card();
    standard.name = "burst".into();
    let mut described = description(&about(CRAFTED), json!([]));
    described["card_types"] = json!([standard]);
    let said = refused(described);
    assert!(
        said.starts_with("describes card type `burst`, which the host refuses: "),
        "{said}"
    );
    assert!(
        said.ends_with(
            "`burst` is a standard card type's name, which no registered type may have: name \
             it for its extension, as `example.burst`"
        ),
        "{said}"
    );
}

#[test]
fn a_crafted_workflow_is_started_with_its_job_its_settings_and_the_devices_lent() {
    let bench = crafted_bench(false);
    let token = CancelToken::new();
    let result = run_here(&bench, "crafted", &token).unwrap();
    assert_eq!(result, serde_json::from_str(RESULT).unwrap());
    let started = started().unwrap();
    assert_eq!(started["workflow"], "crafted");
    assert_eq!(started["settings"], json!({ "steps": 2, "dx": 10.0 }));
    assert_eq!(started["project"], json!(bench.project));
    assert_eq!(started["cancelled"], false);
    let roles: Vec<&str> = (started["devices"].as_array().unwrap().iter())
        .map(|device| device["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles.len(), 4, "{roles:?}");
    for role in ["stage", "objective", "illumination", "camera"] {
        assert!(roles.contains(&role), "{roles:?}");
    }
    let devices = started["devices"].as_array().unwrap();
    let camera = devices.iter().find(|d| d["role"] == "camera").unwrap();
    assert_eq!(
        camera["capabilities"],
        serde_json::to_value(bench.camera.capabilities()).unwrap()
    );
    assert!(cancelled().is_empty());
}

#[test]
fn a_run_cancelled_before_it_starts_is_told_by_its_cancel_and_in_its_start() {
    let bench = crafted_bench(false);
    let token = CancelToken::new();
    let reason = CancelReason::requested("test");
    token.cancel(reason.clone());
    working(Work::Answers(Status::CANCELLED));
    let e = run_here(&bench, "crafted", &token).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Cancelled);
    assert_eq!(e.message(), reason.to_string(), "the job's cancel says who");
    assert_eq!(cancelled(), [7], "the run `start` gave");
    assert_eq!(started().unwrap()["cancelled"], true);
}

#[test]
fn odd_answers_from_a_workflows_library_are_refused_saying_what_it_did() {
    let bench = crafted_bench(false);
    let message = |work: Work| {
        working(work);
        let e = run_here(&bench, "crafted", &CancelToken::new()).unwrap_err();
        e.to_string()
    };
    assert_eq!(
        message(Work::Answers(Status::OK)),
        "`crafted` ended without a result"
    );
    let said = message(Work::Gives("[1]"));
    assert!(
        said.starts_with("`crafted` gave a result that isn't one: "),
        "{said}"
    );
    assert_eq!(message(Work::GivesTwice), "it answered twice");
    assert_eq!(
        message(Work::Answers(Status(9))),
        "`crafted`: its `work` answered 9, which ABI 1 has no status for"
    );
    let said = message(Work::Answers(Status::CANCELLED));
    assert!(
        said.starts_with("`crafted` says it was cancelled, and it wasn't"),
        "{said}"
    );
    assert_eq!(
        message(Work::Answers(Status::FAILED)),
        "it said nothing of why"
    );
    let said = message(Work::StartFails);
    assert!(said.contains("the crafted workflow won't start"), "{said}");
    assert!(
        message(Work::Checks(Status(8)))
            .contains("`crafted`: its `check` answered 8, which ABI 1 has no status for")
    );
    assert!(
        message(Work::ChecksByCalling).contains("call: a workflow's call made outside its run")
    );
    let (status, reply, _) = replies().remove(0);
    assert_eq!(status, Status::FAILED);
    assert!(
        reply.contains("a workflow's call made outside its run"),
        "{reply}"
    );
    assert_eq!(
        message(Work::CallsWithNoPlace),
        "call: no place for its reply"
    );
    assert_eq!(replies(), [(Status::FAILED, String::new(), None)]);
}

#[test]
fn a_call_that_isnt_abi_1s_is_refused_and_its_run_goes_on() {
    let bench = crafted_bench(false);
    let calls = vec![
        call(&Request::Now),
        br#"{"call":"stage.fly"}"#.to_vec(),
        b"\xff".to_vec(),
        br#"{"call":"store.get"}"#.to_vec(),
        call(&Request::Finish { writer: 5 }),
        call(&Request::FinishParts { parts: 3 }),
        call(&Request::PartsOf { reader: 2 }),
    ];
    working(Work::Calls(calls));
    run_here(&bench, "crafted", &CancelToken::new()).unwrap();
    let replied = replies();
    let (status, now, lent) = &replied[0];
    assert_eq!((*status, lent), (Status::OK, &None));
    let now: serde_json::Value = serde_json::from_str(now).unwrap();
    assert_eq!(now["answer"], json!(bench.clock.now()));
    let failures: Vec<(Status, String)> = (replied[1..].iter())
        .map(|(status, reply, _)| {
            let reply: serde_json::Value = serde_json::from_str(reply).unwrap();
            let message = reply["failure"]["message"].as_str().unwrap().to_owned();
            (*status, message)
        })
        .collect();
    for (status, message) in &failures {
        assert_eq!(*status, Status::FAILED, "{message}");
        assert!(
            message.starts_with("a call that isn't ABI 1's: "),
            "{message}"
        );
    }
    assert!(
        failures[0].1.contains("unknown variant `stage.fly`"),
        "{failures:?}"
    );
    assert!(
        failures[1].1.contains("a request that isn't UTF-8"),
        "{failures:?}"
    );
    assert!(failures[2].1.contains("missing field `id`"), "{failures:?}");
    assert!(
        failures[3].1.contains("there is no dataset begun 5"),
        "{failures:?}"
    );
    assert!(
        failures[4].1.contains("there is no artifact in parts 3"),
        "{failures:?}"
    );
    assert!(
        failures[5].1.contains("there is no dataset opened 2"),
        "{failures:?}"
    );

    // What it gives that isn't bytes, or is bytes at no address.
    let four = [0u8; 4];
    for (kind, at) in [(Kind::SCALAR, four.as_ptr() as usize), (Kind::BYTES, 0)] {
        working(Work::CallsGiving(kind, at));
        run_here(&bench, "crafted", &CancelToken::new()).unwrap();
        let (status, reply, _) = replies().remove(0);
        assert_eq!(status, Status::FAILED);
        assert!(
            reply.contains("a call that isn't ABI 1's: it gives"),
            "{reply}"
        );
    }
}

#[test]
fn a_device_call_without_the_permission_is_refused_and_the_rest_answered() {
    describing(Describe::Gives(crafted_description(false).to_string()));
    let bench = FakeInstrument::new();
    for workflow in workflows(&crafted::TABLE, CRAFTED, &[]) {
        bench.add(workflow);
    }
    let latest = Request::Latest {
        since: bench.clock.now(),
        timeout: WAIT,
    };
    let calls = vec![
        call(&Request::StageReading),
        call(&latest),
        call(&Request::Projects),
        call(&Request::CameraCapabilities),
    ];
    working(Work::Calls(calls));
    run_here(&bench, "crafted", &CancelToken::new()).unwrap();
    let replies = replies();
    for (status, reply, _) in &replies[..2] {
        assert_eq!(*status, Status::FAILED);
        assert!(reply.contains(NOT_LENT), "{reply}");
    }
    assert_eq!(replies[2].0, Status::OK, "{}", replies[2].1);
    assert!(replies[2].1.contains("Bench"), "{}", replies[2].1);
    // What the camera can do is lent without the permission, and so asked again.
    assert_eq!(replies[3].0, Status::OK, "{}", replies[3].1);
    let model = bench.camera.capabilities().model;
    assert!(replies[3].1.contains(&model), "{model}: {}", replies[3].1);
}

#[test]
fn a_runs_camera_asks_the_host_again_what_it_can_do_once_a_vendor_feature_changes_it() {
    let bench = bench(&[Permission::Instrument]);
    let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
    let camera = Narrows::new(FakeCamera::new(clock, 1_000.0));
    let devices = bench.devices().with(Device::Camera(Arc::new(camera)));
    let instrument = bench.instrument().with_devices(devices);
    let ran = run_on(&bench, &instrument, "narrows", &CancelToken::new()).unwrap();
    let output = ran.output;
    let (before, after) = (output["before"].as_f64(), output["after"].as_f64());
    let before = before.expect("the longest exposure before");
    assert_eq!(
        after,
        Some(before / 2.0),
        "the longest after, as the camera's now"
    );
}

#[test]
fn a_snap_lends_the_frame_with_its_reply_until_the_next_call() {
    let bench = crafted_bench(false);
    let calls = vec![
        call(&Request::CameraSnap { timeout: WAIT }),
        call(&Request::Now),
    ];
    working(Work::Calls(calls));
    std::thread::scope(|s| {
        let advancing = s.spawn(|| {
            assert!(bench.clock.wait_for_waiters(1, WAIT), "the snap exposes");
            bench.clock.advance(bench.camera.config().exposure);
        });
        run_here(&bench, "crafted", &CancelToken::new()).unwrap();
        advancing.join().unwrap();
    });
    let replies = replies();
    let (status, about, samples) = &replies[0];
    assert_eq!(*status, Status::OK, "{about}");
    let about: serde_json::Value = serde_json::from_str(about).unwrap();
    let about: About = serde_json::from_value(about["answer"].clone()).unwrap();
    let samples = samples.as_ref().expect("the frame's samples, lent");
    let layout = about.layout;
    assert_eq!(samples.len(), layout.stride * layout.height as usize);
    assert_eq!(replies[1].2, None, "nothing lent with the next");
}

#[test]
fn settings_kept_old_are_migrated_by_the_library_in_one_call_and_odd_answers_refused() {
    let bench = crafted_bench(true);
    let owner = OwnerId::new("workflow.crafted").unwrap();
    let old = Stored::new(1, json!({ "speed": 2.0 })).unwrap();
    bench.settings.save(&owner, old.clone()).unwrap();
    // The crafted library's migration gives its settings as they were: the host's steps
    // after the first pass them on, and the library is asked once.
    let before = migrations();
    run_here(&bench, "crafted", &CancelToken::new()).unwrap();
    assert_eq!(migrations() - before, 1, "from version 1 to 3 in one call");
    let kept = bench.settings.load(&owner).unwrap().unwrap();
    assert_eq!(kept, Stored::new(3, json!({ "speed": 2.0 })).unwrap());

    let refused = |work: Work| {
        bench.settings.save(&owner, old.clone()).unwrap();
        working(work);
        run_here(&bench, "crafted", &CancelToken::new())
            .unwrap_err()
            .to_string()
    };
    let said = refused(Work::MigratesNothing);
    assert!(
        said.contains("`crafted`'s `migrate` answered nothing"),
        "{said}"
    );
    let said = refused(Work::Migrates("[1]"));
    assert!(
        said.contains("`crafted`'s `migrate` answered what isn't settings"),
        "{said}"
    );
}
