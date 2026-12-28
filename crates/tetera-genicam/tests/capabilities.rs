//! What the camera can do, read again once a vendor feature changes it (ADR-0038): at once
//! while the camera is still, as its stream stops after a set while it streamed, and as it
//! opens again; its configuration fitted to what it can do then; and a read that fails
//! leaving the feature set and the camera as it was.
//!
//! The fake's `DeviceLinkThroughputLimit` changes them, as the Alvium's does: a lower limit
//! slows each format's readout, and so its fastest rate, and its least exposure grows as
//! much.

mod common;

use common::{disconnected, reconnected, rig};
use serde_json::json;
use std::time::Duration;
use tetera_core::ErrorKind;
use tetera_genicam::fake::{Fault, Shape};
use tetera_genicam::{FeatureValue, Settings};
use tetera_hal::contract::WAIT;
use tetera_hal::{Camera, CameraCapabilities, CameraConfig, CameraEvent};

const LIMIT: &str = "DeviceLinkThroughputLimit";
/// Half the fake link's 100 MB/s.
const HALF: i64 = 50_000_000;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// Each format's least exposure, in ms, and its fastest rate, in the order the camera has
/// them.
fn figures(caps: &CameraCapabilities) -> Vec<(f64, f64)> {
    (caps.modes.iter())
        .flat_map(|m| m.formats.iter())
        .map(|f| (f.exposure_ms.span.min, f.max_fps))
        .collect()
}

/// That `after` is `before` at half the link: each format's least exposure twice as long,
/// and its frames slower.
fn halved(before: &CameraCapabilities, after: &CameraCapabilities) {
    let (before, after) = (figures(before), figures(after));
    assert_eq!(before.len(), after.len(), "the same formats");
    for ((least, fps), (least_now, fps_now)) in before.into_iter().zip(after) {
        assert!(
            close(least_now, least * 2.0),
            "{least_now} ms, from {least}"
        );
        assert!(fps_now < fps, "{fps_now} frames a second, from {fps}");
    }
}

/// The events said since the last taken.
fn said(rig: &common::Rig) -> Vec<CameraEvent> {
    rig.events.try_iter().collect()
}

#[test]
fn a_feature_set_while_still_is_read_again_in_every_format_and_the_configuration_fitted() {
    let rig = rig(Shape::Full);
    let before = rig.camera.capabilities();
    // At its least exposure, which the slower link won't take.
    let config = rig.camera.config();
    let least = (before.mode_format(&config).expect("its format"))
        .exposure_ms
        .span
        .min;
    let config = before.rounded(&CameraConfig {
        exposure: Duration::from_secs_f64(least / 1e3),
        ..config
    });
    rig.camera.configure(&config).expect("its least exposure");
    said(&rig);
    rig.camera.set_feature(LIMIT, &json!(HALF)).expect("set");
    let after = rig.camera.capabilities();
    halved(&before, &after);
    let fitted = rig.camera.config();
    assert!(close(fitted.exposure.as_secs_f64() * 1e3, least * 2.0));
    assert_eq!(after.check(&fitted).map_err(|e| e.to_string()), Ok(()));
    assert_eq!(
        CameraConfig {
            exposure: config.exposure,
            ..fitted.clone()
        },
        config,
        "and nothing else changes"
    );
    assert_eq!(
        said(&rig),
        [
            CameraEvent::FeatureSet {
                name: LIMIT.into(),
                value: json!(HALF)
            },
            CameraEvent::Configured {
                config: fitted.clone()
            }
        ],
        "the feature set, then the configuration fitted"
    );
    // The camera is set as it says, and its frames are.
    let exposure_us = rig.sdk.value("ExposureTime").and_then(|v| v.as_f64());
    assert!(close(exposure_us.expect("its exposure"), least * 2e3));
    let frame = rig.snap();
    assert_eq!(frame.meta().exposure, fitted.exposure);
}

#[test]
fn a_change_in_what_the_camera_can_do_is_said_though_its_configuration_still_holds() {
    let rig = rig(Shape::Full);
    let before = rig.camera.capabilities();
    // Its default exposure, which the slower link takes too.
    let config = rig.camera.config();
    let least = (before.mode_format(&config).expect("its format"))
        .exposure_ms
        .span
        .min;
    assert!(
        config.exposure.as_secs_f64() * 1e3 > least * 2.0,
        "{config:?}"
    );
    said(&rig);
    rig.camera.set_feature(LIMIT, &json!(HALF)).expect("set");
    halved(&before, &rig.camera.capabilities());
    assert_eq!(rig.camera.config(), config, "the configuration as it was");
    assert_eq!(
        said(&rig),
        [
            CameraEvent::FeatureSet {
                name: LIMIT.into(),
                value: json!(HALF)
            },
            CameraEvent::Configured { config }
        ],
        "the feature set, then the configuration under what the camera can do now"
    );
}

#[test]
fn a_set_to_the_value_the_camera_has_reads_nothing_again() {
    let rig = rig(Shape::Full);
    rig.sdk.take_writes();
    rig.camera
        .set_feature(LIMIT, &json!(100_000_000))
        .expect("set");
    assert_eq!(
        rig.sdk.take_writes(),
        [(LIMIT.to_owned(), FeatureValue::Integer(100_000_000))],
        "the feature alone is written"
    );
    assert_eq!(said(&rig).len(), 1, "and said");
}

#[test]
fn a_feature_set_while_streaming_is_read_again_as_the_stream_stops() {
    let rig = rig(Shape::Full);
    let before = rig.camera.capabilities();
    let frames = rig.stream();
    rig.frame(&frames);
    said(&rig);
    rig.camera.set_feature(LIMIT, &json!(HALF)).expect("set");
    assert_eq!(
        rig.camera.capabilities(),
        before,
        "the same while it streams"
    );
    rig.camera.stop().expect("it stops");
    halved(&before, &rig.camera.capabilities());
    let config = rig.camera.config();
    assert_eq!(
        said(&rig),
        [
            CameraEvent::FeatureSet {
                name: LIMIT.into(),
                value: json!(HALF)
            },
            CameraEvent::Configured { config },
            CameraEvent::Stopped
        ],
        "what it can do changed, said before it is stopped"
    );
    // Read once: a second stream's stop reads nothing.
    let frames = rig.stream();
    rig.frame(&frames);
    rig.sdk.take_writes();
    rig.camera.stop().expect("it stops");
    let writes = rig.sdk.take_writes();
    assert!(writes.is_empty(), "nothing is read again: {writes:?}");
}

#[test]
fn a_feature_the_camera_takes_only_while_still_is_busy_while_it_streams() {
    let rig = rig(Shape::Vimba);
    let before = rig.camera.capabilities();
    let frames = rig.stream();
    rig.frame(&frames);
    let busy = rig.camera.set_feature(LIMIT, &json!(HALF)).unwrap_err();
    assert_eq!(busy.kind(), ErrorKind::Busy, "{busy}");
    let limit = rig.camera.features().into_iter().find(|f| f.name == LIMIT);
    assert!(!limit.expect("the limit").while_streaming);
    rig.camera.stop().expect("it stops");
    assert_eq!(rig.camera.capabilities(), before, "nothing was set");
    rig.camera
        .set_feature(LIMIT, &json!(HALF))
        .expect("set once still");
    halved(&before, &rig.camera.capabilities());
    let limit = rig.camera.features().into_iter().find(|f| f.name == LIMIT);
    assert!(
        !limit.expect("the limit").while_streaming,
        "it still doesn't write while the camera streams, as read again"
    );
}

#[test]
fn a_read_again_that_fails_leaves_the_feature_set_and_is_tried_again() {
    let rig = rig(Shape::Full);
    let before = rig.camera.capabilities();
    let config = rig.camera.config();
    said(&rig);
    // The read sets each format in turn; the first is refused.
    rig.sdk.fault(Fault::FailSet("PixelFormat".into()));
    let e = rig.camera.set_feature(LIMIT, &json!(HALF)).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware, "{e}");
    assert!(
        e.to_string().starts_with(&format!(
            "{LIMIT} was set, and then reading what the camera"
        )),
        "{e}"
    );
    assert_eq!(rig.sdk.value(LIMIT), Some(FeatureValue::Integer(HALF)));
    assert_eq!(rig.camera.capabilities(), before, "what it could do, kept");
    assert_eq!(rig.camera.config(), config);
    assert_eq!(
        rig.sdk.value("PixelFormat"),
        Some(FeatureValue::Enumeration("Mono8".into())),
        "the camera set as it was configured"
    );
    assert_eq!(
        said(&rig),
        [CameraEvent::FeatureSet {
            name: LIMIT.into(),
            value: json!(HALF)
        }],
        "the feature was set"
    );
    // Set again, to the value it has, it is read again.
    rig.camera.set_feature(LIMIT, &json!(HALF)).expect("set");
    halved(&before, &rig.camera.capabilities());
}

#[test]
fn a_camera_opened_again_after_a_set_while_it_streamed_is_read_again_first() {
    let rig = rig(Shape::Full);
    let before = rig.camera.capabilities();
    let frames = rig.stream();
    rig.frame(&frames);
    rig.camera.set_feature(LIMIT, &json!(HALF)).expect("set");
    rig.sdk.fault(Fault::Unplug { said: true });
    rig.until(disconnected);
    assert!(rig.clock.wait_for_waiters(1, WAIT));
    rig.sdk.fault(Fault::Replug);
    rig.clock.advance(Settings::default().retry_every);
    let config = rig.until(|e| match e {
        CameraEvent::Configured { config } => Some(config.clone()),
        _ => None,
    });
    assert_eq!(rig.camera.config(), config);
    rig.until(reconnected);
    halved(&before, &rig.camera.capabilities());
    // Its stream goes on, at the slower link.
    rig.started();
    let frame = rig.frame(&frames);
    assert_eq!(frame.meta().exposure, config.exposure);
    assert_eq!(rig.sdk.value(LIMIT), Some(FeatureValue::Integer(HALF)));
    rig.camera.stop().expect("it stops");
    assert!(
        !said(&rig)
            .iter()
            .any(|e| matches!(e, CameraEvent::Configured { .. })),
        "read once"
    );
}
