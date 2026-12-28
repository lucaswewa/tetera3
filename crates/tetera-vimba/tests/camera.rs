//! The HAL's camera suite on a real Allied Vision camera, through VmbC (P2.26's "done
//! when"): with `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it alone, such as
//! `DEV_1AB22C00CBC8` for the Alvium 1800 U-507m. Vimba X starts with the transport layers
//! `VmbC.xml` names, as the server does, and the camera is chosen by its ID among all it
//! finds, the simulator's cameras beside it; none of them is opened.

mod common;

use std::sync::Arc;
use tetera_core::{Clock, SystemClock};
use tetera_genicam::{GenicamCamera, GenicamSdk};
use tetera_hal::Camera;
use tetera_hal::contract::camera;
use tetera_vimba::Vimba;

#[test]
fn the_hal_suite_passes_on_the_camera_named() {
    let Some(id) = common::camera("the HAL's suite on a camera") else {
        return;
    };
    let (session, info) = common::start_for(&id);
    let sdk: Arc<dyn GenicamSdk> = Arc::new(Vimba::new(session));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let make = || -> Box<dyn Camera> {
        let camera = GenicamCamera::open(sdk.clone(), Some(&info.id), clock.clone());
        Box::new(camera.unwrap_or_else(|e| panic!("{id} opens: {e}")))
    };
    let caps = make().capabilities();
    eprintln!("{id}'s capabilities: {caps:#?}");
    assert_eq!(caps.serial.as_deref(), Some(info.serial.as_str()));
    camera::all(&make, common::CAMERA_NET);
}
