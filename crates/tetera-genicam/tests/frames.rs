//! What reaches the sink: every format unpacked, BGR given as RGB, rows without their
//! padding, the sites an ROI and a binning say; frames stamped truly, from the camera's
//! ticks where it has them and from their arrival where it hasn't; and each frame lost
//! said, with its reason.

mod common;

use common::{rig, rig_with};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_core::frame::Binning;
use tetera_core::{Frame, MonoTime, Rect, UtcTime};
use tetera_genicam::Settings;
use tetera_genicam::fake::{Fault, Shape, pattern};
use tetera_hal::contract::WAIT;
use tetera_hal::{BinningMode, Camera, CameraConfig, CameraEvent, DropReason, FrameSink};

/// That `frame` holds the fake's picture of the sites `roi` and `binning` say.
fn holds_the_picture(frame: &Frame, roi: Rect, binning: Binning) {
    let layout = *frame.layout();
    let format = layout.format;
    let (samples, bytes) = (format.samples_per_pixel(), format.bytes_per_sample());
    let most = (1u32 << format.significant_bits().expect("bits")) - 1;
    let data = frame.data();
    for j in 0..layout.height {
        for i in 0..layout.width {
            let x = roi.x + i * u32::from(binning.x);
            let y = roi.y + j * u32::from(binning.y);
            for c in 0..samples {
                let want = u32::from(pattern(x, y, c)) & most;
                let at = j as usize * layout.stride + (i as usize * samples + c) * bytes;
                let got = match bytes {
                    2 => u32::from(u16::from_le_bytes([data[at], data[at + 1]])),
                    _ => u32::from(data[at]),
                };
                assert_eq!(got, want, "{format:?}: sample {c} of ({i}, {j})");
            }
        }
    }
}

#[test]
fn every_format_of_every_shape_reaches_the_sink_as_the_hal_has_it() {
    for shape in [Shape::Full, Shape::Pylon, Shape::Vimba, Shape::Old] {
        let rig = rig(shape);
        let caps = rig.camera.capabilities();
        let mode = &caps.modes[0];
        for f in &mode.formats {
            let config = CameraConfig {
                format: f.format,
                ..caps.default_config()
            };
            rig.camera.configure(&config).expect("a format it gives");
            let frame = rig.snap();
            assert_eq!(*frame.layout(), caps.layout(&config).expect("its layout"));
            let whole = Rect::new(0, 0, mode.width, mode.height);
            holds_the_picture(&frame, whole, Binning::NONE);
        }
    }
}

#[test]
fn an_roi_and_a_binning_read_the_sites_they_say() {
    let rig = rig(Shape::Full);
    let caps = rig.camera.capabilities();
    let roi = Rect::new(64, 48, 256, 192);
    let binning = Binning { x: 2, y: 2 };
    let config = CameraConfig {
        binning,
        binning_mode: BinningMode::Average,
        roi: Some(roi),
        ..caps.default_config()
    };
    rig.camera.configure(&config).expect("a binned ROI");
    let frame = rig.snap();
    assert_eq!((frame.layout().width, frame.layout().height), (128, 96));
    assert_eq!((frame.meta().roi, frame.meta().binning), (roi, binning));
    holds_the_picture(&frame, roi, binning);
}

/// The difference between two times, in ns either way.
fn apart(a: MonoTime, b: MonoTime) -> u64 {
    a.0.abs_diff(b.0)
}

#[test]
fn frames_are_stamped_from_the_cameras_ticks_where_it_has_them() {
    let rig = rig(Shape::Full);
    let (period, latency) = (rig.sdk.frame_time(), rig.sdk.latency());
    let frames = rig.stream();
    let truth = |k: u32| MonoTime::ZERO.saturating_add(period * k);
    for k in 0..3 {
        let frame = rig.frame(&frames);
        let meta = frame.meta();
        assert!(
            apart(meta.exposure_start.mono, truth(k)) <= 1_000,
            "frame {k}: {meta:?}"
        );
        assert_eq!(
            meta.exposure_end,
            meta.exposure_start.mono.saturating_add(meta.exposure)
        );
        let utc = UtcTime::UNIX_EPOCH.saturating_add(meta.exposure_start.mono.as_duration());
        assert_eq!(meta.exposure_start.utc, utc, "the clock's UTC then");
    }
    // A frame that comes late keeps its true start.
    rig.sdk.fault(Fault::Late(Duration::from_millis(5)));
    rig.tick_late(2, Duration::from_millis(5));
    let late = frames.recv_timeout(WAIT).expect("the late frame");
    assert!(apart(late.meta().exposure_start.mono, truth(3)) <= 1_000);
    assert_eq!(latency, rig.sdk.latency());
    rig.camera.stop().expect("it stops");
}

#[test]
fn frames_are_stamped_from_their_arrival_where_the_camera_stamps_none() {
    for (shape, fault) in [
        (Shape::Pylon, None),
        (Shape::Vimba, Some(Fault::ZeroStamps)),
    ] {
        let rig = rig(shape);
        if let Some(fault) = fault {
            rig.sdk.fault(fault);
        }
        let period = rig.sdk.frame_time();
        let frames = rig.stream();
        let truth = |k: u32| MonoTime::ZERO.saturating_add(period * k);
        for k in 0..2 {
            let start = rig.frame(&frames).meta().exposure_start.mono;
            assert!(apart(start, truth(k)) <= 1_000, "{shape:?} frame {k}");
        }
        // A frame that comes late seems to have started late, and the next doesn't.
        let late = Duration::from_millis(5);
        rig.sdk.fault(Fault::Late(late));
        rig.tick_late(2, late);
        let start = frames
            .recv_timeout(WAIT)
            .expect("the late frame")
            .meta()
            .exposure_start
            .mono;
        let seems = truth(2).saturating_add(late);
        assert!(
            apart(start, seems) <= 1_000,
            "{shape:?}: {start:?}, not {seems:?}"
        );
        rig.tick(2);
        let next = frames
            .recv_timeout(WAIT)
            .expect("the next")
            .meta()
            .exposure_start
            .mono;
        assert!(apart(next, truth(3)) <= 1_000, "{shape:?}");
        rig.camera.stop().expect("it stops");
    }
}

/// The next frame lost, as the camera says it.
fn dropped(rig: &common::Rig) -> (u64, DropReason) {
    rig.until(|e| match e {
        CameraEvent::Dropped { count, reason } => Some((*count, *reason)),
        _ => None,
    })
}

#[test]
fn a_stamp_never_goes_back_though_the_exposure_grows() {
    let rig = rig(Shape::Pylon);
    let frames = rig.stream();
    rig.frame(&frames);
    let last = rig.frame(&frames).meta().exposure_start.mono;
    // The stream plans its next frame, at the exposure it has then, before it waits for it
    // on the clock beside the keeper. Only once both wait is the exposure made longer, so
    // that the frame on its way is the shorter's, however late the stream's thread runs: a
    // frame planned at the longer would come after the rig's next frame time, and the clock
    // would never reach it.
    assert!(
        rig.clock.wait_for_waiters(2, WAIT),
        "the stream and the keeper wait"
    );
    let longer = CameraConfig {
        exposure: Duration::from_millis(30),
        ..rig.camera.config()
    };
    rig.camera
        .configure(&longer)
        .expect("a longer exposure, live");
    // The frame on its way was exposed for the shorter: its arrival, less the longer
    // exposure, falls before the last frame's start.
    let next = rig.frame(&frames).meta().exposure_start.mono;
    assert!(next >= last, "{next:?} before {last:?}");
    rig.camera.stop().expect("it stops");
}

#[test]
fn frames_the_link_lost_are_counted_from_the_cameras_numbers() {
    let rig = rig(Shape::Full);
    let frames = rig.stream();
    let first = rig.frame(&frames).meta().seq;
    rig.sdk.fault(Fault::SkipIds(2));
    let frame = rig.frame(&frames);
    assert_eq!(dropped(&rig), (2, DropReason::Missed));
    assert_eq!(
        (frame.meta().seq, frame.meta().dropped_before),
        (first + 3, 2),
        "numbered as the camera sent them"
    );
    rig.camera.stop().expect("it stops");
}

#[test]
fn a_frame_with_parts_missing_or_the_wrong_size_is_lost_and_said() {
    for (fault, reason) in [
        (Fault::Incomplete(1), DropReason::Broken),
        (Fault::Malformed(1), DropReason::Malformed),
    ] {
        let rig = rig(Shape::Old);
        let frames = rig.stream();
        let first = rig.frame(&frames).meta().seq;
        rig.sdk.fault(fault);
        rig.tick(2);
        assert_eq!(dropped(&rig), (1, reason));
        let next = rig.frame(&frames);
        assert_eq!(
            (next.meta().seq, next.meta().dropped_before),
            (first + 2, 1)
        );
        rig.camera.stop().expect("it stops");
    }
}

#[test]
fn a_sink_that_keeps_every_frame_loses_the_next_for_want_of_a_buffer() {
    let settings = Settings {
        pool: 2,
        ..Settings::default()
    };
    let rig = rig_with(Shape::Full, settings);
    let kept = Arc::new(Mutex::new(Vec::new()));
    let (came, coming) = channel();
    let keeping = kept.clone();
    let sink: Arc<dyn FrameSink> = Arc::new(move |frame: Frame| {
        keeping.lock().unwrap().push(frame);
        let _ = came.send(());
    });
    rig.camera.start(sink).expect("it streams");
    rig.started();
    for _ in 0..2 {
        rig.tick(2);
        coming.recv_timeout(WAIT).expect("a frame kept");
    }
    rig.tick(2);
    assert_eq!(dropped(&rig), (1, DropReason::NoBuffer));
    kept.lock().unwrap().clear();
    rig.tick(2);
    coming
        .recv_timeout(WAIT)
        .expect("a frame once the sink lets go");
    let last = kept.lock().unwrap().pop().expect("kept");
    assert_eq!((last.meta().seq, last.meta().dropped_before), (3, 1));
    rig.camera.stop().expect("it stops");
}
