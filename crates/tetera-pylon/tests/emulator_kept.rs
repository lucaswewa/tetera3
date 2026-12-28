//! What a camera keeps through its power, never set or run through pylon, with
//! `TETERA_PYLON=1` and `PYLON_CAMEMU` set, which the gates don't set: pylon's device refuses
//! each of the core's list (ADR-0038) before pylon is asked, and goes on reading it. Its one
//! test opens the emulator, so it runs alone in its process (common/mod.rs says how to run it).

mod common;

use tetera_ext_api::core::ErrorKind;
use tetera_genicam::kept::{KEPT, Keeps, refuse};
use tetera_genicam::{FeatureValue, GenicamSdk, Lost};

#[test]
fn pylons_device_sets_and_runs_nothing_the_camera_keeps() {
    let Some(sdk) = common::emulator() else {
        return;
    };
    let cameras = sdk.cameras().expect("pylon lists its emulator's cameras");
    let info = cameras.first().expect("an emulated camera");
    let device = sdk.open(info, Lost::new(|_| {})).expect("it opens");
    let before = device
        .get("DeviceUserID")
        .expect("the emulator's user ID reads");
    for kept in KEPT {
        let name = kept.name;
        let refused = match kept.keeps {
            Keeps::Value => device.set(name, &FeatureValue::Text("Tetera".into())),
            Keeps::Command => device.execute(name),
        };
        let e = refused.expect_err(name);
        let why = refuse(name).expect_err(name);
        assert_eq!(
            (e.kind(), e.message()),
            (ErrorKind::InvalidArgument, why.message()),
            "{name}"
        );
    }
    assert_eq!(
        device.get("DeviceUserID").expect("it reads"),
        before,
        "nothing reached the camera"
    );
}
