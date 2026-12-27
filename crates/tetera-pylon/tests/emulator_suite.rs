//! The HAL's camera suite on pylon's camera emulator, with `TETERA_PYLON=1` and
//! `PYLON_CAMEMU` set, which the gates don't set: its one test opens the emulator, so it
//! runs alone in its process (common/mod.rs says how to run it).

mod common;

use std::sync::Arc;
use std::time::Duration;
use tetera_ext_api::core::{Clock, SystemClock};
use tetera_ext_api::hal::Camera;
use tetera_ext_api::hal::contract::camera;
use tetera_genicam::{GenicamCamera, GenicamSdk};

/// The suite's net: the emulator's automatic settings run `Once` never settle, and the core
/// ends them after `Settings::settle_within`, 10 s.
const NET: Duration = Duration::from_secs(30);

#[test]
fn the_hal_camera_suite_passes_on_the_emulator() {
    let Some(sdk) = common::emulator() else {
        return;
    };
    let sdk: Arc<dyn GenicamSdk> = Arc::new(sdk);
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let make = || -> Box<dyn Camera> {
        let camera = GenicamCamera::open(sdk.clone(), None, clock.clone());
        Box::new(camera.expect("the emulated camera opens"))
    };
    camera::all(&make, NET);
}
