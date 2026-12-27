//! The server with `configs/allied-vision-simulated.toml`'s devices streams one of Vimba
//! X's simulated cameras through the test kit (P2.05's "done when"), with `TETERA_VIMBA=1`
//! alone: its camera is `vimba`'s, set to `DEV_Cam1` through the simulator's own transport
//! layer, and the preview's frames are that camera's size.

mod common;

use serde_json::{Value, json};
use std::path::Path;
use tetera_client::Client;
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// `DEV_Cam1`'s frame: the G1-030 VSWIR preset's size.
const FRAME: (u32, u32) = (656, 520);

async fn status(client: &Client) -> Value {
    let thing = client.thing("status").await.unwrap();
    thing.read("status").await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_streams_a_simulated_camera_through_vimba_x() {
    if !common::on("the server on the simulator") {
        return;
    }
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
        "values": {
            "serial": "DEV_Cam1",
            "transport_layers": common::simulator().display().to_string(),
        },
    });
    let server = Server::builder()
        .named("vimba-simulated")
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
    let preview = client.thing("preview").await.unwrap();
    let streaming = wait::until("the preview streams", NET, || async {
        (preview.read::<bool>("stream_active").await.ok()?).then_some(())
    });
    streaming.await.unwrap();
    let mut frames = preview.mjpeg("mjpeg_stream").await.unwrap();
    for _ in 0..3 {
        let frame = frames.next().await.unwrap();
        let frame = frame.expect("a frame of the simulated camera");
        assert_eq!(common::jpeg_size(&frame), FRAME);
    }
}
