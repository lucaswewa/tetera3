//! The keeper: a stream gone silent ends and says why, a camera lost says it is
//! disconnected, and each is opened again once it answers, set as it was, its stream into
//! the same sink; the automatic settings read back while they run; and a camera opened
//! once in this process, and let go as it drops.

mod common;

use common::{disconnected, reconnected, rig, rig_with};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, ManualClock, MonoTime, Result};
use tetera_genicam::fake::{FakeSdk, Fault, Shape};
use tetera_genicam::{FeatureValue, GenicamCamera, Settings};
use tetera_hal::contract::WAIT;
use tetera_hal::{Auto, Camera, CameraConfig, CameraEvent, Trigger};

fn kind<T: std::fmt::Debug>(result: Result<T>) -> ErrorKind {
    result.expect_err("an error").kind()
}

/// A nanosecond before `t`.
fn just_before(t: MonoTime) -> MonoTime {
    MonoTime(t.0 - 1)
}

#[test]
fn a_stream_gone_silent_ends_says_why_and_is_opened_again() {
    let rig = rig(Shape::Full);
    let frames = rig.stream();
    rig.frame(&frames);
    rig.frame(&frames);
    let last = rig.clock.now();
    rig.sdk.fault(Fault::Silence);
    let silent = rig.silent_at(last);
    assert!(rig.clock.wait_for_waiters(1, WAIT), "the keeper waits");
    rig.clock.advance_to(just_before(silent));
    assert!(rig.clock.wait_for_waiters(1, WAIT), "the keeper waits on");
    assert!(
        !rig.events.try_iter().any(|e| disconnected(&e).is_some()),
        "a stream is silent only past its time"
    );
    rig.clock.advance_to(silent);
    let (at, why) = rig.until(disconnected);
    assert_eq!(at, silent);
    assert!(why.contains("silent"), "it says why: {why}");
    assert!(
        rig.camera.is_streaming(),
        "a stream stays on, for when it is back"
    );
    assert_eq!(
        rig.until(reconnected),
        silent,
        "opened again at once, as it answers"
    );
    assert_eq!(rig.sdk.opens(), 2);
    rig.started();
    rig.frame(&frames);
    rig.camera.stop().expect("it stops");
}

#[test]
fn a_camera_lost_says_it_is_disconnected_and_comes_back_set_as_it_was() {
    let retry = Settings::default().retry_every;
    let rig = rig(Shape::Full);
    let frames = rig.stream();
    rig.frame(&frames);
    rig.sdk.fault(Fault::Unplug { said: true });
    let (at, why) = rig.until(disconnected);
    assert_eq!(at, rig.clock.now(), "at once, as the SDK says it");
    assert!(why.contains("unplugged"), "{why}");
    // Gone, every call that needs it fails, and what it can do and how it is set answer.
    let config = rig.camera.config();
    assert_eq!(kind(rig.camera.configure(&config)), ErrorKind::Hardware);
    assert_eq!(kind(rig.camera.trigger()), ErrorKind::Hardware);
    assert_eq!(kind(rig.camera.feature("Gamma")), ErrorKind::Hardware);
    assert_eq!(
        kind(rig.camera.set_feature("Gamma", &json!(1.0))),
        ErrorKind::Hardware
    );
    assert_eq!(
        kind(rig.camera.wait(WAIT, &Cancel::new())),
        ErrorKind::Hardware
    );
    assert_eq!(rig.camera.capabilities().modes.len(), 1);
    assert!(rig.camera.is_streaming());
    // Looked for at once, and every `retry_every` after.
    assert!(
        rig.clock.wait_for_waiters(1, WAIT),
        "the keeper waits to look again"
    );
    let looks = rig.sdk.listings();
    rig.clock.advance_to(just_before(at.saturating_add(retry)));
    assert_eq!(rig.sdk.listings(), looks, "not before its time");
    rig.clock.advance_to(at.saturating_add(retry));
    assert!(rig.clock.wait_for_waiters(1, WAIT));
    assert_eq!(rig.sdk.listings(), looks + 1, "and then");
    // Back, as it powers up: set again as it was, its stream into the same sink.
    rig.sdk.fault(Fault::Replug);
    assert_eq!(rig.sdk.value("ReverseX"), Some(FeatureValue::Boolean(true)));
    rig.clock.advance_to(at.saturating_add(retry * 2));
    assert_eq!(rig.until(reconnected), at.saturating_add(retry * 2));
    assert_eq!(
        rig.sdk.value("ReverseX"),
        Some(FeatureValue::Boolean(false))
    );
    assert_eq!(
        rig.sdk.value("ExposureTime"),
        Some(FeatureValue::Float(10_000.0))
    );
    assert_eq!(rig.camera.config(), config);
    rig.started();
    rig.frame(&frames);
    rig.camera.stop().expect("it stops");
}

#[test]
fn a_camera_lost_quietly_is_found_by_its_silence() {
    let rig = rig(Shape::Vimba);
    let frames = rig.stream();
    rig.frame(&frames);
    let silent = rig.silent_at(rig.clock.now());
    rig.sdk.fault(Fault::Unplug { said: false });
    assert!(rig.clock.wait_for_waiters(1, WAIT));
    rig.clock.advance_to(silent);
    let (at, why) = rig.until(disconnected);
    assert_eq!(at, silent);
    assert!(why.contains("silent"), "{why}");
    assert!(
        rig.clock.wait_for_waiters(1, WAIT),
        "it isn't there to open"
    );
    rig.sdk.fault(Fault::Replug);
    rig.clock.advance(Settings::default().retry_every);
    rig.until(reconnected);
    rig.started();
    rig.frame(&frames);
    rig.camera.stop().expect("it stops");
}

#[test]
fn a_stream_that_fails_says_so_and_is_opened_again() {
    let rig = rig(Shape::Old);
    let frames = rig.stream();
    rig.frame(&frames);
    rig.sdk.fault(Fault::FailStream);
    let (_, why) = rig.until(disconnected);
    assert!(why.contains("stream failed"), "{why}");
    assert_eq!(rig.until(reconnected), rig.clock.now());
    rig.started();
    rig.frame(&frames);
    rig.camera.stop().expect("it stops");
}

#[test]
fn a_camera_that_wont_open_is_tried_until_it_does() {
    let retry = Settings::default().retry_every;
    let rig = rig(Shape::Pylon);
    rig.sdk.fault(Fault::Unplug { said: true });
    let (at, _) = rig.until(disconnected);
    assert!(rig.clock.wait_for_waiters(1, WAIT));
    rig.sdk.fault(Fault::FailOpen(2));
    rig.sdk.fault(Fault::Replug);
    for n in 1..=2 {
        rig.clock.advance_to(at.saturating_add(retry * n));
        assert!(rig.clock.wait_for_waiters(1, WAIT));
        assert_eq!(
            rig.sdk.opens(),
            1 + u64::from(n),
            "an open tried and failed"
        );
    }
    assert!(rig.events.try_iter().all(|e| reconnected(&e).is_none()));
    rig.clock.advance_to(at.saturating_add(retry * 3));
    assert_eq!(rig.until(reconnected), at.saturating_add(retry * 3));
    assert_eq!(
        rig.sdk.value("AcquisitionMode"),
        Some(FeatureValue::Enumeration("Continuous".into())),
        "prepared again"
    );
}

#[test]
fn news_of_an_earlier_opening_is_ignored() {
    let rig = rig(Shape::Pylon);
    let frames = rig.stream();
    rig.frame(&frames);
    rig.sdk.fault(Fault::FailStream);
    rig.until(disconnected);
    assert_eq!(rig.until(reconnected), rig.clock.now());
    rig.started();
    rig.sdk.fault(Fault::LateLoss);
    rig.frame(&frames);
    rig.frame(&frames);
    assert!(
        rig.events.try_iter().all(|e| disconnected(&e).is_none()),
        "the camera's second opening goes on"
    );
    assert_eq!(rig.sdk.opens(), 2);
    rig.camera.stop().expect("it stops");
}

#[test]
fn vendor_features_are_set_again_once_the_camera_is_back() {
    let rig = rig(Shape::Full);
    rig.camera.set_feature("Gamma", &json!(2.0)).expect("set");
    rig.camera
        .set_feature("DeviceUserID", &json!("scope"))
        .expect("set");
    rig.camera
        .set_feature("LineInverter", &json!(true))
        .expect("set");
    rig.sdk.fault(Fault::Unplug { said: true });
    rig.until(disconnected);
    assert!(rig.clock.wait_for_waiters(1, WAIT));
    rig.sdk.fault(Fault::Replug);
    rig.sdk.fault(Fault::FailSet("LineInverter".into()));
    rig.clock.advance(Settings::default().retry_every);
    let said = rig.until(|e| match e {
        CameraEvent::Error { kind, message } => Some((*kind, message.clone())),
        _ => None,
    });
    assert_eq!(said.0, ErrorKind::Hardware);
    assert!(
        said.1.contains("LineInverter wasn't set again"),
        "{}",
        said.1
    );
    rig.until(reconnected);
    assert_eq!(rig.sdk.value("Gamma"), Some(FeatureValue::Float(2.0)));
    assert_eq!(
        rig.sdk.value("DeviceUserID"),
        Some(FeatureValue::Text("scope".into()))
    );
}

#[test]
fn a_software_triggers_frame_is_watched_for() {
    let rig = rig(Shape::Full);
    let config = CameraConfig {
        trigger: Trigger::Software,
        ..rig.camera.config()
    };
    rig.camera.configure(&config).expect("a software trigger");
    let frames = rig.stream();
    assert!(
        rig.clock.wait_for_waiters(1, WAIT),
        "the keeper waits for a trigger"
    );
    // With no trigger outstanding, nothing is late: a minute passes, and nothing is said.
    rig.clock.advance(Duration::from_secs(60));
    rig.camera.trigger().expect("a trigger");
    let fired = rig.clock.now();
    assert!(
        rig.clock.wait_for_waiters(2, WAIT),
        "its frame, and the keeper, wait"
    );
    rig.clock.advance(rig.sdk.latency());
    frames.recv_timeout(WAIT).expect("its frame");
    assert!(rig.events.try_iter().all(|e| disconnected(&e).is_none()));
    rig.sdk.fault(Fault::Silence);
    rig.camera.trigger().expect("another");
    let late = rig.silent_at(rig.clock.now());
    assert!(rig.clock.wait_for_waiters(2, WAIT));
    rig.clock.advance_to(late);
    let (at, _) = rig.until(disconnected);
    assert_eq!(at, late, "the trigger's frame never came");
    assert!(at > fired);
    rig.until(reconnected);
    rig.camera.stop().expect("it stops");
}

#[test]
fn a_run_once_settles_reads_back_what_it_chose_and_says_so() {
    let rig = rig(Shape::Full);
    let config = CameraConfig {
        exposure_auto: Auto::Once,
        white_balance_auto: Auto::Once,
        ..rig.camera.config()
    };
    rig.camera.configure(&config).expect("a run Once");
    let frames = rig.stream();
    let settled = settle(&rig);
    drop(frames);
    assert_eq!(
        (settled.exposure_auto, settled.white_balance_auto),
        (Auto::Off, Auto::Off)
    );
    let ms = settled.exposure.as_secs_f64() * 1e3;
    assert!((ms - 25.0).abs() < 1e-3, "the exposure it chose: {ms} ms");
    let balance = settled.white_balance.expect("a white balance");
    assert_eq!((balance.red, balance.green, balance.blue), (1.6, 1.0, 1.4));
    assert_eq!(rig.camera.config(), settled);
    assert_eq!(
        rig.camera.wait(Duration::ZERO, &Cancel::new()).ok(),
        Some(settled)
    );
    rig.camera.stop().expect("it stops");
}

/// Moves the clock on, 5 ms at a time, until the camera says its run has settled.
fn settle(rig: &common::Rig) -> CameraConfig {
    for _ in 0..1_000 {
        assert!(
            rig.clock.wait_for_waiters(2, WAIT),
            "the stream and the keeper wait"
        );
        rig.clock.advance(Duration::from_millis(5));
        let settled = rig.events.try_iter().find_map(|e| match e {
            CameraEvent::Settled { config } => Some(config),
            _ => None,
        });
        if let Some(config) = settled {
            return config;
        }
    }
    panic!("it never settled");
}

#[test]
fn a_run_that_never_settles_is_turned_off_in_its_time() {
    let settle_within = Duration::from_secs(1);
    let rig = rig_with(
        Shape::Full,
        Settings {
            settle_within,
            ..Settings::default()
        },
    );
    rig.sdk.fault(Fault::NeverSettle);
    let config = CameraConfig {
        exposure_auto: Auto::Once,
        ..rig.camera.config()
    };
    rig.camera.configure(&config).expect("a run Once");
    let frames = rig.stream();
    let settled = settle(&rig);
    let now = rig.clock.now();
    assert!(
        now.as_duration() >= settle_within,
        "not before its time: {now:?}"
    );
    assert!(
        now.as_duration() < settle_within + Duration::from_millis(110),
        "{now:?}"
    );
    assert_eq!(settled.exposure_auto, Auto::Off);
    assert_eq!(
        settled.exposure, config.exposure,
        "as it was, as it chose nothing"
    );
    assert_eq!(
        rig.sdk.value("ExposureAuto"),
        Some(FeatureValue::Enumeration("Off".into())),
        "turned off"
    );
    drop(frames);
    rig.camera.stop().expect("it stops");
}

#[test]
fn a_continuous_setting_is_followed_and_never_settles() {
    let rig = rig(Shape::Full);
    let config = CameraConfig {
        exposure_auto: Auto::Continuous,
        ..rig.camera.config()
    };
    rig.camera
        .configure(&config)
        .expect("a continuous exposure");
    assert_eq!(
        rig.camera.wait(Duration::ZERO, &Cancel::new()).ok(),
        Some(config)
    );
    let frames = rig.stream();
    for _ in 0..40 {
        assert!(rig.clock.wait_for_waiters(2, WAIT));
        rig.clock.advance(Duration::from_millis(5));
    }
    assert!(rig.clock.wait_for_waiters(2, WAIT));
    let now = rig.camera.config();
    assert_eq!(now.exposure_auto, Auto::Continuous);
    assert!((now.exposure.as_secs_f64() - 0.025).abs() < 1e-6, "{now:?}");
    assert!(
        rig.events
            .try_iter()
            .all(|e| !matches!(e, CameraEvent::Settled { .. }))
    );
    drop(frames);
    rig.camera.stop().expect("it stops");
}

#[test]
fn a_snap_whose_camera_goes_says_so() {
    let rig = rig(Shape::Full);
    let camera = &rig.camera;
    let cancel = Cancel::new();
    std::thread::scope(|s| {
        let shot = s.spawn(|| camera.snap(Duration::from_secs(60), &cancel));
        let _ends = common::CancelOnDrop(&cancel);
        assert!(
            rig.clock.wait_for_waiters(2, WAIT),
            "the snap and its frame"
        );
        rig.sdk.fault(Fault::Unplug { said: true });
        rig.until(disconnected);
        let error = shot
            .join()
            .expect("the snap's thread")
            .expect_err("no frame");
        assert_eq!(error.kind(), ErrorKind::Hardware);
        assert!(error.to_string().contains("disconnected"), "{error}");
    });
    assert_eq!(
        kind(rig.camera.snap(WAIT, &Cancel::new())),
        ErrorKind::Hardware
    );
}

#[test]
fn a_grab_the_camera_refuses_is_an_error_and_leaves_it_still() {
    let rig = rig(Shape::Full);
    rig.sdk.fault(Fault::RefuseGrab);
    let (sink, _frames) = tetera_hal::contract::camera::channel_sink();
    assert_eq!(kind(rig.camera.start(sink.clone())), ErrorKind::Hardware);
    assert!(!rig.camera.is_streaming());
    assert_eq!(Arc::strong_count(&sink), 1, "and holds no sink");
    let frames = rig.stream();
    rig.frame(&frames);
    rig.camera.stop().expect("it stops");
}

#[test]
fn a_camera_is_opened_once_in_this_process_and_let_go_as_it_drops() {
    let clock = Arc::new(ManualClock::default());
    let sdk = Arc::new(FakeSdk::new(clock.clone(), Shape::Vimba));
    let open = |serial: Option<&str>| GenicamCamera::open(sdk.clone(), serial, clock.clone());
    let first = open(None).expect("it opens");
    assert_eq!(first.info().serial, sdk.serial());
    assert_eq!(kind(open(Some(sdk.serial()))), ErrorKind::Busy);
    assert_eq!(sdk.opens(), 1, "refused before the SDK is asked");
    let error = open(Some("FAKE-NONE")).expect_err("no such camera");
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(
        error.to_string().contains(sdk.serial()),
        "it says what it finds: {error}"
    );
    // Dropped while it streams: its stream stops and the camera is let go.
    let (sink, _frames) = tetera_hal::contract::camera::channel_sink();
    first.start(sink).expect("it streams");
    assert!(sdk.is_grabbing());
    drop(first);
    assert!(!sdk.is_grabbing() && !sdk.is_open());
    let again = open(Some(&sdk.info().id)).expect("opened again, by its ID");
    // Dropped while it is gone, its keeper ends too.
    sdk.fault(Fault::Unplug { said: true });
    drop(again);
    sdk.fault(Fault::Replug);
    open(None).expect("let go");
    sdk.fault(Fault::Unplug { said: false });
    assert_eq!(kind(open(None)), ErrorKind::NotFound, "no camera to open");
}
