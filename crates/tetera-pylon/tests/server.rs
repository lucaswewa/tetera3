//! The server with `configs/basler-emulated.toml`'s devices, through the test kit (P1.16),
//! with `TETERA_PYLON=1`, which the gates don't set: started with `PYLON_CAMEMU`, it makes
//! the device `pylon` on pylon's emulator, its status healthy, and streams the emulated
//! camera through its preview. The server's process opens the emulator, and this one never
//! loads pylon; build the server first (common/mod.rs says how to run it).

mod common;

use std::path::Path;
use tetera_ext_api::serde_json::Value;
use tetera_pylon::{CAMEMU, EMULATOR_CLASS, KIND, VERSION};
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// The configuration the server is started with, whose devices the kit's server has.
const CONFIG: &str = "../../configs/basler-emulated.toml";

/// The most the main stream's previews are, across and down (`tetera-api-media`).
const MAIN: (u32, u32) = (1920, 1280);

/// The device's settings, as the settings store keeps them under `device.pylon`: the first
/// of the emulator's cameras, and never a real one.
fn settings() -> String {
    format!(r#"{{"version":{VERSION},"values":{{"serial":"","device_class":"{EMULATOR_CLASS}"}}}}"#)
}

/// The width and height in `jpeg`'s frame header. Ported from `tetera-api-media`'s
/// `tests/common/mod.rs`, as `tetera-ext-sdk`'s `tests/devices.rs` has it.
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

/// The kind of device the configuration names for `role`, from its `[devices]` table.
fn configured(role: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(CONFIG);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    let devices = text.split("[devices]").nth(1).expect("a [devices] table");
    let line = (devices.lines())
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.trim().strip_prefix(role)?.trim().strip_prefix('='))
        .unwrap_or_else(|| panic!("no {role} in [devices]"));
    line.trim().trim_matches('"').to_owned()
}

/// The health of the device in `role`, as `status` says it.
fn device<'a>(status: &'a Value, role: &str) -> &'a Value {
    let devices = status["devices"].as_array().expect("devices");
    devices.iter().find(|d| d["role"] == role).expect(role)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_streams_the_emulated_camera_through_the_kit() {
    if !common::runs() {
        return;
    }
    let (camera, stage) = (configured("camera"), configured("stage"));
    assert_eq!(camera, KIND, "the configuration's camera is pylon's");
    let server = Server::builder()
        .named("pylon-emulated")
        .camera(&camera)
        .stage(&stage)
        .env(CAMEMU, "2")
        .seed(|root| {
            let written = root.write("settings/device.pylon.json", settings());
            written.map(drop).map_err(Into::into)
        })
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let healthy = wait::until("the camera healthy", NET, || async {
        let thing = client.thing("status").await.ok()?;
        let status: Value = thing.read("status").await.ok()?;
        let made = device(&status, "camera").clone();
        (made["level"] == "healthy").then_some(made)
    })
    .await;
    let made = healthy.unwrap_or_else(|e| panic!("{e}; the server said: {}", server.said()));
    assert_eq!(made["kind"], KIND, "{made}");
    // Its frames, through the preview: the emulator's, 4,096 square, within the stream's.
    let preview = client.thing("preview").await.unwrap();
    assert!(preview.read::<bool>("stream_active").await.unwrap());
    let mut frames = preview.mjpeg("mjpeg_stream").await.unwrap();
    for _ in 0..3 {
        let frame = frames.next().await.unwrap();
        let frame = frame.expect("a frame of the emulated camera");
        let (width, height) = jpeg_size(&frame);
        assert_eq!(width, height, "the emulator's frame is square");
        assert!(
            width > 0 && width <= MAIN.0 && height <= MAIN.1,
            "{width} × {height}"
        );
        eprintln!("a preview of the emulated camera, {width} × {height}");
    }
}
