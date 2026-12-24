//! `capture` on the simulator, as the server runs it: the camera streaming into the
//! acquisition on the system's clock, at its defaults. Each test waits for what it looks
//! for, never for a time, and asserts no time taken.

mod common;

use common::{SAFETY, Sim, bytes, jpeg_size, output, read};
use std::sync::mpsc::RecvTimeoutError;
use tetera_ext_api::core::{Cancel, ErrorKind, StagePos, Um};
use tetera_ext_api::data::{ArtifactKind, DatasetKind, DatasetState, NewArtifact, Place, Store};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::{CancelReason, JobEvent, JobService, JobState};
use tetera_wf_capture::cards::{burst_downloads, capture_downloads};
use tetera_wf_capture::{ID, PREVIEW};

#[test]
fn a_capture_on_the_defaults_records_the_stages_position_and_the_exposure() {
    let sim = Sim::new();
    let target = StagePos::new(Um(1_250.0), Um(-480.0), Um(35.0));
    sim.stage.move_to(target, None).unwrap();
    let at = sim.stage.wait(SAFETY, &Cancel::new()).unwrap().position;
    let told = sim.acquisition.subscribe_captures();

    let job = sim.submit(serde_json::json!({})).unwrap();
    let job = sim.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let took = output(&job);
    assert_eq!(
        (took.kind, took.frames, took.missing),
        (DatasetKind::Capture, 1, 0)
    );
    assert_eq!(took.downloads, capture_downloads());
    let result = job.result.as_ref().unwrap();
    assert_eq!(
        result.datasets,
        [took.dataset.uuid()],
        "the job names its dataset"
    );
    assert_eq!(result.summary, "Captured a frame");

    let (dataset, frames, artifacts) = read(&*sim.store, took.dataset);
    assert_eq!(dataset.state, DatasetState::Complete);
    assert_eq!(dataset.kind, DatasetKind::Capture);
    assert_eq!(dataset.workflow.as_deref(), Some(ID));
    assert_eq!((dataset.frames, dataset.planned), (1, Some(1)));
    assert!(dataset.name.starts_with("Capture "), "{}", dataset.name);
    let [frame] = frames.as_slice() else {
        panic!("{} frames", frames.len())
    };
    assert_eq!(
        frame.record.stage,
        Some(at),
        "the stage's position, as it read"
    );
    assert_eq!(frame.meta.exposure, sim.camera.config().exposure);
    assert!(frame.meta.exposure > std::time::Duration::ZERO);
    assert_eq!(frame.record.place, Place::default());
    let model = &frame.record.camera.model;
    assert!(
        model.starts_with(&sim.camera.capabilities().model),
        "{model}"
    );

    // Its preview, of its full frame, and its thumbnail.
    let preview = artifacts.iter().find(|a| a.name == PREVIEW).unwrap();
    assert_eq!(
        (preview.kind, preview.frame),
        (ArtifactKind::Preview, Some(0))
    );
    let layout = sim
        .camera
        .capabilities()
        .layout(&sim.camera.config())
        .unwrap();
    let full = (layout.width, layout.height);
    assert_eq!(jpeg_size(&bytes(&*sim.store, took.dataset, PREVIEW)), full);
    let thumbnail = NewArtifact::thumbnail_jpeg().name;
    let (w, h) = jpeg_size(&bytes(&*sim.store, took.dataset, &thumbnail));
    assert_eq!(w.max(h), 320, "{w} × {h}");
    assert_eq!(artifacts.len(), 2, "{artifacts:?}");

    // Through the capture buffer, which told the live image, and left nothing in it.
    let captured = told.recv_timeout(SAFETY).expect("the capture is told");
    assert!(told.try_recv().is_err(), "once");
    assert!(
        sim.acquisition.captures().is_empty(),
        "{} is saved",
        captured.id
    );
}

#[test]
fn a_burst_of_10_keeps_every_frame_in_order_each_with_its_preview() {
    let sim = Sim::new();
    let job = sim.submit(serde_json::json!({ "frames": 10 })).unwrap();
    let job = sim.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let took = output(&job);
    assert_eq!((took.kind, took.frames), (DatasetKind::Burst, 10));
    assert_eq!(took.downloads, burst_downloads());

    let (dataset, frames, artifacts) = read(&*sim.store, took.dataset);
    assert_eq!(dataset.state, DatasetState::Complete);
    assert_eq!((dataset.frames, dataset.planned), (10, Some(10)));
    assert!(dataset.name.starts_with("Burst "), "{}", dataset.name);
    let places: Vec<Place> = frames.iter().map(|f| f.record.place).collect();
    let numbered: Vec<Place> = (0..10).map(Place::burst).collect();
    assert_eq!(places, numbered);
    for pair in frames.windows(2) {
        let (a, b) = (&pair[0].meta, &pair[1].meta);
        assert!(
            b.seq > a.seq,
            "in the camera's order: {} then {}",
            a.seq,
            b.seq
        );
        assert!(b.exposure_start.mono > a.exposure_start.mono);
    }
    // Every frame the camera lost between them is counted, as each frame's metadata says.
    let lost: u64 = frames[1..].iter().map(|f| f.meta.dropped_before).sum();
    assert_eq!(took.missing, lost);

    let mut previews: Vec<(String, Option<u64>)> = (artifacts.iter())
        .filter(|a| a.kind == ArtifactKind::Preview)
        .map(|a| (a.name.clone(), a.frame))
        .collect();
    previews.sort();
    let each: Vec<(String, Option<u64>)> = (0..10)
        .map(|i| (format!("preview-{i:04}.jpg"), Some(i)))
        .collect();
    assert_eq!(previews, each);
    let thumbnails = artifacts
        .iter()
        .filter(|a| a.kind == ArtifactKind::Thumbnail);
    assert_eq!(thumbnails.count(), 1);
    let last = bytes(&*sim.store, took.dataset, "preview-0009.jpg");
    assert_eq!(
        jpeg_size(&last),
        (frames[9].meta.roi.width, frames[9].meta.roi.height)
    );
}

#[test]
fn a_burst_cancelled_part_way_is_kept_incomplete_with_every_frame_it_took() {
    let sim = Sim::new();
    let events = sim.jobs.subscribe();
    let job = sim.submit(serde_json::json!({ "frames": 1000 })).unwrap();

    // Once five frames are written.
    loop {
        match events.recv_timeout(SAFETY) {
            Ok(JobEvent::Progress { id, progress })
                if id == job.id
                    && progress.message.starts_with("Took")
                    && progress.items.is_some_and(|i| i.done >= 5) =>
            {
                break;
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => panic!("no fifth frame: {:?}", sim.jobs.get(job.id)),
            Err(RecvTimeoutError::Disconnected) => panic!("the jobs' events ended"),
        }
    }
    sim.jobs
        .cancel(job.id, CancelReason::requested("test"))
        .unwrap();
    let job = sim.wait(job.id);
    assert_eq!(job.state, JobState::Cancelled, "{:?}", job.error);
    let error = job.error.as_ref().unwrap();
    assert_eq!(
        (error.kind, error.message.as_str()),
        (ErrorKind::Cancelled, "cancelled by test")
    );

    // Its dataset is the job's, kept, incomplete, with every frame it wrote.
    let result = job
        .result
        .as_ref()
        .expect("a cancelled job keeps what it recorded");
    let [dataset] = result.datasets.as_slice() else {
        panic!("{:?}", result.datasets)
    };
    let id = tetera_ext_api::core::Id::from_uuid(*dataset);
    let (dataset, frames, artifacts) = read(&*sim.store, id);
    assert_eq!(dataset.state, DatasetState::Incomplete);
    assert_eq!(dataset.reason.as_deref(), Some("cancelled by test"));
    assert_eq!(dataset.planned, Some(1000));
    assert!(
        (5..1000).contains(&dataset.frames),
        "{} frames",
        dataset.frames
    );
    assert_eq!(frames.len() as u64, dataset.frames);
    let places: Vec<Place> = frames.iter().map(|f| f.record.place).collect();
    let numbered: Vec<Place> = (0..dataset.frames as u32).map(Place::burst).collect();
    assert_eq!(places, numbered);
    // The first frame's preview and the thumbnail were made with it.
    assert!(artifacts.iter().any(|a| a.name == "preview-0000.jpg"));
    assert!(artifacts.iter().any(|a| a.kind == ArtifactKind::Thumbnail));
    assert!(sim.store.get(id).is_ok());
}

#[test]
fn a_capture_and_a_burst_follow_each_other_and_the_stream_keeps_on() {
    let sim = Sim::new();
    for settings in [
        serde_json::json!({ "frames": 3, "name": "Three" }),
        serde_json::json!({ "name": "One" }),
    ] {
        let job = sim.submit(settings).unwrap();
        let job = sim.wait(job.id);
        assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    }
    let names: Vec<String> = (sim.store.list(&Default::default()).unwrap().datasets)
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(names, ["One", "Three"], "the newest first");
    assert!(
        sim.acquisition.is_streaming(),
        "{:?}",
        sim.acquisition.stream_error()
    );
}
