//! Through the test kit (P1.16), the workspace's own server with the devices fixture's
//! package installed in its data root, as a third party's would be (P2.25): configured with
//! its camera's and its stage's kinds, it makes both and streams the camera through its
//! preview, the frames the host's; configured with the camera whose calls panic, it fails
//! that camera, its status saying why, and goes on.

use serde_json::Value;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use tetera_client::Client;
use tetera_ext_host::{Extensions, Writer};
use tetera_testkit::wait::{self, NET};
use tetera_testkit::{DataRoot, Server};

/// The fixture's crate, where its package's manifest is.
const FIXTURE: &str = "../../extensions/fixtures/ext-fixture-devices";

/// How many folders above the running test's are looked in for a library.
const ABOVE: usize = 5;

/// The fixture's camera's frame, the HAL's fake camera's: the main stream's size holds it.
const FRAME: (u32, u32) = (640, 480);

/// The fixture's library, as the gates build it before the tests, in the target folder this
/// test runs from. Its test fails, naming the command that builds it, if it isn't built: as
/// `tetera-ext-abi`'s tests find theirs.
fn library() -> PathBuf {
    let name = "ext-fixture-devices";
    let file = format!(
        "{}{}{}",
        std::env::consts::DLL_PREFIX,
        name.replace('-', "_"),
        std::env::consts::DLL_SUFFIX
    );
    let running = std::env::current_exe().expect("a test knows its own path");
    let folders = || running.ancestors().skip(1).take(ABOVE + 1);
    if let Some(found) = folders().map(|f| f.join(&file)).find(|path| path.is_file()) {
        return found;
    }
    let profile = (folders())
        .find_map(|folder| match folder.file_name().and_then(OsStr::to_str) {
            Some("build" | "deps") => folder.parent(),
            _ => None,
        })
        .unwrap_or_else(|| running.parent().unwrap_or(Path::new(".")));
    panic!(
        "{name}'s library isn't built, at {}: build it with `cargo build -p {name}`, as \
         `cargo xtask gate quick` does before the tests",
        profile.join(file).display()
    );
}

/// The fixture's package: its manifest, as P2.13's kit packs it, and its library.
fn package() -> Vec<u8> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    let manifest = std::fs::read(folder.join("manifest.toml")).unwrap();
    let library = std::fs::read(library()).unwrap();
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", &manifest)
        .unwrap()
        .file("lib/ext_fixture_devices.dll", &library)
        .unwrap();
    writer.finish().unwrap()
}

/// Installs the fixture's package in `root`, as an upload and a restart would.
fn installed(root: &DataRoot) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let extensions =
        Extensions::open(&root.path().join("extensions")).map_err(|e| e.to_string())?;
    let installed = extensions.install(std::io::Cursor::new(package()));
    assert!(installed.map_err(|e| e.to_string())?.changed);
    Ok(())
}

/// The server's status.
async fn status(client: &Client) -> Value {
    let thing = client.thing("status").await.unwrap();
    thing.read("status").await.unwrap()
}

/// The width and height in `jpeg`'s frame header. Ported from `tetera-api-media`'s
/// `tests/common/mod.rs`.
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

/// The health of the device in `role`, as `status` says it.
fn device<'a>(status: &'a Value, role: &str) -> &'a Value {
    let devices = status["devices"].as_array().expect("devices");
    devices.iter().find(|d| d["role"] == role).expect(role)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_makes_a_librarys_camera_and_stage_and_streams_the_camera() {
    let server = Server::builder()
        .named("lib-devices")
        .camera("example-camera")
        .stage("example-stage")
        .seed(installed)
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let status = status(&client).await;
    for (role, kind) in [("camera", "example-camera"), ("stage", "example-stage")] {
        let made = device(&status, role);
        assert_eq!(made["kind"], kind, "{status}");
        assert_eq!(made["level"], "healthy", "{status}");
    }
    // Its frames, through the preview, each a JPEG of the library's camera's frame.
    let preview = client.thing("preview").await.unwrap();
    assert!(preview.read::<bool>("stream_active").await.unwrap());
    let mut frames = preview.mjpeg("mjpeg_stream").await.unwrap();
    for _ in 0..2 {
        let frame = frames.next().await.unwrap();
        let frame = frame.expect("a frame of the library's camera");
        assert_eq!(jpeg_size(&frame), FRAME);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_librarys_camera_that_panics_is_failed_saying_why_and_the_server_goes_on() {
    let server = Server::builder()
        .named("lib-panics")
        .camera("example-panics")
        .stage("example-stage")
        .seed(installed)
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let failed = wait::until("the camera failed", NET, || async {
        let status = status(&client).await;
        let reasons = device(&status, "camera")["reasons"].clone();
        let said = reasons.as_array()?.iter().find_map(|r| {
            let r = r.as_str()?;
            r.contains("panicked: the example camera panics in")
                .then(|| r.to_owned())
        });
        said.map(|said| (status, said))
    })
    .await
    .unwrap();
    let (status, said) = failed;
    // Whichever of its calls the server made first, it says which, and that it panicked.
    assert!(
        said.starts_with("it failed: internal: its `camera."),
        "{said}"
    );
    assert!(said.ends_with("`, on purpose"), "{said}");
    assert_eq!(device(&status, "camera")["level"], "degraded", "{status}");
    assert_eq!(device(&status, "stage")["level"], "healthy", "{status}");
    // The server goes on: it answers, and its other device with it.
    let stage = client.thing("stage").await.unwrap();
    let _: Value = stage.read("position").await.unwrap();
}
