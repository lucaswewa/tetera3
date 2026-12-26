//! Through the test kit (P1.16): the workspace's own server, simulated, runs a node in the
//! live view end to end, its frames changed; keeps it over a restart; takes out one that
//! fails, says so, and its frames come back; and clears, at a start, one that isn't
//! registered, the log saying so. The node is the server's own `tetera.crop`, which any
//! recipe may use: it changes a preview's size, and fails on a rectangle past the image.
//! In real time, on the simulated camera's own clock: every wait is for a condition, the
//! kit's net only catching what would otherwise hang.

mod common;

use common::jpeg_size;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tetera_api_media::{LORES_SIZE, LiveNode, LiveNodeError};
use tetera_client::Thing;
use tetera_client::mjpeg::Frames;
use tetera_testkit::wait::{self, NET};
use tetera_testkit::{DataRoot, Server};

/// The simulated camera's frame, which the main stream's size holds whole.
const SIM_FRAME: (u32, u32) = (1600, 1200);

/// The crop the tests run: a corner of the preview.
const CORNER: (u32, u32) = (64, 48);

/// `tetera.crop` of the preview's top left corner, as `live_node` has it.
fn corner() -> Value {
    let (width, height) = CORNER;
    json!({"node": "tetera.crop", "parameters": {"x": 0, "y": 0, "width": width, "height": height}})
}

/// Waits for a part of `frames` whose JPEG is `size`: those before it are of frames the
/// session made before what changed reached it. The part.
async fn part_of(frames: &mut Frames, size: (u32, u32)) -> Vec<u8> {
    let found = wait::within("a part of the size", NET, async {
        loop {
            let part = frames.next().await.unwrap().expect("the stream is open");
            if jpeg_size(&part) == size {
                return part.to_vec();
            }
        }
    });
    found
        .await
        .unwrap_or_else(|e| panic!("no part of {size:?}: {e}"))
}

/// What the settings file of `preview` keeps of the node in the live view: null for none.
fn kept(root: &DataRoot) -> Value {
    let file: PathBuf = root.settings().join("preview.json");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file:?}: {e}"));
    let stored: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(stored["version"], 1, "{stored}");
    stored["values"]["live_node"].clone()
}

/// Restarts `server` on its data root, off the async threads, as the kit's restart blocks:
/// its `preview`, as it listens now.
async fn restart(server: &mut Server) -> Thing {
    tokio::task::block_in_place(|| server.restart()).unwrap();
    server.client().thing("preview").await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_in_the_live_view_changes_its_frames_end_to_end_and_is_kept_over_a_restart() {
    let mut server = Server::builder().simulated().start_async().await.unwrap();
    let preview = server.client().thing("preview").await.unwrap();
    let (mut main, mut lores) = (
        preview.mjpeg("mjpeg_stream").await.unwrap(),
        preview.mjpeg("lores_mjpeg_stream").await.unwrap(),
    );
    part_of(&mut main, SIM_FRAME).await;
    part_of(&mut lores, LORES_SIZE).await;
    let nodes: Vec<Value> = preview.read("live_nodes").await.unwrap();
    assert!(
        nodes
            .iter()
            .any(|n| n["node"] == "tetera.crop" && n["by"] == "tetera.pipeline"),
        "{nodes:?}"
    );

    // Chosen, each stream's frames come out cropped, and it is kept.
    preview.write("live_node", corner()).await.unwrap();
    part_of(&mut main, CORNER).await;
    part_of(&mut lores, CORNER).await;
    let chosen: Option<LiveNode> = preview.read("live_node").await.unwrap();
    assert_eq!(serde_json::to_value(chosen).unwrap(), corner());
    assert_eq!(kept(server.data_root()), corner());

    // After a restart, it is there, and runs from the first frame.
    drop((main, lores));
    let preview = restart(&mut server).await;
    let chosen: Option<LiveNode> = preview.read("live_node").await.unwrap();
    assert_eq!(serde_json::to_value(chosen).unwrap(), corner());
    let said = "the live view runs the node `tetera.crop`, as it was kept";
    server.wait_said(said, NET).unwrap();
    let mut main = preview.mjpeg("mjpeg_stream").await.unwrap();
    let first = wait::within("the first part", NET, main.next())
        .await
        .unwrap();
    let first = first.unwrap().expect("the stream is open");
    assert_eq!(jpeg_size(&first), CORNER, "cropped from the first");

    // Reset, for none, and the frames are whole again, and none is kept.
    preview.reset("live_node").await.unwrap();
    part_of(&mut main, SIM_FRAME).await;
    assert_eq!(kept(server.data_root()), Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_fails_in_the_live_view_is_taken_out_said_and_the_frames_come_back() {
    let server = Server::builder().simulated().start_async().await.unwrap();
    let preview = server.client().thing("preview").await.unwrap();
    let mut main = preview.mjpeg("mjpeg_stream").await.unwrap();
    part_of(&mut main, SIM_FRAME).await;
    // Past the resized frame: its parameters are a crop's, so it is taken, and it fails as
    // it runs.
    let past = json!({"x": 0, "y": 0, "width": 4000, "height": 3000});
    let past = json!({"node": "tetera.crop", "parameters": past});
    preview.write("live_node", &past).await.unwrap();
    let said = wait::until("the node taken out", NET, || async {
        let said: Option<LiveNodeError> = preview.read("live_node_error").await.unwrap();
        said
    });
    let said = said.await.unwrap();
    assert_eq!(said.node, "tetera.crop");
    assert!(said.error.contains("runs past the"), "{said:?}");
    assert_eq!(
        preview.read::<Option<LiveNode>>("live_node").await.unwrap(),
        None
    );
    assert_eq!(kept(server.data_root()), Value::Null);
    let line = "the live view's node `tetera.crop` failed, and is taken out";
    let logged = server.wait_said(line, NET).unwrap();
    assert!(logged.contains("runs past the"), "{logged}");
    // The live view goes on without it.
    part_of(&mut main, SIM_FRAME).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_not_registered_at_a_start_is_cleared_and_the_log_says_so() {
    let stored =
        json!({"version": 1, "values": {"live_node": {"node": "example.gone", "parameters": {}}}});
    let server = Server::builder()
        .simulated()
        .seed(move |root| {
            root.write(
                Path::new("settings").join("preview.json"),
                stored.to_string(),
            )?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let line = "the live view's node `example.gone` is taken out";
    let logged = server.wait_said(line, NET).unwrap();
    assert!(
        logged.contains("no node `example.gone` is registered"),
        "{logged}"
    );
    let preview = server.client().thing("preview").await.unwrap();
    assert_eq!(
        preview.read::<Option<LiveNode>>("live_node").await.unwrap(),
        None
    );
    let said: Option<LiveNodeError> = preview.read("live_node_error").await.unwrap();
    assert_eq!(said.expect("it says why").node, "example.gone");
    assert_eq!(kept(server.data_root()), Value::Null);
    let mut main = preview.mjpeg("mjpeg_stream").await.unwrap();
    part_of(&mut main, SIM_FRAME).await;
}
