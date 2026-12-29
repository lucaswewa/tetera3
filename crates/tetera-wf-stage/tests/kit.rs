//! Through the test kit (P1.16): each of the four workflows run through its Thing on the
//! simulated server, as the app runs them, with P3.08's end of travel, play, and a z that runs
//! the other way, turned on through the simulated stage's own settings, as Checkpoint C's
//! configuration turns them on. Each keeps its part of the record `calibration.stage`, which
//! the `settings` Thing reads back. Then, as the app does with the user's word, the zero set
//! at the middle, where recentring then finds the stage already is; and `axis_inverted.z` set
//! as the z direction says, after which a move up goes up. In real time, on the server's
//! clock: every wait is for a job to end, the kit's net only catching what would otherwise
//! hang.

use serde_json::{Value as Json, json};
use std::path::Path;
use tetera_calibration::stage::{AxisRange, Found, MeasuredBacklash, Range, Seen, ZDirection};
use tetera_client::Client;
use tetera_testkit::Server;
use tetera_wf_stage::{BACKLASH, RANGE_OF_MOTION, RECENTRE, Z_DIRECTION};

/// A step of the simulated stage, µm.
const STEP: f64 = 0.3125;

/// That both ends of `axis`, whose drive has `play` µm of play, were found by the image
/// within a check step of `[min, max]`, as the spec has it: and within half the play, and a
/// µm for registration's error, as the stage reads coming back from each end, its carriage
/// held there.
fn ends_near(axis: &str, range: &AxisRange, [min, max]: [f64; 2], play: f64) {
    for (which, end, truly) in [("min", &range.min, min), ("max", &range.max, max)] {
        assert_eq!(end.found, Found::Image, "{axis} {which}: {range:?}");
        let off = (end.at_um - truly).abs();
        let within = range.check_um.min(play / 2.0 + 1.0);
        assert!(
            off <= within,
            "{axis} {which}: {} µm for {truly}: {range:?}",
            end.at_um
        );
    }
}

/// A run of the workflow `id`, through its Thing, with `settings` for this run alone, which
/// succeeded: its output.
async fn run(client: &Client, id: &str, settings: Json) -> Json {
    let thing = client.thing(id).await.unwrap();
    let job: Json = thing
        .run("run", json!({ "settings": settings }))
        .await
        .unwrap();
    assert_eq!(job["state"], "succeeded", "{id}: {job}");
    job["result"]["output"].clone()
}

/// The record `calibration.stage`'s values, as the server keeps them.
async fn record(client: &Client) -> Json {
    let settings = client.thing("settings").await.unwrap();
    let owner = json!({"owner": "calibration.stage"});
    let read: Json = settings.run("read", owner).await.unwrap();
    assert_eq!(read["version"], 1, "{read}");
    read["values"].clone()
}

/// Where the simulated stage's carriage truly is along z, µm.
async fn truly_z(client: &Client) -> f64 {
    let simulation = client.thing("simulation").await.unwrap();
    let truth: Json = simulation.read("stage_truth").await.unwrap();
    truth["position"]["z"].as_f64().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_workflow_runs_through_its_thing_and_keeps_its_part_of_the_record() {
    let (x, y) = ([-1100.0, 700.0], [-600.0, 900.0]);
    let stage = json!({"version": 1, "values": {
        "x_end": true,
        "x_end_min_um": x[0],
        "x_end_max_um": x[1],
        "y_end": true,
        "y_end_min_um": y[0],
        "y_end_max_um": y[1],
        "x_play_um": 4.0,
        "y_play_um": 2.0,
        "z_reversed": true,
    }});
    let server = Server::builder()
        .named("stage-measured")
        .simulated()
        .seed(move |root| {
            let settings = Path::new("settings");
            root.write(settings.join("device.sim-stage.json"), stage.to_string())?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let client = server.client();

    // The range, found by the image, and kept.
    let output = run(&client, RANGE_OF_MOTION, json!({})).await;
    let range: Range = serde_json::from_value(output.clone()).unwrap();
    ends_near("x", &range.x, x, 4.0);
    ends_near("y", &range.y, y, 2.0);
    assert_eq!(record(&client).await["range"], output);

    // To its middle; then, as the app does, the zero set there, where recentring finds the
    // stage already is, the kept range counted in the frame as it is now.
    let moved = run(&client, RECENTRE, json!({})).await;
    let (mx, my) = (moved["x"].as_f64().unwrap(), moved["y"].as_f64().unwrap());
    assert!((mx - range.x.middle_um).abs() < 1e-9, "{moved}");
    assert!((my - range.y.middle_um).abs() < 1e-9, "{moved}");
    assert!(
        (range.x.middle_um + 200.0).abs() <= range.x.check_um,
        "{range:?}"
    );
    assert!(
        (range.y.middle_um - 150.0).abs() <= range.y.check_um,
        "{range:?}"
    );
    let stage = client.thing("stage").await.unwrap();
    stage
        .run::<Json>("set_zero_position", Json::Null)
        .await
        .unwrap();
    let moved = run(&client, RECENTRE, json!({})).await;
    let (mx, my) = (moved["x"].as_f64().unwrap(), moved["y"].as_f64().unwrap());
    // The zero is where the stage stood, on its nearest step to the middle.
    assert!(
        mx.abs() <= STEP && my.abs() <= STEP,
        "the middle is the zero: {moved}"
    );
    let kept = record(&client).await;
    assert!(kept["range"]["recentred"].is_string(), "{kept}");

    // The backlash, from the middle, near the play of each axis.
    let output = run(&client, BACKLASH, json!({})).await;
    let measured: MeasuredBacklash = serde_json::from_value(output.clone()).unwrap();
    for (name, axis, play) in [("x", &measured.x, 4.0), ("y", &measured.y, 2.0)] {
        assert!((axis.um - play).abs() <= 2.0 * STEP, "{name}: {axis:?}");
    }
    assert_eq!(record(&client).await["backlash"], output);

    // The z direction: the app moves z up, and the user sees the stage go down.
    let before = truly_z(&client).await;
    stage
        .run::<Json>("move_relative", json!({"z": 50.0}))
        .await
        .unwrap();
    let after = truly_z(&client).await;
    assert!(after < before - 49.0, "{before} to {after}: down");
    let output = run(&client, Z_DIRECTION, json!({"seen": "down"})).await;
    let z: ZDirection = serde_json::from_value(output.clone()).unwrap();
    assert_eq!(
        (z.seen, z.was_inverted, z.inverted),
        (Seen::Down, false, true)
    );
    // The app sets it, and now a move up goes up.
    let inverted = json!({"x": false, "y": false, "z": z.inverted});
    stage.write("axis_inverted", &inverted).await.unwrap();
    let before = truly_z(&client).await;
    stage
        .run::<Json>("move_relative", json!({"z": 50.0}))
        .await
        .unwrap();
    let after = truly_z(&client).await;
    assert!(after > before + 49.0, "{before} to {after}: up");
    let output = run(&client, Z_DIRECTION, json!({"seen": "up"})).await;
    let z: ZDirection = serde_json::from_value(output).unwrap();
    assert_eq!((z.was_inverted, z.inverted), (true, true));

    // Each part kept, none in place of another.
    let kept = record(&client).await;
    for part in ["range", "backlash", "z_direction"] {
        assert!(kept[part].is_object(), "{part}: {kept}");
    }
}
