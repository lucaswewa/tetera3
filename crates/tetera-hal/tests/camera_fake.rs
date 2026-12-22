//! The fake camera: the contract suite, at a real camera's pace and at a quick one; then
//! its own behaviour, frame by frame on a `ManualClock`, so no test waits a fixed time or
//! asserts one.

use serde_json::json;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_core::frame::Binning;
use tetera_core::{
    Cancel, ErrorKind, Frame, ManualClock, MonoTime, PixelFormat, Rect, SystemClock, UtcTime,
};
use tetera_hal::camera::WhiteBalance;
use tetera_hal::camera::{Auto, Camera, CameraConfig, CameraEvent, DropReason, Trigger};
use tetera_hal::contract::WAIT;
use tetera_hal::contract::camera::{self as contract, channel_sink};
use tetera_hal::fake::camera::{
    CameraFault, FakeCamera, POOL, SCENE_BALANCE, SCENE_EXPOSURE, SETTLE_FRAMES,
};

#[test]
fn the_fake_keeps_the_contract_at_a_cameras_pace() {
    contract::all(
        &|| Box::new(FakeCamera::new(Arc::new(SystemClock::new()), 30.0)),
        WAIT,
    );
}

#[test]
fn the_fake_keeps_the_contract_at_a_quick_pace() {
    contract::all(
        &|| Box::new(FakeCamera::new(Arc::new(SystemClock::new()), 1_000.0)),
        WAIT,
    );
}

const MS: Duration = Duration::from_millis(1);

/// A fake at 100 frames a second on a clock of its own: with the default 10 ms exposure,
/// a frame every 10 ms.
fn manual() -> (ManualClock, FakeCamera) {
    let clock = ManualClock::default();
    let camera = FakeCamera::new(Arc::new(clock.clone()), 100.0);
    (clock, camera)
}

/// Once something waits on the clock, moves it on by `d`.
fn step(clock: &ManualClock, d: Duration) {
    assert!(
        clock.wait_for_waiters(1, WAIT),
        "nothing waits on the clock"
    );
    clock.advance(d);
}

/// `ms` milliseconds after the clock's start.
fn at(ms: u32) -> MonoTime {
    MonoTime::from_duration(MS * ms)
}

/// The UTC a default `ManualClock` reads at `t`.
fn utc(t: MonoTime) -> UtcTime {
    UtcTime::UNIX_EPOCH.saturating_add(t.as_duration())
}

fn events_of(events: &Receiver<CameraEvent>) -> Vec<CameraEvent> {
    events.try_iter().collect()
}

#[test]
fn a_stream_keeps_to_its_pace_on_the_clock_and_nothing_comes_between() {
    let (clock, camera) = manual();
    let (sink, frames) = channel_sink();
    camera.start(sink).unwrap();
    for n in 0..3 {
        step(&clock, MS * 10);
        let frame = frames.recv_timeout(WAIT).unwrap();
        let meta = frame.meta();
        assert_eq!(
            (meta.seq, meta.exposure_start.mono),
            (u64::from(n), at(10 * n))
        );
        assert_eq!(meta.exposure_end, at(10 * n + 10));
        assert!(clock.wait_for_waiters(1, WAIT));
        assert!(frames.try_recv().is_err(), "nothing before its time");
    }
    // Held to 20 frames a second, live: the frame under way keeps its time, then 50 ms.
    let held = CameraConfig {
        frame_rate: Some(20.0),
        ..camera.config()
    };
    camera.configure(&held).unwrap();
    step(&clock, MS * 10);
    assert_eq!(
        frames
            .recv_timeout(WAIT)
            .unwrap()
            .meta()
            .exposure_start
            .mono,
        at(30)
    );
    step(&clock, MS * 50);
    let frame = frames.recv_timeout(WAIT).unwrap();
    assert_eq!(frame.meta().exposure_start.mono, at(40));
    assert_eq!(frame.meta().exposure_start.utc, utc(at(40)));
    step(&clock, MS * 50);
    assert_eq!(
        frames
            .recv_timeout(WAIT)
            .unwrap()
            .meta()
            .exposure_start
            .mono,
        at(90)
    );
    camera.stop().unwrap();
}

#[test]
fn dropped_frames_are_said_and_counted_on_the_next() {
    let (clock, camera) = manual();
    let events = camera.subscribe();
    let (sink, frames) = channel_sink();
    camera.inject(CameraFault::DropFrames(2));
    camera.start(sink).unwrap();
    step(&clock, MS * 30);
    let frame = frames.recv_timeout(WAIT).unwrap();
    assert_eq!((frame.meta().seq, frame.meta().dropped_before), (2, 2));
    let missed = CameraEvent::Dropped {
        count: 1,
        reason: DropReason::Missed,
    };
    let seen = events_of(&events);
    assert_eq!(seen.iter().filter(|e| **e == missed).count(), 2, "{seen:?}");
    // The count is of the frames just before: the frame after says none.
    step(&clock, MS * 10);
    let after = frames.recv_timeout(WAIT).unwrap();
    assert_eq!((after.meta().seq, after.meta().dropped_before), (3, 0));
    camera.stop().unwrap();
}

#[test]
fn a_sink_that_keeps_every_frame_makes_the_camera_drop_and_say_so() {
    let (clock, camera) = manual();
    let events = camera.subscribe();
    let kept = Arc::new(Mutex::new(Vec::new()));
    let keep = kept.clone();
    let (tx, delivered) = std::sync::mpsc::channel();
    let sink = move |f: Frame| {
        keep.lock().unwrap().push(f);
        let _ = tx.send(());
    };
    camera.start(Arc::new(sink)).unwrap();
    step(&clock, MS * 10 * (POOL as u32 + 2));
    for _ in 0..POOL {
        delivered.recv_timeout(WAIT).unwrap();
    }
    assert!(clock.wait_for_waiters(1, WAIT));
    let no_buffer = CameraEvent::Dropped {
        count: 1,
        reason: DropReason::NoBuffer,
    };
    let seen = events_of(&events);
    assert_eq!(
        seen.iter().filter(|e| **e == no_buffer).count(),
        2,
        "{seen:?}"
    );
    // Let them go: the next frame says how many were lost meanwhile.
    kept.lock().unwrap().clear();
    step(&clock, MS * 10);
    delivered.recv_timeout(WAIT).unwrap();
    let next = kept.lock().unwrap()[0].meta().clone();
    assert_eq!((next.seq, next.dropped_before), (POOL as u64 + 2, 2));
    camera.stop().unwrap();
}

#[test]
fn a_failed_stream_says_so_stops_and_lets_its_sink_go() {
    let (clock, camera) = manual();
    let events = camera.subscribe();
    let (sink, _frames) = channel_sink();
    camera.start(sink.clone()).unwrap();
    camera.inject(CameraFault::FailStream);
    step(&clock, MS * 10);
    let said: Vec<CameraEvent> = (0..3)
        .map_while(|_| events.recv_timeout(WAIT).ok())
        .collect();
    assert!(
        matches!(
            &said[..],
            [
                CameraEvent::Started,
                CameraEvent::Error {
                    kind: ErrorKind::Hardware,
                    ..
                },
                CameraEvent::Stopped,
            ]
        ),
        "{said:?}"
    );
    camera.stop().unwrap();
    assert!(!camera.is_streaming());
    assert_eq!(Arc::strong_count(&sink), 1);
    assert_eq!(
        camera.trigger().unwrap_err().kind(),
        ErrorKind::InvalidArgument
    );
    let (sink, frames) = channel_sink();
    camera.start(sink).unwrap();
    step(&clock, MS * 10);
    frames.recv_timeout(WAIT).expect("it streams again");
}

#[test]
fn while_disconnected_nothing_comes_and_every_call_fails_until_it_is_back() {
    let (clock, camera) = manual();
    let events = camera.subscribe();
    let (sink, frames) = channel_sink();
    camera.start(sink).unwrap();
    step(&clock, MS * 10);
    frames.recv_timeout(WAIT).unwrap();
    clock.advance(MS);
    camera.inject(CameraFault::Disconnect);
    camera.inject(CameraFault::Disconnect);
    step(&clock, MS * 50);
    assert!(clock.wait_for_waiters(1, WAIT));
    assert!(frames.try_recv().is_err(), "nothing while it is gone");
    assert!(camera.is_streaming(), "the stream waits for it");
    let hardware = |kind: ErrorKind, what: &str| assert_eq!(kind, ErrorKind::Hardware, "{what}");
    let config = camera.config();
    hardware(camera.configure(&config).unwrap_err().kind(), "configure");
    hardware(camera.trigger().unwrap_err().kind(), "trigger");
    hardware(
        camera.wait(WAIT, &Cancel::new()).unwrap_err().kind(),
        "wait",
    );
    let set = camera.set_feature("Gamma", &json!(1.5));
    hardware(set.unwrap_err().kind(), "set_feature");
    assert_eq!(
        camera.capabilities().model,
        "Tetera fake camera",
        "it still answers"
    );
    camera.stop().unwrap();
    let (sink, _) = channel_sink();
    hardware(camera.start(sink).unwrap_err().kind(), "start");
    hardware(
        camera.snap(WAIT, &Cancel::new()).unwrap_err().kind(),
        "snap",
    );
    camera.inject(CameraFault::Reconnect);
    let (sink, frames) = channel_sink();
    camera.start(sink).unwrap();
    step(&clock, MS * 10);
    frames.recv_timeout(WAIT).expect("frames again");
    camera.stop().unwrap();
    let said: Vec<CameraEvent> = events_of(&events)
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                CameraEvent::Disconnected { .. } | CameraEvent::Reconnected { .. }
            )
        })
        .collect();
    assert!(
        matches!(&said[..], [
            CameraEvent::Disconnected { at: when, message },
            CameraEvent::Reconnected { .. },
        ] if when.mono == at(11) && when.utc == utc(at(11)) && message.contains("disconnected")),
        "each said once, when it changed: {said:?}"
    );
}

#[test]
fn a_refused_configuration_is_a_fault_and_changes_nothing() {
    let (_clock, camera) = manual();
    let before = camera.config();
    camera.inject(CameraFault::RefuseConfigure);
    let other = CameraConfig {
        gain: Some(2.0),
        ..before.clone()
    };
    assert_eq!(
        camera.configure(&other).unwrap_err().kind(),
        ErrorKind::Hardware
    );
    assert_eq!(camera.config(), before);
    camera.configure(&other).unwrap();
    assert_eq!(camera.config().gain, Some(2.0), "only the next one");
}

#[test]
fn a_snap_takes_its_exposure_on_the_clock_and_keeps_its_timeout_and_cancel() {
    let (clock, camera) = manual();
    clock.advance(MS * 250);
    let cancel = Cancel::new();
    std::thread::scope(|s| {
        let snap = s.spawn(|| camera.snap(WAIT, &Cancel::new()));
        step(&clock, MS * 10);
        let frame = snap.join().unwrap().unwrap();
        assert_eq!(frame.meta().exposure_start.mono, at(250));
        assert_eq!(frame.meta().exposure_end, at(260));
        let late = s.spawn(|| camera.snap(MS * 5, &Cancel::new()));
        step(&clock, MS * 5);
        assert_eq!(late.join().unwrap().unwrap_err().kind(), ErrorKind::Timeout);
        let cancelled = s.spawn(|| camera.snap(WAIT, &cancel));
        assert!(clock.wait_for_waiters(1, WAIT));
        cancel.cancel();
        assert_eq!(
            cancelled.join().unwrap().unwrap_err().kind(),
            ErrorKind::Cancelled
        );
    });
    let held: Vec<Frame> = std::thread::scope(|s| {
        (0..POOL)
            .map(|_| {
                let snap = s.spawn(|| camera.snap(WAIT, &Cancel::new()));
                step(&clock, MS * 10);
                snap.join().unwrap().unwrap()
            })
            .collect()
    });
    let err = camera.snap(WAIT, &Cancel::new()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Busy, "every buffer is held: {err}");
    drop(held);
}

#[test]
fn a_run_once_settles_on_the_scene_and_a_continuous_one_follows_it() {
    let (clock, camera) = manual();
    let events = camera.subscribe();
    let caps = camera.capabilities();
    let once = CameraConfig {
        exposure_auto: Auto::Once,
        white_balance_auto: Auto::Once,
        ..camera.config()
    };
    camera.configure(&once).unwrap();
    let (sink, frames) = channel_sink();
    camera.start(sink).unwrap();
    let settled = std::thread::scope(|s| {
        let waiting = s.spawn(|| camera.wait(WAIT, &Cancel::new()));
        for _ in 0..SETTLE_FRAMES {
            assert!(clock.wait_for_waiters(2, WAIT), "the stream and the wait");
            clock.advance(MS * 10);
            frames.recv_timeout(WAIT).unwrap();
        }
        waiting.join().unwrap().unwrap()
    });
    let scene = caps.rounded(&CameraConfig {
        exposure: SCENE_EXPOSURE,
        white_balance: Some(SCENE_BALANCE),
        ..settled.clone()
    });
    assert_eq!(
        (settled.exposure, settled.white_balance),
        (scene.exposure, scene.white_balance)
    );
    assert_eq!(
        (settled.exposure_auto, settled.white_balance_auto),
        (Auto::Off, Auto::Off)
    );
    let said = CameraEvent::Settled {
        config: settled.clone(),
    };
    assert!(events_of(&events).contains(&said));
    // Continuous: each frame, the scene's settings.
    let continuous = CameraConfig {
        exposure_auto: Auto::Continuous,
        exposure: MS * 2,
        white_balance_auto: Auto::Continuous,
        white_balance: Some(WhiteBalance::NEUTRAL),
        ..settled
    };
    camera.configure(&continuous).unwrap();
    assert_eq!(camera.config(), continuous, "as set, until a frame comes");
    step(&clock, MS * 25);
    frames.recv_timeout(WAIT).unwrap();
    let now = camera.config();
    assert_eq!(
        (now.exposure_auto, now.exposure, now.white_balance),
        (Auto::Continuous, scene.exposure, scene.white_balance)
    );
    let waited = camera.wait(Duration::ZERO, &Cancel::new()).unwrap();
    assert_eq!(waited, now, "nothing to wait for");
    camera.stop().unwrap();
}

#[test]
fn turning_a_run_off_ends_its_wait() {
    let (clock, camera) = manual();
    let once = CameraConfig {
        exposure_auto: Auto::Once,
        ..camera.config()
    };
    camera.configure(&once).unwrap();
    std::thread::scope(|s| {
        let waiting = s.spawn(|| camera.wait(WAIT, &Cancel::new()));
        assert!(clock.wait_for_waiters(1, WAIT));
        let off = CameraConfig {
            exposure_auto: Auto::Off,
            ..once.clone()
        };
        camera.configure(&off).unwrap();
        assert_eq!(waiting.join().unwrap().unwrap(), off);
    });
}

/// Sample `(x, y)` of a 16-bit frame.
fn sample(frame: &Frame, x: usize, y: usize) -> u16 {
    let at = y * frame.layout().stride + x * 2;
    u16::from_le_bytes([frame.data()[at], frame.data()[at + 1]])
}

#[test]
fn frames_carry_the_pattern_their_number_and_where_on_the_sensor_they_are() {
    let (clock, camera) = manual();
    let snap = |config: &CameraConfig| {
        camera.configure(config).unwrap();
        std::thread::scope(|s| {
            let snap = s.spawn(|| camera.snap(WAIT, &Cancel::new()));
            step(&clock, config.exposure);
            snap.join().unwrap().unwrap()
        })
    };
    let binned = CameraConfig {
        mode: 1,
        ..camera.config()
    };
    let frame = snap(&binned);
    let meta = frame.meta();
    assert_eq!(
        (meta.seq, frame.layout().width, frame.layout().height),
        (0, 320, 240)
    );
    assert_eq!(meta.device, Some(camera.device()));
    assert_eq!(
        meta.roi,
        Rect::new(0, 0, 640, 480),
        "mode 1 bins the whole sensor"
    );
    // The pattern: (x + y + seq) × 16, in 12 bits, little-endian.
    let corners = (
        sample(&frame, 0, 0),
        sample(&frame, 3, 2),
        sample(&frame, 319, 239),
    );
    assert_eq!(corners, (0, 80, (558 * 16) & 4095));
    let next = snap(&binned);
    assert_eq!(
        (next.meta().seq, sample(&next, 0, 0)),
        (1, 16),
        "moved by one"
    );
    camera.set_feature("TestPattern", &json!("Flat")).unwrap();
    let flat = snap(&binned);
    assert!(
        (0..320).all(|x| sample(&flat, x, 100) == 2047),
        "a flat field, half full"
    );
    let cut = CameraConfig {
        roi: Some(Rect::new(2, 4, 100, 50)),
        binning: Binning { x: 2, y: 2 },
        ..binned
    };
    let frame = snap(&cut);
    assert_eq!((frame.layout().width, frame.layout().height), (50, 24));
    assert_eq!(
        (frame.meta().roi, frame.meta().binning),
        (Rect::new(4, 8, 200, 100), cut.binning)
    );
    let grey = CameraConfig {
        format: PixelFormat::Mono8,
        roi: None,
        ..cut
    };
    let frame = snap(&grey);
    assert_eq!(frame.layout().row_bytes(), 160, "a byte a pixel");
    assert!(frame.data()[..160].iter().all(|&v| v == 127));
}

#[test]
fn a_feature_that_needs_the_camera_still_is_busy_while_it_streams() {
    let (_clock, camera) = manual();
    let (sink, _frames) = channel_sink();
    camera.start(sink).unwrap();
    let err = camera.set_feature("BlackLevel", &json!(8)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Busy);
    camera
        .set_feature("Gamma", &json!(1.5))
        .expect("this one can change while streaming");
    camera.stop().unwrap();
    camera.set_feature("BlackLevel", &json!(8)).unwrap();
    assert_eq!(camera.feature("BlackLevel").unwrap(), json!(8));
}

#[test]
fn a_software_trigger_starts_its_exposure_at_the_trigger() {
    let (clock, camera) = manual();
    let triggered = CameraConfig {
        trigger: Trigger::Software,
        ..camera.config()
    };
    camera.configure(&triggered).unwrap();
    let (sink, frames) = channel_sink();
    camera.start(sink).unwrap();
    clock.advance(MS * 100);
    camera.trigger().unwrap();
    step(&clock, MS * 10);
    let frame = frames.recv_timeout(WAIT).unwrap();
    assert_eq!(frame.meta().exposure_start.mono, at(100));
    camera.stop().unwrap();
}

#[test]
fn dropping_the_camera_stops_its_stream_and_lets_its_sink_go() {
    let (_clock, camera) = manual();
    let events = camera.subscribe();
    let (sink, _frames) = channel_sink();
    camera.start(sink.clone()).unwrap();
    drop(camera);
    assert_eq!(events.try_iter().last(), Some(CameraEvent::Stopped));
    assert_eq!(Arc::strong_count(&sink), 1);
}
