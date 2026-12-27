//! Our own image through Vimba X's simulator, with `TETERA_VIMBA=1` alone: a copy of its
//! transport layer and presets, in a folder of the test's own, whose camera shows the BMP
//! its settings name; the camera's frames, through the core, carry it exactly, the right way
//! up and round. Vimba X's own files are left as they are.

mod common;

use std::sync::Arc;
use std::time::Duration;
use tetera_core::frame::PixelFormat;
use tetera_core::{Cancel, Clock, SystemClock};
use tetera_genicam::GenicamCamera;
use tetera_hal::{Camera, CameraConfig};
use tetera_vimba::Vimba;
use tetera_vimba::simulator::{self, SimulatedCamera};

#[test]
fn a_simulated_camera_shows_our_image_the_right_way_up_and_round() {
    if !common::on("our image through the simulator") {
        return;
    }
    let (width, height) = (640, 480);
    let scratch = common::Scratch::new("image");
    let image = scratch.0.join("ours.bmp");
    let ours = common::our_image(width, height);
    std::fs::write(&image, common::bmp(width, height, &ours)).expect("our image is written");
    let installed = common::simulator();
    let settings = std::fs::read(installed.with_file_name(simulator::SETTINGS)).unwrap();
    let cameras = [SimulatedCamera::new("Ours", Some("G1-510c")).showing(&image)];
    let cti = simulator::copy(&installed, &scratch.0.join("simulator"), &cameras, true)
        .expect("a copy of the simulator");
    {
        let session = common::start(&cti);
        let ids: Vec<String> = (session.cameras().unwrap().into_iter())
            .map(|c| c.id)
            .collect();
        assert_eq!(ids, [cameras[0].id()], "the copy's own camera alone");
        let sdk = Arc::new(Vimba::new(session));
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let camera = GenicamCamera::open(sdk, Some("DEV_Ours"), clock).expect("it opens");
        let caps = camera.capabilities();
        let mode = &caps.modes[0];
        assert_eq!(
            (mode.width, mode.height),
            (width, height),
            "our image's size"
        );
        assert!(
            mode.format(PixelFormat::Rgb8).is_some(),
            "{:?}",
            mode.formats
        );
        let config = CameraConfig {
            format: PixelFormat::Rgb8,
            exposure: Duration::from_millis(10),
            ..camera.config()
        };
        camera.configure(&config).expect("set to RGB8");
        let frame = camera.snap(common::NET, &Cancel::new()).expect("a snap");
        let layout = frame.layout();
        assert_eq!(
            (layout.format, layout.width, layout.height),
            (PixelFormat::Rgb8, width, height)
        );
        let row = width as usize * 3;
        for (y, ours) in ours.chunks_exact(row).enumerate() {
            let at = y * layout.stride;
            assert!(frame.data()[at..at + row] == *ours, "row {y} is ours");
        }
    }
    assert_eq!(
        std::fs::read(installed.with_file_name(simulator::SETTINGS)).unwrap(),
        settings,
        "Vimba X's own settings are left as they are"
    );
}
