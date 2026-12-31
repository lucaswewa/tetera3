//! Workflows run on an instrument of fakes: one within another, keeping the job's claim and
//! cancel; the outcomes a run's end is judged by; settings checked before anything is
//! queued; and what the context gives a run, a frame's record among it.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_core::{
    Cancel, Clock, Error, ErrorKind, Id, PixelFormat, Result, StagePos, SystemClock, Um,
};
use tetera_data_api::{
    ArtifactKind, DatasetKind, DatasetSpec, DatasetState, FrameShape, NewArtifact, Place, Store,
};
use tetera_hal::camera::Camera;
use tetera_hal::illumination::Illumination;
use tetera_hal::stage::Stage;
use tetera_job_api::{
    CancelReason, Claim, JobQuery, JobResult, JobService, JobState, LockStatus, LockUse, WorkId,
};
use tetera_ui_api::{Settings, Values};
use tetera_workflow_api::fake::{FakeInstrument, WAIT};
use tetera_workflow_api::{
    Category, Context, Devices, Instrument, Level, Workflow, WorkflowDescriptor, parse, submit,
};

/// A toy's settings: how many frames.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
struct Count {
    frames: u32,
}

impl Default for Count {
    fn default() -> Self {
        Self { frames: 1 }
    }
}

type Body = dyn Fn(&Context, Values) -> Result<JobResult> + Send + Sync;

/// A workflow that runs `body`, its settings a [`Count`] of at least one frame.
struct Toy {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    body: Box<Body>,
}

impl Workflow for Toy {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        match parse::<Count>(settings.clone())?.frames {
            0 => Err(Error::invalid_argument("frames: it is 0")),
            _ => Ok(()),
        }
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        (self.body)(ctx, settings)
    }
}

fn toy(
    id: &str,
    lock: LockUse,
    body: impl Fn(&Context, Values) -> Result<JobResult> + Send + Sync + 'static,
) -> Arc<dyn Workflow> {
    let settings = Settings::typed::<Count>(1).unwrap();
    let descriptor = WorkflowDescriptor::new(id, id, Category::Scan, settings.schema().clone())
        .blurb("A toy, for tests.")
        .lock(lock);
    let toy = Toy {
        descriptor,
        settings,
        body: Box::new(body),
    };
    tetera_workflow_api::workflow::check(&toy).unwrap();
    Arc::new(toy)
}

fn values(json: serde_json::Value) -> Values {
    json.as_object().cloned().unwrap()
}

/// What `what` gives once it gives something, polling in real time: a panic past [`WAIT`].
fn until<T>(waiting_for: &str, mut what: impl FnMut() -> Option<T>) -> T {
    let host = SystemClock::new();
    loop {
        if let Some(t) = what() {
            return t;
        }
        assert!(
            host.now().as_duration() < WAIT,
            "{waiting_for}: not after {WAIT:?}"
        );
        // Only a poll's interval: what ends the wait is what it waits for.
        let _ = host.wait_for(Duration::from_millis(1), &Cancel::new());
    }
}

const HOUR: Duration = Duration::from_secs(3_600);

/// A slot a run fills with what it saw, for the test to read once the job has ended.
type Slot<T> = Arc<Mutex<Option<T>>>;

fn slot<T>() -> Slot<T> {
    Arc::new(Mutex::new(None))
}

#[test]
fn a_run_within_another_keeps_the_jobs_claim_and_takes_the_lock_again_at_once() {
    let bench = FakeInstrument::new();
    let lock = bench.jobs.lock();
    let seen: Slot<(Claim, LockStatus, Vec<String>)> = slot();
    bench.add(toy("scan", LockUse::Exclusive, |ctx, _| {
        ctx.run("autofocus", Values::new())
    }));
    bench.add(toy("autofocus", LockUse::Exclusive, {
        let (lock, seen) = (lock.clone(), seen.clone());
        move |ctx, _| {
            let held = (ctx.claim().clone(), lock.status(), ctx.chain().to_vec());
            *seen.lock().unwrap() = Some(held);
            Ok(JobResult::summary("Focused"))
        }
    }));

    let job = bench.run(bench.request("scan")).unwrap();
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    assert_eq!(
        job.result.unwrap().summary,
        "Focused",
        "what the inner run gave"
    );

    let (claim, status, chain) = seen.lock().unwrap().take().expect("the inner run ran");
    let work = WorkId::Job { id: job.id };
    assert_eq!(claim.work, work, "the inner run claims the lock as the job");
    let held = status
        .holder
        .expect("the lock is held while the inner run runs");
    assert_eq!(held.claim.work, work, "by the job");
    assert_eq!(
        held.depth, 2,
        "taken by the job, and again by the inner run"
    );
    assert!(status.waiting.is_empty());
    assert_eq!(chain, ["scan", "autofocus"]);
    assert!(
        lock.status().holder.is_none(),
        "let go once the job has ended"
    );
}

#[test]
fn a_cancel_reaches_the_run_within_at_once() {
    let bench = FakeInstrument::new();
    let seen: Slot<(ErrorKind, String)> = slot();
    bench.add(toy("scan", LockUse::Exclusive, |ctx, _| {
        ctx.run("autofocus", Values::new())?;
        Ok(JobResult::summary("Scanned"))
    }));
    bench.add(toy("autofocus", LockUse::Exclusive, {
        let seen = seen.clone();
        move |ctx, _| {
            let slept = ctx.sleep(HOUR);
            if let Err(e) = &slept {
                *seen.lock().unwrap() = Some((e.kind(), e.to_string()));
            }
            slept?;
            Ok(JobResult::summary("Focused"))
        }
    }));
    let start = bench.clock.now();

    let job = bench.submit(bench.request("scan")).unwrap();
    assert!(
        bench.clock.wait_for_waiters(1, WAIT),
        "the inner run sleeps"
    );
    bench
        .jobs
        .cancel(job.id, CancelReason::requested("test"))
        .unwrap();
    let ended = bench.wait(job.id);

    assert_eq!(ended.state, JobState::Cancelled, "{:?}", ended.error);
    assert_eq!(ended.error.unwrap().message, "cancelled by test");
    let (kind, said) = seen.lock().unwrap().take().expect("the inner run was told");
    assert_eq!(
        (kind, said.as_str()),
        (ErrorKind::Cancelled, "cancelled by test")
    );
    assert_eq!(
        bench.clock.now(),
        start,
        "the cancel ended the sleep, not the clock"
    );
}

#[test]
fn a_cancel_reaches_a_run_within_while_it_waits_for_the_lock() {
    let bench = FakeInstrument::new();
    let lock = bench.jobs.lock();
    bench.add(toy("hold", LockUse::Exclusive, |ctx, _| {
        ctx.sleep(HOUR)?;
        Ok(JobResult::summary("Held"))
    }));
    bench.add(toy("tidy", LockUse::OptOut, |ctx, _| {
        ctx.run("move", Values::new())
    }));
    bench.add(toy("move", LockUse::Exclusive, |_, _| {
        Ok(JobResult::summary("Moved"))
    }));
    let holder = bench.submit(bench.request("hold")).unwrap();
    until("the first job holds the lock", || {
        lock.status()
            .is_held_by(WorkId::Job { id: holder.id })
            .then_some(())
    });

    let tidy = bench.submit(bench.request("tidy")).unwrap();
    until("the inner run waits for the lock as its job", || {
        lock.status()
            .is_waiting(WorkId::Job { id: tidy.id })
            .then_some(())
    });
    bench
        .jobs
        .cancel(tidy.id, CancelReason::requested("test"))
        .unwrap();
    let ended = bench.wait(tidy.id);
    assert_eq!(ended.state, JobState::Cancelled, "{:?}", ended.error);
    assert_eq!(ended.error.unwrap().message, "cancelled by test");
    assert!(lock.status().is_held_by(WorkId::Job { id: holder.id }));
    assert!(
        lock.status().waiting.is_empty(),
        "the cancelled wait is gone"
    );

    bench
        .jobs
        .cancel(holder.id, CancelReason::requested("test"))
        .unwrap();
    assert_eq!(bench.wait(holder.id).state, JobState::Cancelled);
}

#[test]
fn an_outer_run_that_glosses_over_its_inner_runs_cancel_is_cancelled() {
    let bench = FakeInstrument::new();
    bench.add(toy("scan", LockUse::Exclusive, |ctx, _| {
        let _ = ctx.run("autofocus", Values::new());
        Ok(JobResult::summary("Scanned, all well"))
    }));
    bench.add(toy("autofocus", LockUse::Exclusive, |ctx, _| {
        ctx.sleep(HOUR)?;
        Ok(JobResult::summary("Focused"))
    }));
    let job = bench.submit(bench.request("scan")).unwrap();
    assert!(bench.clock.wait_for_waiters(1, WAIT));
    bench
        .jobs
        .cancel(job.id, CancelReason::requested("test"))
        .unwrap();
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Cancelled, "{:?}", ended.result);
    assert_eq!(ended.error.unwrap().message, "cancelled by test");
}

#[test]
fn a_run_told_of_its_cancel_that_says_all_is_well_is_cancelled() {
    let bench = FakeInstrument::new();
    bench.add(toy("burst", LockUse::Exclusive, |ctx, _| {
        while !ctx.is_cancelled() {
            let _ = ctx.sleep(Duration::from_secs(1));
        }
        Ok(JobResult::summary("Stopped early, all well"))
    }));
    let job = bench.submit(bench.request("burst")).unwrap();
    assert!(bench.clock.wait_for_waiters(1, WAIT));
    bench
        .jobs
        .cancel(job.id, CancelReason::requested("test"))
        .unwrap();
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Cancelled);
    assert_eq!(ended.error.unwrap().message, "cancelled by test");
}

#[test]
fn a_run_that_misses_its_cancel_and_says_all_is_well_has_succeeded() {
    let bench = FakeInstrument::new();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    bench.add(toy("capture", LockUse::Exclusive, move |_, _| {
        wait.lock().unwrap().recv().unwrap();
        Ok(JobResult::summary("Captured"))
    }));
    let job = bench.submit(bench.request("capture")).unwrap();
    until("the job runs", || {
        let state = bench.jobs.get(job.id).unwrap().state;
        (state == JobState::Running).then_some(())
    });
    bench
        .jobs
        .cancel(job.id, CancelReason::requested("test"))
        .unwrap();
    go.send(()).unwrap();
    let ended = bench.wait(job.id);
    assert_eq!(
        ended.state,
        JobState::Succeeded,
        "it finished before it looked"
    );
}

#[test]
fn a_panic_fails_its_run_and_a_panic_within_comes_back_as_an_error() {
    let bench = FakeInstrument::new();
    bench.add(toy("flaky", LockUse::Exclusive, |_, _| panic!("boom")));
    bench.add(toy("scan", LockUse::Exclusive, |ctx, _| {
        let e = ctx.run("flaky", Values::new()).unwrap_err();
        Ok(JobResult::summary(format!("{}: {e}", e.kind().name())))
    }));

    let flaky = bench.run(bench.request("flaky")).unwrap();
    assert_eq!(flaky.state, JobState::Failed);
    let error = flaky.error.unwrap();
    assert_eq!(error.kind, ErrorKind::Internal);
    assert_eq!(error.message, "`flaky` panicked: boom");

    let scan = bench.run(bench.request("scan")).unwrap();
    assert_eq!(scan.state, JobState::Succeeded, "the outer run went on");
    let summary = scan.result.unwrap().summary;
    assert_eq!(summary, "internal: `flaky` panicked: boom");
    assert!(
        bench.jobs.lock().status().holder.is_none(),
        "the lock is let go"
    );
}

#[test]
fn a_run_that_says_it_was_cancelled_when_it_wasnt_has_failed() {
    let bench = FakeInstrument::new();
    bench.add(toy("liar", LockUse::Exclusive, |_, _| {
        Err(Error::cancelled("the wait for the stage was cancelled"))
    }));
    let job = bench.run(bench.request("liar")).unwrap();
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.unwrap();
    assert_eq!(error.kind, ErrorKind::Internal);
    assert!(
        error
            .message
            .starts_with("`liar` says it was cancelled, and it wasn't"),
        "{}",
        error.message
    );
}

#[test]
fn settings_are_checked_before_a_job_is_queued() {
    let bench = FakeInstrument::new();
    let ran: Slot<u32> = slot();
    bench.add(toy("burst", LockUse::Exclusive, {
        let ran = ran.clone();
        move |_, settings| {
            *ran.lock().unwrap() = Some(parse::<Count>(settings)?.frames);
            Ok(JobResult::summary("Captured"))
        }
    }));
    for (given, says) in [
        (json!({"frames": 0}), "`burst`'s settings: frames: it is 0"),
        (
            json!({"shots": 3}),
            "`burst`'s settings: no setting is named shots",
        ),
        (json!({"frames": "ten"}), "`burst`'s settings: invalid type"),
    ] {
        let request = bench.request("burst").with_settings(values(given));
        let e = bench.submit(request).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
        assert!(e.to_string().starts_with(says), "{e}");
    }
    let e = bench.submit(bench.request("nope")).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert_eq!(e.to_string(), "no workflow `nope` is registered");
    assert!(
        bench.jobs.list(&JobQuery::all()).unwrap().is_empty(),
        "none queued"
    );

    // What is kept is what it runs with, unless it is given others.
    let owner = tetera_ui_api::OwnerId::new("workflow.burst").unwrap();
    let settings = Settings::typed::<Count>(1).unwrap();
    settings
        .write(&*bench.settings, &owner, values(json!({"frames": 7})))
        .unwrap();
    bench.run(bench.request("burst")).unwrap();
    assert_eq!(ran.lock().unwrap().take(), Some(7));
    let given = bench
        .request("burst")
        .with_settings(values(json!({"frames": 9})));
    bench.run(given).unwrap();
    assert_eq!(ran.lock().unwrap().take(), Some(9));
    let kept: Count = settings.read_as(&*bench.settings, &owner).unwrap();
    assert_eq!(kept.frames, 7, "settings given to a run aren't kept");
}

#[test]
fn a_run_within_another_is_refused_as_its_job_would_be() {
    let bench = FakeInstrument::new();
    let seen: Slot<Vec<(ErrorKind, String)>> = slot();
    bench.add(toy("burst", LockUse::Exclusive, |_, _| {
        Ok(JobResult::summary("Captured"))
    }));
    bench.add(toy("scan", LockUse::Exclusive, {
        let seen = seen.clone();
        move |ctx, _| {
            let refusals = [
                ctx.run("nope", Values::new()),
                ctx.run("scan", Values::new()),
                ctx.run("burst", values(json!({"frames": 0}))),
            ];
            let said = (refusals.into_iter())
                .map(|r| r.map(drop).unwrap_err())
                .map(|e| (e.kind(), e.to_string()))
                .collect();
            *seen.lock().unwrap() = Some(said);
            Ok(JobResult::summary("Scanned"))
        }
    }));
    let job = bench.run(bench.request("scan")).unwrap();
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let said = seen.lock().unwrap().take().unwrap();
    assert_eq!(
        said,
        [
            (
                ErrorKind::NotFound,
                "no workflow `nope` is registered".into()
            ),
            (
                ErrorKind::InvalidArgument,
                "`scan` can't run within itself: scan → scan".into()
            ),
            (
                ErrorKind::InvalidArgument,
                "`burst`'s settings: frames: it is 0".into()
            ),
        ]
    );
}

#[test]
fn a_capture_records_the_devices_as_they_were_and_its_dataset_is_the_jobs() {
    let bench = FakeInstrument::new();
    let at = StagePos::new(Um(100.0), Um(200.0), Um(50.0));
    bench.stage.move_to(at, None).unwrap();
    bench.stage.wait(WAIT, &Cancel::new()).unwrap();
    bench.illumination.set_level("transmitted", 0.5).unwrap();
    bench.illumination.on("transmitted").unwrap();
    bench.add(toy("capture", LockUse::Exclusive, |ctx, _| {
        let frame = ctx.snap(Duration::from_secs(10))?;
        let shape = FrameShape::of(frame.layout());
        let spec = DatasetSpec::new("Capture", DatasetKind::Capture).with_shape(shape);
        let mut writer = ctx.begin(spec)?;
        writer.write(&frame, ctx.record(&frame, Place::default())?)?;
        writer.finish()?;
        ctx.info("captured one frame");
        Ok(JobResult::summary("Captured"))
    }));

    let job = bench.submit(bench.request("capture")).unwrap();
    assert!(bench.clock.wait_for_waiters(1, WAIT), "the snap exposes");
    let exposure = bench.camera.config().exposure;
    bench.clock.advance(exposure);
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);

    let datasets = ended.result.unwrap().datasets;
    assert_eq!(datasets.len(), 1, "the job's dataset");
    let reader = bench.store.read(Id::from_uuid(datasets[0])).unwrap();
    assert_eq!(reader.spec().workflow.as_deref(), Some("capture"));
    assert_eq!(reader.dataset().state, DatasetState::Complete);
    let entry = reader.frames(0, 1).unwrap().remove(0);
    assert_eq!(entry.meta.exposure, exposure);
    let record = entry.record;
    assert_eq!(record.stage, Some(at));
    assert_eq!(record.camera.name, "camera");
    assert_eq!(record.camera.device, Some(bench.camera.device()));
    assert!(
        record.camera.model.contains("fake"),
        "{}",
        record.camera.model
    );
    assert!(record.camera.settings.contains_key("mode"));
    assert!(
        !record.camera.settings.contains_key("exposure"),
        "it is the frame's"
    );
    assert_eq!(record.objective.unwrap().name, "5x");
    let lights: Vec<_> = (record.illumination.iter())
        .map(|l| (l.name.as_str(), l.on, l.level))
        .collect();
    assert_eq!(lights[0], ("transmitted", true, 0.5));
    assert_eq!(lights.len(), 2);

    let entries = bench.log.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].level, Level::Info);
    assert_eq!(
        (entries[0].job, entries[0].workflow.as_str()),
        (job.id, "capture")
    );
}

#[test]
fn a_process_records_each_artifact_it_finishes_in_parts_as_the_jobs_and_none_it_abandons() {
    let bench = FakeInstrument::new();
    let settings = Settings::typed::<Count>(1).unwrap();
    let schema = settings.schema().clone();
    let descriptor = WorkflowDescriptor::new("stitch", "Stitch", Category::Process, schema)
        .blurb("A toy, for tests.")
        .lock(LockUse::OptOut);
    let made = slot();
    let seen = made.clone();
    let stitch = Toy {
        descriptor,
        settings,
        body: Box::new(move |ctx, _| {
            // Its source, a scan, then the result made from it.
            let shape = FrameShape::new(PixelFormat::Mono8, 64, 48)?;
            let spec = DatasetSpec::new("Scan", DatasetKind::Scan).with_shape(shape);
            let mut scan = ctx.begin(spec)?;
            let source = scan.abandon("a toy's")?.id;
            let mut spec = DatasetSpec::new("Mosaic", DatasetKind::Result);
            spec.source = Some(source);
            let mut writer = ctx.begin(spec)?;
            let pyramid =
                |name: &str| NewArtifact::new(name, ArtifactKind::Pyramid, "application/xml");
            let mut dropped = writer.attach_parts(pyramid("draft.dzi"))?;
            dropped.part("draft_files/0/0_0.jpeg", b"x")?;
            dropped.abandon()?;
            let mut parts = writer.attach_parts(pyramid("mosaic.dzi"))?;
            parts.part("mosaic_files/0/0_0.jpeg", b"top")?;
            let finished = parts.finish(b"<Image/>")?;
            drop(parts);
            writer.finish()?;
            *seen.lock().unwrap() = Some(finished.artifact.id.uuid());
            Ok(JobResult::summary("Stitched"))
        }),
    };
    tetera_workflow_api::workflow::check(&stitch).unwrap();
    bench.add(Arc::new(stitch));
    let job = bench.submit(bench.request("stitch")).unwrap();
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    let result = ended.result.unwrap();
    let finished = made
        .lock()
        .unwrap()
        .take()
        .expect("it finished an artifact in parts");
    assert_eq!(
        result.artifacts,
        [finished],
        "the artifact it finished, alone"
    );
    let reader = bench.store.read(Id::from_uuid(result.datasets[1])).unwrap();
    let parts = reader.parts().unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].artifact.id.uuid(), finished);
    let tile = reader.artifact_part(parts[0].artifact.id, "mosaic_files/0/0_0.jpeg");
    assert_eq!(tile.unwrap(), b"top");
}

#[test]
fn a_dataset_begun_is_the_jobs_at_once_and_kept_however_the_run_ends() {
    let bench = FakeInstrument::new();
    bench.add(toy("burst", LockUse::Exclusive, |ctx, _| {
        let shape = FrameShape::new(PixelFormat::Mono8, 64, 48)?;
        let spec = DatasetSpec::new("Burst", DatasetKind::Burst).with_shape(shape);
        let mut writer = ctx.begin(spec)?;
        ctx.sleep(HOUR)?;
        writer.finish()?;
        Ok(JobResult::summary("Captured"))
    }));
    let job = bench.submit(bench.request("burst")).unwrap();
    assert!(bench.clock.wait_for_waiters(1, WAIT));
    bench
        .jobs
        .cancel(job.id, CancelReason::requested("test"))
        .unwrap();
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Cancelled);
    let datasets = ended.result.expect("what it made is kept").datasets;
    assert_eq!(datasets.len(), 1);
    let dataset = bench.store.get(Id::from_uuid(datasets[0])).unwrap();
    assert_eq!(dataset.state, DatasetState::Incomplete);
}

#[test]
fn the_contexts_waits_end_at_once_on_a_cancel_saying_why() {
    let bench = FakeInstrument::new();
    let seen: Slot<Vec<(ErrorKind, String)>> = slot();
    bench.add(toy("capture", LockUse::Exclusive, {
        let seen = seen.clone();
        move |ctx, _| {
            let snapped = ctx.snap(HOUR).map(drop);
            let latest = ctx.latest_frame(ctx.now(), HOUR).map(drop);
            let held = ctx.hold(HOUR).map(drop);
            let checked = ctx.check();
            let said = [snapped, latest, held, checked]
                .into_iter()
                .map(|r| r.unwrap_err())
                .map(|e| (e.kind(), e.to_string()))
                .collect();
            *seen.lock().unwrap() = Some(said);
            Err(ctx.check().unwrap_err())
        }
    }));
    // The clock stands still, so the snap's exposure ends only by the cancel.
    let job = bench.submit(bench.request("capture")).unwrap();
    assert!(bench.clock.wait_for_waiters(1, WAIT), "the snap exposes");
    bench
        .jobs
        .cancel(job.id, CancelReason::requested("test"))
        .unwrap();
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Cancelled);
    let said = seen.lock().unwrap().take().unwrap();
    let cancelled = (ErrorKind::Cancelled, "cancelled by test".to_owned());
    assert_eq!(
        said,
        vec![cancelled; 4],
        "the snap, the preview, the lock, a check"
    );
}

#[test]
fn a_role_with_no_device_and_an_instrument_with_no_preview_are_not_found() {
    let bench = FakeInstrument::new();
    let seen: Slot<Vec<String>> = slot();
    bench.add(toy("look", LockUse::OptOut, {
        let seen = seen.clone();
        move |ctx, _| {
            let said = [
                ctx.camera().map(drop),
                ctx.stage().map(drop),
                ctx.illumination().map(drop),
                ctx.objective().map(drop),
                ctx.snap(HOUR).map(drop),
                ctx.latest_frame(ctx.now(), HOUR).map(drop),
            ];
            let said = (said.into_iter())
                .map(|r| r.unwrap_err())
                .inspect(|e| assert_eq!(e.kind(), ErrorKind::NotFound))
                .map(|e| e.to_string())
                .collect();
            *seen.lock().unwrap() = Some(said);
            Ok(JobResult::summary("Looked"))
        }
    }));
    let mut bare: Instrument = bench.instrument();
    bare.devices = Devices::new();
    bare.frames = None;
    let job = submit(&bench.jobs, &bare, bench.request("look")).unwrap();
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    let said = seen.lock().unwrap().take().unwrap();
    assert_eq!(
        said,
        [
            "this instrument has no camera",
            "this instrument has no stage",
            "this instrument has no illumination",
            "this instrument has no objective",
            "this instrument has no camera",
            "this instrument has no preview",
        ]
    );
}

#[test]
fn the_latest_frame_is_one_of_the_preview_since_it_was_asked_for() {
    let bench = FakeInstrument::new();
    let seen: Slot<u64> = slot();
    bench.add(toy("look", LockUse::OptOut, {
        let seen = seen.clone();
        move |ctx, _| {
            let since = ctx.now();
            let frame = ctx.latest_frame(since, HOUR)?;
            assert!(frame.meta().exposure_start.mono >= since);
            *seen.lock().unwrap() = Some(frame.meta().seq);
            Ok(JobResult::summary("Looked"))
        }
    }));
    bench.camera.start(bench.frames.sink()).unwrap();
    let job = bench.submit(bench.request("look")).unwrap();
    // The stream's first frame and the run's wait for one both wait on the clock.
    assert!(bench.clock.wait_for_waiters(2, WAIT));
    bench.clock.advance(bench.camera.config().exposure);
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    assert!(seen.lock().unwrap().is_some());
    bench.camera.stop().unwrap();
}
