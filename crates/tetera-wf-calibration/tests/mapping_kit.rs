//! `camera_stage_mapping` through the test kit: the server on the simulator, its camera
//! turned and mirrored on its mount through its device's settings, as Checkpoint C's
//! configuration turns it (P3.08); the mapping run from its Thing while the preview streams,
//! its record read back through the `settings` Thing as the app reads it, and a point of the
//! image brought to the middle by the record's arithmetic, through the `stage` Thing's
//! `move_relative`, as double-click to move brings it (P3.10). The simulator's truths judge
//! where the point went.

use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tetera_calibration::mapping::{CameraStageMapping, Mapping};
use tetera_client::{Client, Thing};
use tetera_ext_api::core::{PointPx, VectorPx};
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// How long a run may take, at most: a safety net, not a measure. A mapping takes some
/// sixty of the preview's frames, each after a move, on a machine that may be building.
const RUN_NET: Duration = Duration::from_secs(300);

async fn thing(client: &Client, id: &str) -> Thing {
    let found = client.thing(id).await;
    found.unwrap_or_else(|e| panic!("there is no Thing `{id}`: {e}"))
}

/// A run of the workflow `id` with `settings`, from its Thing, once its job has ended.
async fn run(client: &Client, id: &str, settings: Value) -> Value {
    let mut invocation = thing(client, id)
        .await
        .invoke("run", json!({ "settings": settings }))
        .await
        .unwrap();
    let job = wait::within("a run", RUN_NET, invocation.output::<Value>()).await;
    job.unwrap()
        .unwrap_or_else(|e| panic!("`{id}`'s run didn't complete: {e}"))
}

/// What the server keeps for `owner`, as the `settings` Thing reads it: its values.
async fn kept(client: &Client, owner: &str) -> Value {
    let settings = thing(client, "settings").await;
    let stored: Value = settings
        .run("read", json!({ "owner": owner }))
        .await
        .unwrap();
    assert_eq!(stored["version"], 1, "{owner}: {stored}");
    stored["values"].clone()
}

/// The stage's position, x and y, µm, as its Thing reads it.
async fn at(stage: &Thing) -> [f64; 2] {
    let position: Value = stage.read("position").await.unwrap();
    ["x", "y"].map(|axis| position[axis].as_f64().unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn mapped_through_the_server_a_point_of_the_image_comes_to_the_middle() {
    // Turned a third of the way to a right angle and mirrored, its pixel a little smaller
    // than its nominal.
    let camera = json!({"version": 1, "values": {
        "mount_rotation_deg": 30.0,
        "mount_flipped": true,
        "magnification_factor": 0.988,
    }});
    let server = Server::builder()
        .named("camera-stage-mapping")
        .simulated()
        .seed(move |root| {
            let settings = Path::new("settings");
            root.write(settings.join("device.sim-camera.json"), camera.to_string())?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let preview = thing(&client, "preview").await;
    let streaming = wait::until("the preview streams", NET, || async {
        (preview.read::<bool>("stream_active").await.ok()?).then_some(())
    });
    streaming.await.unwrap();

    let job = run(&client, "camera_stage_mapping", json!({})).await;
    assert_eq!(job["state"], "succeeded", "{job}: {}", server.said());
    let kept = kept(&client, "calibration.camera_stage_mapping").await;
    assert_eq!(
        job["result"]["output"], kept,
        "the job gives the record back"
    );
    let record: CameraStageMapping = serde_json::from_value(kept).unwrap();

    // What the simulator truly is.
    let simulation = thing(&client, "simulation").await;
    let truths: Value = simulation.read("truths").await.unwrap();
    let truth: [[f64; 2]; 2] = serde_json::from_value(truths["image_to_stage"].clone()).unwrap();
    let difference = [0, 1].map(|r| [0, 1].map(|c| record.image_to_stage[r][c] - truth[r][c]));
    let norm = |m: [[f64; 2]; 2]| m.iter().flatten().map(|v| v * v).sum::<f64>().sqrt();
    let off = norm(difference) / norm(truth);
    assert!(off < 0.01, "{off:.4} off: {record:?}, truly {truth:?}");

    // A point a fifth of the way across and a quarter down, brought to the middle as
    // double-click to move brings it: the record's arithmetic, then `move_relative`.
    let mapping = Mapping::new(record.clone(), &record.setup).expect("current");
    let width = f64::from(record.setup.width);
    let point = PointPx::new(0.2 * width, 0.25 * f64::from(record.setup.height));
    let by = mapping.to_middle(point);
    let stage = thing(&client, "stage").await;
    let before = at(&stage).await;
    let moved: Value = stage
        .run("move_relative", json!({"x": by.x, "y": by.y}))
        .await
        .unwrap();
    let after = at(&stage).await;
    // Where the point is now, by the truth: the image moved by the truth's inverse times the
    // stage's move.
    let [[a, b], [c, d]] = truth;
    let det = a * d - b * c;
    let (dx, dy) = (after[0] - before[0], after[1] - before[1]);
    let image = VectorPx::new((d * dx - b * dy) / det, (a * dy - c * dx) / det);
    let now = point + image;
    let missed = (now - mapping.middle()).length();
    assert!(
        missed < 0.02 * width,
        "{missed:.1} pixels from the middle, of {width}: moved {moved}, {by:?}"
    );
}
