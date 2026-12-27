//! The HAL's camera suite on each of Vimba X's simulated cameras, through VmbC (P2.05's
//! "done when"), and VmbC's own refusal of a second open in a process: with
//! `TETERA_VIMBA=1` alone. Vimba X starts with the simulator's own transport layer alone, so
//! it lists no other camera.

mod common;

use std::sync::Arc;
use tetera_core::{Clock, ErrorKind, SystemClock};
use tetera_genicam::{GenicamCamera, GenicamSdk, Lost};
use tetera_hal::contract::camera;
use tetera_hal::{Camera, Trigger};
use tetera_vimba::Vimba;

#[test]
fn the_hal_suite_passes_on_each_simulated_camera_and_a_second_open_is_refused() {
    if !common::on("the HAL's suite on the simulator") {
        return;
    }
    let session = common::start(&common::simulator());
    let sdk: Arc<dyn GenicamSdk> = Arc::new(Vimba::new(session));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let mut ids: Vec<String> = sdk.cameras().unwrap().into_iter().map(|c| c.id).collect();
    ids.sort();
    assert_eq!(
        ids,
        ["DEV_Cam1", "DEV_Cam2", "DEV_Cam3"],
        "the simulator's three"
    );
    for id in &ids {
        eprintln!("the HAL's suite on {id}");
        // Each has a software trigger (allied-vision.md), so the suite's check of it runs.
        let camera = GenicamCamera::open(sdk.clone(), Some(id), clock.clone()).unwrap();
        let caps = camera.capabilities();
        assert!(caps.triggers.contains(&Trigger::Software), "{id}: {caps:?}");
        assert!(
            caps.model.starts_with("Camera Simulator"),
            "{id}: {}",
            caps.model
        );
        drop(camera);
        let make = || -> Box<dyn Camera> {
            let camera = GenicamCamera::open(sdk.clone(), Some(id), clock.clone());
            Box::new(camera.unwrap_or_else(|e| panic!("{id} opens: {e}")))
        };
        camera::all(&make, common::NET);
    }
    // VmbC refuses a second open of a camera this process holds, and the first goes on.
    let info = (sdk.cameras().unwrap().into_iter())
        .find(|c| c.id == "DEV_Cam1")
        .expect("DEV_Cam1");
    let first = sdk.open(&info, Lost::new(|_| {})).expect("it opens");
    let second = sdk.open(&info, Lost::new(|_| {})).err().expect("refused");
    assert_eq!(second.kind(), ErrorKind::Busy, "{second}");
    assert!(second.message().ends_with("InUse"), "{second}");
    assert!(
        first
            .names()
            .expect("the first still answers")
            .contains(&"Width".to_owned())
    );
    drop(first);
    // Through the core, one this process holds is busy before VmbC is asked.
    let held = GenicamCamera::open(sdk.clone(), Some("DEV_Cam1"), clock.clone()).unwrap();
    let busy = GenicamCamera::open(sdk.clone(), Some("DEV_Cam1"), clock.clone());
    assert_eq!(busy.expect_err("busy").kind(), ErrorKind::Busy);
    drop(held);
}
