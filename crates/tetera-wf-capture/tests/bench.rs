//! `capture` on the HAL's fakes, on a manual clock: each test moves the clock itself, once
//! the waits it moves are on it, so every frame, flash and cancel lands where the test
//! puts it.

mod common;

use common::{
    Bench, Refusing, SAFETY, Scratch, bytes, engine, installed, jpeg_size, ms, output, read, said,
};
use std::sync::Arc;
use tetera_acquire::Acquisition;
use tetera_ext_api::core::{Clock, ErrorKind, Id};
use tetera_ext_api::data::record::LightRecord;
use tetera_ext_api::data::{ArtifactKind, DatasetKind, DatasetState, Place, Store};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::camera::CameraFault;
use tetera_ext_api::hal::illumination::{Illumination, IlluminationEvent, LightState};
use tetera_ext_api::job::{CancelReason, Job, JobService, JobState};
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_api::workflow::{Device, Devices, Request, run};
use tetera_wf_capture::ID;

/// The dataset job `job` recorded, which a failed or cancelled job keeps too.
fn its_dataset(job: &Job) -> Id<tetera_ext_api::data::Dataset> {
    let result = job.result.as_ref().expect("the job keeps what it recorded");
    let [dataset] = result.datasets.as_slice() else {
        panic!("{:?}", result.datasets)
    };
    Id::from_uuid(*dataset)
}

#[test]
fn a_capture_with_the_flash_lights_its_frame_records_it_flashed_and_ends_after_it() {
    // A frame time of 20 ms, so a flash of 60 ms.
    let bench = Bench::new(ms(20));
    let flashes = bench.bench.illumination.subscribe();
    let job = bench
        .submit(serde_json::json!({ "flash": true, "flash_level": 0.6 }))
        .unwrap();
    // The flash's end and the snap.
    bench.step(2, ms(20));
    // The flash's end and the run's wait for it.
    bench.step(2, ms(40));
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);

    let flash = flashes.recv_timeout(SAFETY).unwrap();
    let IlluminationEvent::Flash {
        channel,
        level,
        duration,
    } = flash
    else {
        panic!("{flash:?}")
    };
    assert_eq!(
        (channel.as_str(), level, duration),
        ("transmitted", 0.6, ms(60))
    );
    let light = bench.bench.illumination.state("transmitted").unwrap();
    assert_eq!(light, LightState::OFF, "as it was");

    let (_, frames, _) = read(&*bench.bench.store, output(&job).dataset);
    let lights = &frames[0].record.illumination;
    let lit = lights.iter().find(|l| l.name == "transmitted").unwrap();
    let flashed = LightRecord {
        on: true,
        level: 0.6,
        flash: true,
        ..lit.clone()
    };
    assert_eq!(lit, &flashed);
    let other = lights.iter().find(|l| l.name == "reflected").unwrap();
    assert!(!other.flash && !other.on, "{other:?}");
    assert!(bench.acquisition.captures().is_empty());
}

#[test]
fn a_flash_the_light_cant_give_is_refused_before_anything_is_taken() {
    let bench = Bench::new(ms(20));
    let refused = |job: Job, kind: ErrorKind, says: &str| {
        let job = bench.wait(job.id);
        assert_eq!(job.state, JobState::Failed);
        let error = job.error.unwrap();
        assert_eq!(error.kind, kind, "{}", error.message);
        assert!(error.message.contains(says), "{}", error.message);
    };
    let flash = |more: serde_json::Value| {
        let mut settings = serde_json::json!({ "flash": true });
        settings
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        settings
    };

    let job = bench.submit(flash(serde_json::json!({ "flash_channel": "reflected" })));
    refused(
        job.unwrap(),
        ErrorKind::InvalidArgument,
        "\"reflected\" doesn't flash",
    );
    let job = bench.submit(flash(serde_json::json!({ "flash_channel": "ultraviolet" })));
    refused(
        job.unwrap(),
        ErrorKind::InvalidArgument,
        "no channel \"ultraviolet\"",
    );

    // Without a light.
    let devices = Devices::new()
        .with(Device::Stage(bench.bench.stage.clone()))
        .with(Device::Camera(bench.bench.camera.clone()));
    let unlit = bench.instrument(bench.bench.store.clone(), devices);
    let request = bench.request(flash(serde_json::json!({})));
    let job = run::submit(&bench.bench.jobs, &unlit, request).unwrap();
    refused(job, ErrorKind::NotFound, "flash");

    // A frame of 400 ms needs 1.2 s, and the light flashes for at most 1 s.
    let mut config = bench.bench.camera.config();
    config.exposure = ms(400);
    bench.bench.camera.configure(&config).unwrap();
    let job = bench.submit(flash(serde_json::json!({}))).unwrap();
    refused(
        job,
        ErrorKind::InvalidArgument,
        "flashes for at most 1000 ms",
    );

    // Each ended with the clock where it began: no frame was taken.
    let page = bench.bench.store.list(&Default::default()).unwrap();
    assert!(page.datasets.is_empty(), "{:?}", page.datasets);
    assert!(bench.acquisition.captures().is_empty());
    let light = bench.bench.illumination.state("transmitted").unwrap();
    assert_eq!(light, LightState::OFF);
}

#[test]
fn settings_out_of_their_ranges_are_refused_as_the_run_is_asked_for() {
    let bench = Bench::new(ms(20));
    for (settings, says) in [
        (
            serde_json::json!({ "frames": 0 }),
            "frames: 1 to 1000, not 0",
        ),
        (
            serde_json::json!({ "frames": 1001 }),
            "frames: 1 to 1000, not 1001",
        ),
        (
            serde_json::json!({ "frames": 2, "flash": true }),
            "a burst can't flash",
        ),
        (
            serde_json::json!({ "flash": true, "flash_level": 0.0 }),
            "a flash at 0 lights nothing",
        ),
        (
            serde_json::json!({ "flash_level": 1.5 }),
            "flash_level: 0 to 1, not 1.5",
        ),
        (serde_json::json!({ "name": " Slide 3" }), "name:"),
        (serde_json::json!({ "frames": -1 }), "-1"),
        (serde_json::json!({ "exposure": 20 }), "exposure"),
    ] {
        let e = bench.submit(settings.clone()).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{settings}: {e}");
        assert!(e.to_string().contains(says), "{settings}: {e}");
    }
    let page = bench.bench.store.list(&Default::default()).unwrap();
    assert!(page.datasets.is_empty());
}

#[test]
fn a_burst_with_the_stream_off_snaps_every_frame_one_after_another() {
    let bench = Bench::new(ms(20));
    let job = bench
        .submit(serde_json::json!({ "frames": 10, "name": "Ten" }))
        .unwrap();
    for _ in 0..10 {
        bench.step(1, ms(20));
    }
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let took = output(&job);
    assert_eq!(
        (took.kind, took.frames, took.missing),
        (DatasetKind::Burst, 10, 0)
    );
    assert_eq!(
        job.result.as_ref().unwrap().summary,
        "Captured a burst of 10 frames"
    );

    let (dataset, frames, artifacts) = read(&*bench.bench.store, took.dataset);
    assert_eq!(dataset.name, "Ten");
    assert_eq!(dataset.state, DatasetState::Complete);
    let starts: Vec<u64> = (frames.iter())
        .map(|f| f.meta.exposure_start.mono.as_duration().as_millis() as u64)
        .collect();
    assert_eq!(starts, (0..10).map(|i| i * 20).collect::<Vec<_>>());
    let places: Vec<Place> = frames.iter().map(|f| f.record.place).collect();
    assert_eq!(places, (0..10).map(Place::burst).collect::<Vec<_>>());
    let previews = artifacts.iter().filter(|a| a.kind == ArtifactKind::Preview);
    assert_eq!(previews.count(), 10);
    let nine = bytes(&*bench.bench.store, took.dataset, "preview-0009.jpg");
    assert_eq!(jpeg_size(&nine), (640, 480));
}

#[test]
fn a_snapped_burst_cancelled_half_way_is_kept_incomplete_with_its_five_frames() {
    let bench = Bench::new(ms(20));
    let job = bench.submit(serde_json::json!({ "frames": 10 })).unwrap();
    for _ in 0..5 {
        bench.step(1, ms(20));
    }
    // The sixth snap is waiting.
    assert!(bench.bench.clock.wait_for_waiters(1, SAFETY));
    let reason = CancelReason::requested("test");
    bench.bench.jobs.cancel(job.id, reason).unwrap();
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Cancelled, "{:?}", job.error);
    let error = job.error.as_ref().unwrap();
    assert_eq!(error.message, "cancelled by test");

    let (dataset, frames, artifacts) = read(&*bench.bench.store, its_dataset(&job));
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!(dataset.reason.as_deref(), Some("cancelled by test"));
    assert_eq!((dataset.frames, dataset.planned), (5, Some(10)));
    assert_eq!(frames.len(), 5);
    let names: Vec<&str> = artifacts.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        ["preview-0000.jpg", "thumbnail.jpg"],
        "made with the first frame"
    );
}

/// Steps a streaming bench's camera one frame of `frame_time` on, once the camera and the
/// burst's reader both wait for it.
fn next_frame(bench: &Bench, frame_time: std::time::Duration) {
    bench.step(2, frame_time);
}

#[test]
fn a_streamed_burst_counts_the_frames_the_camera_lost_between_its_own() {
    let bench = Bench::streaming(ms(20));
    let events = bench.bench.jobs.subscribe();
    let job = bench.submit(serde_json::json!({ "frames": 6 })).unwrap();
    for done in 1..=3 {
        next_frame(&bench, ms(20));
        said(&events, job.id, &format!("Took {done} of 6 frames"));
    }
    // The next two are lost; the one after them is the burst's fourth.
    bench.bench.camera.inject(CameraFault::DropFrames(2));
    for _ in 0..3 {
        next_frame(&bench, ms(20));
    }
    said(&events, job.id, "Took 4 of 6 frames");
    for done in 5..=6 {
        next_frame(&bench, ms(20));
        said(&events, job.id, &format!("Took {done} of 6 frames"));
    }
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let took = output(&job);
    assert_eq!((took.frames, took.missing), (6, 2));
    assert_eq!(
        job.result.as_ref().unwrap().summary,
        "Captured a burst of 6 frames; the camera lost 2 between them"
    );

    let (_, frames, artifacts) = read(&*bench.bench.store, took.dataset);
    let lost: Vec<u64> = frames.iter().map(|f| f.meta.dropped_before).collect();
    assert_eq!(lost, [0, 0, 0, 2, 0, 0]);
    let seqs: Vec<u64> = frames
        .iter()
        .map(|f| f.meta.seq - frames[0].meta.seq)
        .collect();
    assert_eq!(seqs, [0, 1, 2, 5, 6, 7]);
    let previews = artifacts.iter().filter(|a| a.kind == ArtifactKind::Preview);
    assert_eq!(previews.count(), 6);
    assert!(bench.acquisition.is_streaming(), "the stream keeps on");
}

#[test]
fn a_streamed_burst_cancelled_half_way_is_kept_incomplete_with_its_five_frames() {
    let bench = Bench::streaming(ms(20));
    let events = bench.bench.jobs.subscribe();
    let job = bench.submit(serde_json::json!({ "frames": 10 })).unwrap();
    for done in 1..=5 {
        next_frame(&bench, ms(20));
        said(&events, job.id, &format!("Took {done} of 10 frames"));
    }
    let reason = CancelReason::requested("test");
    bench.bench.jobs.cancel(job.id, reason).unwrap();
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Cancelled, "{:?}", job.error);
    assert_eq!(job.error.as_ref().unwrap().message, "cancelled by test");

    let (dataset, frames, _) = read(&*bench.bench.store, its_dataset(&job));
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!(dataset.reason.as_deref(), Some("cancelled by test"));
    assert_eq!((dataset.frames, frames.len()), (5, 5));
    assert!(bench.acquisition.is_streaming(), "the stream keeps on");
    // The burst's subscription is gone with it: the stream runs on, and nothing waits for
    // its frames but the camera.
    next_frame_alone(&bench);
}

/// Steps a streaming bench's camera one frame on with nothing else waiting.
fn next_frame_alone(bench: &Bench) {
    bench.step(1, ms(20));
    assert!(bench.bench.clock.wait_for_waiters(1, SAFETY));
    assert_eq!(bench.bench.clock.waiting(), 1);
}

#[test]
fn a_capture_cancelled_as_it_waits_for_its_frame_keeps_nothing_and_says_why() {
    let bench = Bench::new(ms(20));
    let job = bench.submit(serde_json::json!({})).unwrap();
    // The snap is waiting.
    assert!(bench.bench.clock.wait_for_waiters(1, SAFETY));
    let reason = CancelReason::requested("test");
    bench.bench.jobs.cancel(job.id, reason).unwrap();
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Cancelled, "{:?}", job.error);
    assert_eq!(job.error.as_ref().unwrap().message, "cancelled by test");
    let page = bench.bench.store.list(&Default::default()).unwrap();
    assert!(page.datasets.is_empty());
    assert!(bench.acquisition.captures().is_empty());
}

#[test]
fn a_streamed_burst_takes_its_frames_from_when_it_was_asked_for() {
    let bench = Bench::streaming(ms(20));
    // Half-way through the camera's first frame, exposed from 0 to 20 ms.
    bench.step(1, ms(10));
    let events = bench.bench.jobs.subscribe();
    let job = bench.submit(serde_json::json!({ "frames": 2 })).unwrap();
    // The first frame ends: it began before the burst, which skips it.
    next_frame(&bench, ms(10));
    for done in 1..=2 {
        next_frame(&bench, ms(20));
        said(&events, job.id, &format!("Took {done} of 2 frames"));
    }
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let (_, frames, _) = read(&*bench.bench.store, output(&job).dataset);
    let starts: Vec<u128> = (frames.iter())
        .map(|f| f.meta.exposure_start.mono.as_duration().as_millis())
        .collect();
    assert_eq!(starts, [20, 40]);
}

#[test]
fn a_streamed_burst_whose_store_fails_ends_at_once_kept_incomplete() {
    let bench = Bench::streaming(ms(20));
    let store = Arc::new(Refusing::new(bench.bench.store.clone(), 2));
    let instrument = bench.instrument(store, bench.bench.devices());
    let events = bench.bench.jobs.subscribe();
    let request = bench.request(serde_json::json!({ "frames": 10 }));
    let job = run::submit(&bench.bench.jobs, &instrument, request).unwrap();
    for done in 1..=2 {
        next_frame(&bench, ms(20));
        said(&events, job.id, &format!("Took {done} of 10 frames"));
    }
    // The third is refused, and the burst ends without waiting for a fourth.
    next_frame(&bench, ms(20));
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Failed);
    assert_eq!(
        job.error.as_ref().map(|e| e.kind),
        Some(ErrorKind::Hardware)
    );
    let (dataset, frames, _) = read(&*bench.bench.store, its_dataset(&job));
    assert_eq!(dataset.state, DatasetState::Incomplete);
    let reason = dataset.reason.as_deref().unwrap_or_default();
    assert!(reason.contains("the disk is full"), "{reason}");
    assert_eq!((dataset.frames, frames.len()), (2, 2));
    next_frame_alone(&bench);
}

#[test]
fn a_capture_whose_save_fails_leaves_nothing_in_memory_and_its_dataset_incomplete() {
    let bench = Bench::new(ms(20));
    let store = Arc::new(Refusing::new(bench.bench.store.clone(), 0));
    let instrument = bench.instrument(store, bench.bench.devices());
    let request = bench.request(serde_json::json!({}));
    let job = run::submit(&bench.bench.jobs, &instrument, request).unwrap();
    bench.step(1, ms(20));
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.as_ref().unwrap();
    assert_eq!(error.kind, ErrorKind::Hardware, "{}", error.message);
    assert!(
        error.message.contains("the disk is full"),
        "{}",
        error.message
    );
    assert!(
        bench.acquisition.captures().is_empty(),
        "nothing would save it later"
    );

    let (dataset, frames, _) = read(&*bench.bench.store, its_dataset(&job));
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert!(
        dataset
            .reason
            .as_ref()
            .unwrap()
            .contains("the disk is full")
    );
    assert!(frames.is_empty());
}

#[test]
fn a_burst_whose_store_fails_part_way_is_kept_incomplete_with_the_frames_it_wrote() {
    let bench = Bench::new(ms(20));
    let store = Arc::new(Refusing::new(bench.bench.store.clone(), 3));
    let instrument = bench.instrument(store, bench.bench.devices());
    let request = bench.request(serde_json::json!({ "frames": 10 }));
    let job = run::submit(&bench.bench.jobs, &instrument, request).unwrap();
    for _ in 0..4 {
        bench.step(1, ms(20));
    }
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Failed);
    assert_eq!(
        job.error.as_ref().map(|e| e.kind),
        Some(ErrorKind::Hardware)
    );

    let (dataset, frames, _) = read(&*bench.bench.store, its_dataset(&job));
    assert_eq!(dataset.state, DatasetState::Incomplete);
    let reason = dataset.reason.as_deref().unwrap_or_default();
    assert!(reason.contains("the disk is full"), "{reason}");
    assert_eq!((dataset.frames, frames.len()), (3, 3));
}

#[test]
fn a_capture_whose_camera_is_gone_fails_and_keeps_nothing() {
    let bench = Bench::new(ms(20));
    bench.bench.camera.inject(CameraFault::Disconnect);
    let job = bench.submit(serde_json::json!({})).unwrap();
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Failed);
    let error = job.error.as_ref().unwrap();
    assert_eq!(error.kind, ErrorKind::Hardware, "{}", error.message);
    assert!(
        error.message.contains("capturing to memory"),
        "{}",
        error.message
    );
    let page = bench.bench.store.list(&Default::default()).unwrap();
    assert!(page.datasets.is_empty());
    assert!(bench.acquisition.captures().is_empty());
}

#[test]
fn a_burst_into_the_disk_store_reads_its_frames_back_for_their_previews() {
    let scratch = Scratch::new();
    let bench = Bench::new(ms(20));
    let clock: Arc<dyn Clock> = Arc::new(bench.bench.clock.clone());
    let store = tetera_store::open(&scratch.0, clock).unwrap();
    let project = store.ensure_project("Bench").unwrap().id;
    let instrument = bench.instrument(store.clone(), bench.bench.devices());
    let settings = common::values(serde_json::json!({ "frames": 3 }));
    let request = Request::new(ID, project, "test").with_settings(settings);
    let job = run::submit(&bench.bench.jobs, &instrument, request).unwrap();
    for _ in 0..3 {
        bench.step(1, ms(20));
    }
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let took = output(&job);
    let (dataset, frames, _) = read(&*store, took.dataset);
    assert_eq!((dataset.state, frames.len()), (DatasetState::Complete, 3));
    for i in 0..3 {
        let preview = bytes(&*store, took.dataset, &format!("preview-{i:04}.jpg"));
        assert_eq!(jpeg_size(&preview), (640, 480), "frame {i}'s");
    }
}

#[test]
fn an_instrument_with_no_camera_refuses_a_capture_as_not_found() {
    let bench = FakeInstrument::new();
    let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
    let acquisition = Arc::new(Acquisition::start(None, engine(), clock).unwrap());
    let registrar = installed(&acquisition);
    bench.add(registrar.workflows().get(ID).unwrap().item.clone());
    for frames in [1, 5] {
        let request = bench
            .request(ID)
            .with_settings(common::values(serde_json::json!({ "frames": frames })));
        let job = bench.run(request).unwrap();
        assert_eq!(job.state, JobState::Failed);
        let error = job.error.as_ref().unwrap();
        assert_eq!(error.kind, ErrorKind::NotFound, "{}", error.message);
        assert!(error.message.contains("no camera"), "{}", error.message);
    }
}
