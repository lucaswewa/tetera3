//! Through the test kit (P1.16): the workspace's own server, simulated, the four scans each a
//! Thing of its own as the app runs them. With nothing calibrated, each is refused before it
//! moves. With the camera mapped to the stage, each scan is one dataset in the Gallery, with
//! its log; the histo scan, on tissue with the background measured, too. Checkpoint D's
//! 4 × 3 snake, cancelled after a few fields, is kept incomplete, the stage back where it
//! began. In real time, on the server's own clock: every wait is for a run to end, or for a
//! frame to be written, the kit's net only catching what would otherwise hang.

use serde_json::{Value as Json, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tetera_calibration::Setup;
use tetera_calibration::mapping::{CameraStageMapping, Geometry};
use tetera_client::Thing;
use tetera_ext_api::core::{Clock, ManualClock, UtcTime};
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_stage::{VirtualStage, VirtualStageConfig};
use tetera_testkit::{DataRoot, Server, wait};
use tetera_wf_scan::{HISTO, POSITIONS, RASTER, SNAKE};

/// The net a run takes, failing rather than hanging: long, as the server renders the
/// simulator's frames on the CPU, a second or more each on a machine that builds while it
/// tests.
const RUN_NET: Duration = Duration::from_secs(900);

/// How near its target the simulated stage ends a move, µm: its step.
const STEP: f64 = 0.3125;

/// Two named places, a list's settings.
fn places() -> Json {
    json!({"places": [
        {"name": "First", "x_um": 0.0, "y_um": 0.0},
        {"name": "Second", "x_um": 400.0, "y_um": 300.0},
    ]})
}

/// The camera–stage mapping the simulator's truth is, for its camera as the server makes it
/// on its defaults, kept as the server keeps its settings, before it starts.
fn mapped(root: &DataRoot) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let stage = VirtualStage::new(clock.clone(), VirtualStageConfig::default())?;
    let camera = VirtualCamera::new(
        clock,
        Rig::stage(Arc::new(stage)),
        &SimCameraSettings::default(),
    )?;
    let pixel = camera.truth()?.view.pixel;
    let image_to_stage = [[-pixel, 0.0], [0.0, -pixel]];
    let record = CameraStageMapping {
        setup: Setup::of(&camera, None)?,
        made: UtcTime::UNIX_EPOCH,
        image_to_stage,
        step_um: STEP,
        geometry: Geometry::of(&image_to_stage),
        residual: 0.0,
        axes: Vec::new(),
        moves: Vec::new(),
    };
    let stored = json!({"version": 1, "values": record});
    let path = Path::new("settings").join("calibration.camera_stage_mapping.json");
    root.write(path, serde_json::to_vec_pretty(&stored)?)?;
    Ok(())
}

/// The stage's position, µm, as the `stage` Thing reads it.
async fn position(stage: &Thing) -> [f64; 3] {
    let position: Json = stage.read("position").await.unwrap();
    ["x", "y", "z"].map(|axis| position[axis].as_f64().unwrap())
}

/// The datasets the Gallery lists, the newest first: their entries, each a card and its
/// frames.
async fn entries(thing: &Thing) -> Vec<Json> {
    let listed: Json = thing.run("list_data", json!({})).await.unwrap();
    listed["entries"].as_array().unwrap().clone()
}

/// The datasets the Gallery lists, the newest first: their cards.
async fn gallery(thing: &Thing) -> Vec<Json> {
    let entries = entries(thing).await;
    entries.iter().map(|e| e["card"].clone()).collect()
}

/// A run of `thing`'s workflow with `settings` over those kept, within [`RUN_NET`]: its
/// job, or the error it ended with.
async fn run(thing: &Thing, settings: Json) -> tetera_client::Result<Json> {
    let input = json!({"settings": settings});
    wait::within("a run", RUN_NET, thing.run("run", input))
        .await
        .unwrap()
}

/// A run of `thing`'s workflow with `settings`, that succeeded: its job's output.
async fn ran(thing: &Thing, settings: Json) -> Json {
    let job = run(thing, settings).await.unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    job["result"]["output"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn with_nothing_calibrated_each_scan_is_refused_before_it_moves() {
    let server = Server::builder().simulated().start_async().await.unwrap();
    let client = server.client();
    let stage = client.thing("stage").await.unwrap();
    let start = position(&stage).await;
    for id in [SNAKE, RASTER, POSITIONS, HISTO] {
        let thing = client.thing(id).await.unwrap();
        let input = if id == POSITIONS { places() } else { json!({}) };
        let refused = run(&thing, input).await.unwrap_err().to_string();
        assert!(
            refused.contains("map the camera to the stage first"),
            "{id}: {refused}"
        );
        assert_eq!(position(&stage).await, start, "{id} moved the stage");
    }
    let gallery_thing = client.thing("gallery").await.unwrap();
    assert!(gallery(&gallery_thing).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn each_scan_is_one_dataset_with_its_log_and_a_cancelled_snake_is_kept() {
    let server = (Server::builder().simulated())
        .seed(mapped)
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let stage = client.thing("stage").await.unwrap();
    let start = position(&stage).await;
    // No background yet: the histo scan is refused before it moves.
    let histo = client.thing(HISTO).await.unwrap();
    let refused = run(&histo, json!({})).await.unwrap_err().to_string();
    assert!(
        refused.contains("measure the background first"),
        "{refused}"
    );

    // A snake, a raster and a list, one capture at each site.
    let capture = |mut settings: Json| {
        settings["at_each_site"] = json!("capture");
        settings["stitch_automatically"] = json!(false);
        settings
    };
    let snake = client.thing(SNAKE).await.unwrap();
    let raster = client.thing(RASTER).await.unwrap();
    let list = client.thing(POSITIONS).await.unwrap();
    let mut made = Vec::new();
    for (thing, settings, images) in [
        (&snake, json!({"columns": 2, "rows": 1}), 2),
        (&raster, json!({"columns": 1, "rows": 2}), 2),
        (&list, places(), 2),
    ] {
        let output = ran(thing, capture(settings)).await;
        assert_eq!(output["images"], images, "{output}");
        assert_eq!(output["stitching"]["outcome"], "not_asked", "{output}");
        let back = position(&stage).await;
        assert!(
            (0..3).all(|i| (back[i] - start[i]).abs() <= STEP),
            "{back:?}"
        );
        made.push(output["dataset"].clone());
    }

    // The histo scan on tissue, the background measured on the emptied slide: it begins
    // on the sample, and, with no more than 100 µm to go, ends there.
    let simulation = client.thing("simulation").await.unwrap();
    simulation.write("sample_type", "tissue").await.unwrap();
    let _: Json = simulation.run("remove_sample", json!({})).await.unwrap();
    let background = client.thing("background_detection").await.unwrap();
    ran(&background, json!({})).await;
    let _: Json = simulation.run("load_sample", json!({})).await.unwrap();
    let settings = capture(json!({"range_um": 100.0}));
    let output = ran(&histo, settings).await;
    assert_eq!(
        (output["sites"].as_u64(), output["images"].as_u64()),
        (Some(1), Some(1)),
        "{output}"
    );
    assert_eq!(output["ended"], "range_reached", "{output}");
    made.push(output["dataset"].clone());

    // Each a scan in the Gallery, on its workflow's card, with its log.
    let gallery_thing = client.thing("gallery").await.unwrap();
    let cards = gallery(&gallery_thing).await;
    let types = [
        "tetera.histo_scan",
        "tetera.positions_scan",
        "tetera.raster_scan",
        "tetera.snake_scan",
    ];
    for (card, (dataset, card_type)) in cards.iter().zip(made.iter().rev().zip(types)) {
        assert_eq!(&card["dataset"], dataset, "{card}");
        assert_eq!(card["card_type"], card_type, "{card}");
        assert_eq!(card["kind"], "scan");
        assert_eq!(card["state"], "complete");
        let labels: Vec<&str> = (card["downloads"].as_array().unwrap().iter())
            .filter_map(|d| d["label"].as_str())
            .collect();
        assert!(labels.contains(&"Log"), "{card}");
        assert_eq!(card["actions"][0]["thing"], "stitch", "{card}");
    }

    // Checkpoint D's 4 × 3 snake, cancelled after a few fields: kept incomplete, the stage
    // back where it began.
    let settings = capture(json!({"columns": 4, "rows": 3}));
    let mut invocation = (snake.invoke("run", json!({"settings": settings})).await).unwrap();
    let scans_before = cards.len();
    wait::until("a few fields", RUN_NET, || async {
        let listed = entries(&gallery_thing).await;
        let newest = (listed.len() > scans_before).then(|| listed[0]["frames"].as_u64());
        newest.flatten().filter(|&n| n >= 2).map(drop)
    })
    .await
    .unwrap();
    assert!(invocation.cancel().await.unwrap());
    let ended = wait::within("the cancel", RUN_NET, invocation.output::<Json>())
        .await
        .unwrap();
    assert!(ended.is_err(), "cancelled: {ended:?}");
    let back = position(&stage).await;
    assert!(
        (0..3).all(|i| (back[i] - start[i]).abs() <= STEP),
        "{back:?}"
    );
    let cards = gallery(&gallery_thing).await;
    assert_eq!(cards[0]["card_type"], "tetera.snake_scan", "{}", cards[0]);
    assert_eq!(cards[0]["state"], "incomplete", "{}", cards[0]);
}
