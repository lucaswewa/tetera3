//! The HAL's camera suite, on the fake SDK's every shape, on the system's clock (ADR-0008,
//! rule 7): a GenICam camera is a camera, whatever its SDK makes of it.

use std::sync::Arc;
use tetera_core::{Clock, SystemClock};
use tetera_genicam::GenicamCamera;
use tetera_genicam::fake::{FakeSdk, Shape};
use tetera_hal::Camera;
use tetera_hal::contract::{WAIT, camera};

fn suite(shape: Shape) {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let make = || -> Box<dyn Camera> {
        let sdk = Arc::new(FakeSdk::new(clock.clone(), shape));
        Box::new(GenicamCamera::open(sdk, None, clock.clone()).expect("the fake camera opens"))
    };
    camera::all(&make, WAIT);
}

#[test]
fn a_camera_with_every_standard_feature_is_a_camera() {
    suite(Shape::Full);
}

#[test]
fn a_camera_shaped_as_pylons_emulator_is_a_camera() {
    suite(Shape::Pylon);
}

#[test]
fn a_camera_shaped_as_vimba_xs_simulator_is_a_camera() {
    suite(Shape::Vimba);
}

#[test]
fn an_older_gige_vision_camera_is_a_camera() {
    suite(Shape::Old);
}
