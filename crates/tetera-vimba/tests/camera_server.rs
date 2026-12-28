//! The server streams a real Allied Vision camera through the test kit (P2.26's "done
//! when"), with `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it. The configuration the test
//! makes has `configs/allied-vision-simulated.toml`'s devices, and `vimba`'s settings name
//! the camera, through every transport layer `VmbC.xml` names: the simulator's cameras are
//! beside it, and listed first or not, the camera the server opens is the one named, and
//! the preview's frames are its frames, within the preview's size.

mod common;

use serde_json::{Value, json};
use std::path::Path;
use tetera_client::Client;
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// The size the preview's main stream fits a frame within, its shape kept
/// (`tetera-api-media`'s `mjpeg_stream`).
const PREVIEW: (u32, u32) = (1920, 1280);

/// A frame of `size` as the preview's main stream sends it: within [`PREVIEW`], its shape
/// kept, and never larger than it is.
fn previewed(size: (u32, u32)) -> (u32, u32) {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let (pw, ph) = (f64::from(PREVIEW.0), f64::from(PREVIEW.1));
    let (w, h) = if pw / ph > w / h {
        ((ph * w / h).round(), ph)
    } else {
        (pw, (pw * h / w).round())
    };
    ((w as u32).min(size.0), (h as u32).min(size.1))
}

async fn status(client: &Client) -> Value {
    let thing = client.thing("status").await.unwrap();
    thing.read("status").await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_streams_the_camera_named() {
    let Some(id) = common::camera("the server on a camera") else {
        return;
    };
    // The camera by Vimba X's list in this process, which opens none.
    let info = common::start_for(&id).1;
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("configs")
        .join("allied-vision-simulated.toml");
    let text = std::fs::read_to_string(&file).expect("the configuration");
    let config: toml::Table = toml::from_str(&text).expect("it parses");
    let devices = config["devices"].as_table().expect("its devices");
    let (stage, camera) = (devices["stage"].as_str(), devices["camera"].as_str());
    assert_eq!(camera, Some(tetera_vimba::KIND));
    let settings = json!({
        "version": tetera_vimba::VERSION,
        "values": { "serial": info.id, "transport_layers": "" },
    });
    let server = Server::builder()
        .named("vimba-camera")
        .stage(stage.expect("a stage"))
        .camera(tetera_vimba::KIND)
        .seed(move |root| {
            let path = Path::new("settings").join("device.vimba.json");
            root.write(path, settings.to_string())?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let made = wait::until("the camera is made", NET, || async {
        let status = status(&client).await;
        let devices = status["devices"].as_array()?.clone();
        let camera = devices.into_iter().find(|d| d["role"] == "camera")?;
        (camera["level"] == "healthy").then_some(camera)
    })
    .await
    .unwrap_or_else(|e| panic!("{e}: {}", server.said()));
    assert_eq!(made["kind"], tetera_vimba::KIND, "{made}");
    let camera = client.thing("camera").await.unwrap();
    let caps: Value = camera.read("capabilities").await.unwrap();
    assert_eq!(
        caps["serial"],
        json!(info.serial),
        "the camera named: {caps}"
    );
    assert_eq!(caps["model"], json!(info.model), "{caps}");
    let mode = &caps["modes"][0];
    let size = |v: &Value| u32::try_from(v.as_u64().expect("a size")).expect("a size");
    let frame = (size(&mode["width"]), size(&mode["height"]));
    let preview = client.thing("preview").await.unwrap();
    let streaming = wait::until("the preview streams", NET, || async {
        (preview.read::<bool>("stream_active").await.ok()?).then_some(())
    });
    streaming.await.unwrap();
    let mut frames = preview.mjpeg("mjpeg_stream").await.unwrap();
    for _ in 0..3 {
        let jpeg = frames.next().await.unwrap();
        let jpeg = jpeg.expect("a frame of the camera");
        assert_eq!(
            common::jpeg_size(&jpeg),
            previewed(frame),
            "{frame:?}'s preview"
        );
    }
    eprintln!(
        "the server streamed {} {}, its {frame:?} frames previewed at {:?}",
        info.model,
        info.serial,
        previewed(frame)
    );
}
