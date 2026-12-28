//! What a real Allied Vision camera can do, read again once a vendor feature changes it
//! (P2.27, ADR-0038), with `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it, as `camera.rs`
//! is: its link's throughput limit lowered while it is still, what the core says it can do
//! read again in every format, and the limit put back, the figures as they were.
//!
//! On the Alvium 1800 U-507m, as its default user set has it, P2.26's probe read Mono8 from
//! 27.232 µs, in steps of 13.495, at 34.937 frames a second, at the default limit of
//! 200,000,000 bytes a second; and from 38.384 µs, in steps of 24.646, at 19.211, at
//! 100,000,000. Another camera's figures aren't known, so it is held only to their going
//! one way and back.
//!
//! Nothing the camera keeps through its power is written: the limit is a setting it holds
//! while it is on. The camera is left as its default user set has it, as it powers up,
//! whether the test passes or not.

mod common;

use serde_json::json;
use std::sync::Arc;
use tetera_core::{Clock, PixelFormat, SystemClock};
use tetera_genicam::{CameraInfo, FeatureValue, GenicamCamera, GenicamSdk, Lost};
use tetera_hal::{Camera, CameraCapabilities, CameraEvent, ModeFormat};
use tetera_vimba::Vimba;

/// The feature the test sets: how fast the camera may send, in bytes a second.
const LIMIT: &str = "DeviceLinkThroughputLimit";

/// The limit the test sets, half the Alvium's default.
const LOWERED: i64 = 100_000_000;

/// The Alvium 1800 U-507m's Mono8, as P2.26's probe read it: its least exposure and its
/// step, in µs, and its fastest rate, at the default limit, then at [`LOWERED`].
const ALVIUM: [(f64, f64, f64); 2] = [(27.232, 13.495, 34.937), (38.384, 24.646, 19.211)];

#[test]
fn what_the_camera_can_do_is_read_again_once_its_link_is_limited() {
    let Some(id) = common::camera("what a camera can do, read again") else {
        return;
    };
    let (session, info) = common::start_for(&id);
    let sdk: Arc<dyn GenicamSdk> = Arc::new(Vimba::new(session));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    // Made before the camera, so that it is dropped after it, as the test ends or fails.
    let _left = Defaults {
        sdk: sdk.clone(),
        info: info.clone(),
    };
    let default = load_the_default_set(&*sdk, &info).expect("the default set loads");

    let camera = GenicamCamera::open(sdk.clone(), Some(&info.id), clock);
    let camera = camera.unwrap_or_else(|e| panic!("{id} opens: {e}"));
    let limit = camera.feature(LIMIT).expect("the limit reads");
    eprintln!("{LIMIT} is {limit} through the core, and {default} as the default set loaded");
    assert!(
        limit.as_i64().is_some_and(|limit| limit > LOWERED),
        "the default limit, {limit}, is above {LOWERED}"
    );
    let before = camera.capabilities();
    let events = camera.subscribe();

    camera
        .set_feature(LIMIT, &json!(LOWERED))
        .expect("the limit is set while the camera is still");
    let said: Vec<CameraEvent> = events.try_iter().collect();
    let lowered = camera.capabilities();
    assert_eq!(camera.feature(LIMIT).expect("it reads"), json!(LOWERED));
    camera
        .set_feature(LIMIT, &limit)
        .expect("the limit is put back");
    let after = camera.capabilities();
    assert_eq!(camera.feature(LIMIT).expect("it reads"), limit);

    let (was, low) = (mono8(&before), mono8(&lowered));
    eprintln!("Mono8 at {limit}: {:?}", micros(&was));
    eprintln!("Mono8 at {LOWERED}: {:?}", micros(&low));
    assert!(
        matches!(
            said.as_slice(),
            [CameraEvent::FeatureSet { name, .. }, CameraEvent::Configured { .. }] if name == LIMIT
        ),
        "the limit said set, then the camera said configured, as what it can do changed: \
         {said:?}"
    );
    slower(&before, &lowered);
    assert_eq!(
        after, before,
        "the limit put back, what the camera can do is as it was"
    );
    if info.model.contains("U-507m") {
        for (format, (exposure, step, fps)) in [was, low].iter().zip(ALVIUM) {
            let (exposure_now, step_now, fps_now) = micros(format);
            near(exposure_now, exposure, "Mono8's least exposure, in µs");
            near(
                step_now.expect("a step"),
                step,
                "Mono8's exposure's step, in µs",
            );
            near(fps_now, fps, "Mono8's fastest rate");
        }
    }
}

/// That at the lowered limit no format's least exposure is shorter, nor its fastest rate
/// faster, and that some format's is slower.
fn slower(before: &CameraCapabilities, lowered: &CameraCapabilities) {
    let formats = |caps: &CameraCapabilities| caps.modes[0].formats.clone();
    let (before, lowered) = (formats(before), formats(lowered));
    assert_eq!(before.len(), lowered.len(), "the same formats");
    for (was, low) in before.iter().zip(&lowered) {
        assert_eq!(was.format, low.format, "the same formats, in their order");
        assert!(
            low.exposure_ms.span.min >= was.exposure_ms.span.min && low.max_fps <= was.max_fps,
            "{:?} at the lowered limit: {:?}, from {:?}",
            was.format,
            micros(low),
            micros(was)
        );
    }
    assert_ne!(before, lowered, "a format slower at the lowered limit");
}

/// The camera's Mono8, as `caps` has it.
fn mono8(caps: &CameraCapabilities) -> ModeFormat {
    *(caps.modes[0].formats.iter())
        .find(|f| f.format == PixelFormat::Mono8)
        .expect("the camera sends Mono8")
}

/// `format`'s least exposure and its step, in µs, and its fastest rate.
fn micros(format: &ModeFormat) -> (f64, Option<f64>, f64) {
    let exposure = format.exposure_ms;
    let step = exposure.step.map(|step| step * 1e3);
    (exposure.span.min * 1e3, step, format.max_fps)
}

/// Fails unless `is` is `was`, as P2.26 wrote it, to its last place.
fn near(is: f64, was: f64, what: &str) {
    assert!(
        (is - was).abs() < 0.001,
        "{what}: {is}, where P2.26 read {was}"
    );
}

/// Loads the camera's default user set as it is dropped, once the camera is closed.
struct Defaults {
    sdk: Arc<dyn GenicamSdk>,
    info: CameraInfo,
}

impl Drop for Defaults {
    fn drop(&mut self) {
        match load_the_default_set(&*self.sdk, &self.info) {
            Ok(limit) => eprintln!("left as the default set has it: {LIMIT} {limit}"),
            Err(e) => eprintln!(
                "the default set didn't load, {e}: the camera keeps nothing the test set, and \
                 has the set again as it powers up"
            ),
        }
    }
}

/// Loads the camera's default user set, its settings as it powers up, and gives the limit
/// it has then.
fn load_the_default_set(
    sdk: &dyn GenicamSdk,
    info: &CameraInfo,
) -> tetera_core::Result<FeatureValue> {
    let dev = sdk.open(info, Lost::new(|_| {}))?;
    dev.set(
        "UserSetSelector",
        &FeatureValue::Enumeration("Default".into()),
    )?;
    dev.execute("UserSetLoad")?;
    dev.get(LIMIT)
}
