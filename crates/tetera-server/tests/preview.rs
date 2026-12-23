//! The server's assembly gives the acquisition the stock nodes' preview recipe (ADR-0023),
//! so the simulated camera's frames become previews, as the app's live view shows them.

mod common;

use common::Scratch;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;
use tetera_acquire::{Acquisition, PreviewParams};
use tetera_api_system::{Listening, Logs};
use tetera_compute::Compute;
use tetera_ext_api::core::{Clock, Result, SystemClock};
use tetera_server::assembly;
use tetera_server::config::{Config, Devices};

/// How long the first preview may take to come: the instrument is assembled first, on a
/// loaded machine, and the camera's frame is demosaiced on the CPU, in a build for tests.
const LIMIT: Duration = Duration::from_secs(120);

/// A JPEG's width and height, as its frame header (SOF0 to SOF2) gives them.
fn jpeg_size(jpeg: &[u8]) -> (u32, u32) {
    assert_eq!(
        jpeg[..2],
        [0xFF, 0xD8],
        "a JPEG begins with its start of image"
    );
    let mut at = 2;
    while at + 9 <= jpeg.len() {
        assert_eq!(jpeg[at], 0xFF, "a marker at {at}");
        let length = u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]);
        if (0xC0..=0xC2).contains(&jpeg[at + 1]) {
            let height = u16::from_be_bytes([jpeg[at + 5], jpeg[at + 6]]);
            let width = u16::from_be_bytes([jpeg[at + 7], jpeg[at + 8]]);
            return (u32::from(width), u32::from(height));
        }
        at += 2 + usize::from(length);
    }
    panic!("the JPEG has no frame header");
}

/// The backend: the CPU alone, unless the test run asks for the GPU (`TETERA_CUDA=1`).
fn compute(kernels: &Path) -> Result<Compute> {
    if common::gpu_asked() {
        Compute::detect(kernels)
    } else {
        Compute::cpu_only()
    }
}

#[test]
fn the_simulated_cameras_frames_become_previews_through_the_stock_nodes() {
    let scratch = Scratch::new("preview");
    let mut config = Config::default();
    config.data.root = scratch.0.join("data");
    config.devices = Devices {
        stage: Some("sim-stage".to_owned()),
        camera: Some("sim-camera".to_owned()),
        ..Devices::default()
    };
    let runtime = (tokio::runtime::Builder::new_current_thread().enable_all())
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let logs = Arc::new(Logs::new(None));
    let listening = Arc::new(Listening::new());
    let host =
        assembly::host_with(&config, &config.folders(), clock, logs, listening, compute).unwrap();
    let acquisition = (host.services().get::<Acquisition>()).expect("the host holds it");
    assert!(acquisition.has_preview_recipe());

    let (sent, previews) = mpsc::channel();
    let params = PreviewParams {
        width: 320,
        height: 240,
        ..PreviewParams::default()
    };
    let deliver = move |preview| {
        let _ = sent.send(preview);
    };
    let session = acquisition.preview(params, deliver).unwrap();
    let preview = match previews.recv_timeout(LIMIT) {
        Ok(preview) => preview,
        Err(_) => panic!("no preview came: {:?}", session.last_error()),
    };
    // On the laptop's GPU when the run asks for it: the recipe's nodes run there.
    assert_eq!(session.stats().on_gpu, common::gpu_asked());
    session.stop();
    // The JPEG itself is of the preview's size, within the viewport.
    let (width, height) = jpeg_size(preview.jpeg.bytes());
    assert_eq!((width, height), (preview.width, preview.height));
    assert!(
        (16..=320).contains(&width) && (16..=240).contains(&height),
        "{width} × {height}"
    );
    drop(acquisition);
    drop(host);
}
