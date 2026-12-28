//! The calibrations through the test kit: the server on the simulator, the slide clear
//! glass, `camera_calibration` run from its Thing while the preview streams, and both
//! records read back through the `settings` Thing, as the app reads them; then
//! `background_detection` run alone. `white_balance` and `flat` are the server's own, once
//! P3.07 and P3.06 register them: until then the record says they were skipped as not
//! registered.

use serde_json::{Value, json};
use std::time::Duration;
use tetera_client::{Client, Thing};
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// How long a run may take, at most: a safety net, not a measure. A calibration measures
/// up to sixteen of the simulator's frames, then the background, on a machine that may be
/// building.
const RUN_NET: Duration = Duration::from_secs(120);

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

#[tokio::test(flavor = "multi_thread")]
async fn the_camera_is_calibrated_through_the_server_and_its_records_read_back() {
    let server = Server::builder()
        .named("camera-calibration")
        .simulated()
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let simulation = thing(&client, "simulation").await;
    simulation.write("sample_type", "glass").await.unwrap();
    let preview = thing(&client, "preview").await;
    let streaming = wait::until("the preview streams", NET, || async {
        (preview.read::<bool>("stream_active").await.ok()?).then_some(())
    });
    streaming.await.unwrap();

    let job = run(&client, "camera_calibration", json!({})).await;
    assert_eq!(job["state"], "succeeded", "{job}: {}", server.said());
    let record = kept(&client, "calibration.camera").await;
    assert_eq!(
        job["result"]["output"], record,
        "the job gives the record back"
    );
    let exposure = &record["exposure"];
    let level = exposure["level"].as_f64().unwrap();
    assert!((level - 0.7).abs() <= 0.05, "{exposure}");
    assert_eq!(
        exposure["camera_auto"], false,
        "the simulator has none of its own"
    );
    let steps = record["steps"].as_array().unwrap();
    let order: Vec<&str> = steps
        .iter()
        .map(|s| s["workflow"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["white_balance", "flat", "background_detection"]);
    for step in &steps[..2] {
        let skipped =
            json!({"workflow": step["workflow"], "outcome": "skipped", "reason": "not_registered"});
        assert!(step["outcome"] == "ran" || *step == skipped, "{step}");
    }
    assert_eq!(steps[2]["outcome"], "ran", "{}", steps[2]);

    let background = kept(&client, "calibration.background").await;
    assert_eq!(background["setup"], record["setup"]);
    assert_eq!(
        (background["binning"].as_u64(), background["width"].as_u64()),
        (Some(4), Some(400))
    );
    assert_eq!(background["monochrome"], false);
    assert_eq!(background["detection"]["detector"], "texture");

    // The background alone, as the app's Settings measure it again.
    let job = run(&client, "background_detection", json!({"coverage": 30})).await;
    assert_eq!(job["state"], "succeeded", "{job}");
    let again = kept(&client, "calibration.background").await;
    assert_eq!(again["detection"]["coverage"], 30.0);
    assert_ne!(again["made"], background["made"], "measured again");
    assert_eq!(job["result"]["output"]["verdict"]["sample"], false, "{job}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_light_through_the_empty_stage_is_a_background_and_settings_are_checked_first() {
    let server = Server::builder()
        .named("camera-calibration-empty")
        .simulated()
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let simulation = thing(&client, "simulation").await;
    // The slide taken off: the light through the empty stage.
    simulation
        .run::<Value>("remove_sample", json!({}))
        .await
        .unwrap();
    let job = run(&client, "background_detection", json!({})).await;
    assert_eq!(
        job["state"], "succeeded",
        "with the slide off, the view is empty: {job}"
    );

    // The workflows' settings checked before they run.
    let invoked = thing(&client, "camera_calibration")
        .await
        .invoke(
            "run",
            json!({"settings": {"level": 0.9, "tolerance": 0.15}}),
        )
        .await;
    let refused = match invoked {
        Ok(mut invocation) => wait::within("a refusal", NET, invocation.output::<Value>())
            .await
            .unwrap()
            .err()
            .map(|e| e.to_string()),
        Err(e) => Some(e.to_string()),
    };
    let refused = refused.expect("a level the band can't reach is refused");
    assert!(refused.contains("reaches full scale"), "{refused}");
}
