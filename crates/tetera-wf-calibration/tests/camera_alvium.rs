//! The calibrations on the real Alvium 1800 U-507m, through the test kit, with
//! `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it, or its serial number: the server with
//! the simulated stage and that camera, as `vimba`'s settings name it, and Vimba X's
//! transport layers as `VmbC.xml` names them. Skipped, saying so, while the variable isn't
//! set: the camera is opened only with the owner's word.
//!
//! What it asks of the bench: the light on, steady, through a clear part of a slide or the
//! empty stage, and near focus. The camera is monochrome, so `white_balance` is skipped
//! whether it is registered or not, and its own automatic exposure runs first.

use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tetera_client::{Client, Thing};
use tetera_testkit::Server;
use tetera_testkit::wait;

/// The variable naming the camera.
const CAMERA: &str = "TETERA_VIMBA_CAMERA";

/// How long a step waits for the camera, at most: a safety net, not a measure. A run of its
/// automatic exposure in the dark may reach `ExposureAutoMax`, 9 s on the Alvium 1800
/// U-507m, and the calibration takes up to sixteen frames of its own after it.
const CAMERA_NET: Duration = Duration::from_secs(120);

/// The camera the test runs on, as the variable names it; none, and the test says it was
/// skipped, if it isn't set.
fn camera(test: &str) -> Option<String> {
    let named = std::env::var(CAMERA).ok();
    let named = named.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    if named.is_none() {
        eprintln!(
            "skipped {test}: set {CAMERA} to Vimba X's ID or the serial number of an Allied \
             Vision camera, such as DEV_1AB22C00CBC8, to run it on that camera"
        );
    }
    named
}

async fn thing(client: &Client, id: &str) -> Thing {
    let found = client.thing(id).await;
    found.unwrap_or_else(|e| panic!("there is no Thing `{id}`: {e}"))
}

async fn run(client: &Client, id: &str, settings: Value) -> Value {
    let mut invocation = thing(client, id)
        .await
        .invoke("run", json!({ "settings": settings }))
        .await
        .unwrap();
    let job = wait::within("a run", CAMERA_NET, invocation.output::<Value>()).await;
    job.unwrap()
        .unwrap_or_else(|e| panic!("`{id}`'s run didn't complete: {e}"))
}

async fn kept(client: &Client, owner: &str) -> Value {
    let settings = thing(client, "settings").await;
    let stored: Value = settings
        .run("read", json!({ "owner": owner }))
        .await
        .unwrap();
    stored["values"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_alvium_is_calibrated_and_its_background_is_grey() {
    let Some(id) = camera("the calibration on the Alvium") else {
        return;
    };
    let settings = json!({
        "version": tetera_vimba::VERSION,
        "values": { "serial": id, "transport_layers": "" },
    });
    let server = Server::builder()
        .named("camera-calibration-alvium")
        .stage(tetera_sim_stage::KIND)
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
    let status = thing(&client, "status").await;
    let made = wait::until("the camera is made", CAMERA_NET, || async {
        let status: Value = status.read("status").await.ok()?;
        let devices = status["devices"].as_array()?.clone();
        let camera = devices.into_iter().find(|d| d["role"] == "camera")?;
        (camera["level"] == "healthy").then_some(camera)
    })
    .await
    .unwrap_or_else(|e| panic!("{e}: {}", server.said()));
    assert_eq!(made["kind"], tetera_vimba::KIND, "{made}");

    let job = run(&client, "camera_calibration", json!({})).await;
    assert_eq!(job["state"], "succeeded", "{job}: {}", server.said());
    let record = kept(&client, "calibration.camera").await;
    let exposure = &record["exposure"];
    let level = exposure["level"].as_f64().unwrap();
    assert!((level - 0.7).abs() <= 0.05, "{exposure}");
    assert_eq!(
        exposure["camera_auto"], true,
        "the Alvium's own runs first: {exposure}"
    );
    let steps = record["steps"].as_array().unwrap();
    assert_eq!(
        steps[0],
        json!({"workflow": "white_balance", "outcome": "skipped", "reason": "monochrome"})
    );
    assert_eq!(steps[2]["workflow"], "background_detection");
    assert_eq!(steps[2]["outcome"], "ran", "{}", steps[2]);

    let background = kept(&client, "calibration.background").await;
    assert_eq!(background["monochrome"], true);
    assert_eq!(background["setup"], record["setup"]);
    let means = &background["field"]["means"];
    assert_eq!(
        (means[1].as_f64(), means[2].as_f64()),
        (Some(0.0), Some(0.0)),
        "{means}"
    );

    // The colour detector is refused for it; the texture detector measures again.
    let invoked = thing(&client, "background_detection")
        .await
        .invoke("run", json!({"settings": {"detector": "colour"}}))
        .await
        .unwrap();
    let mut invocation = invoked;
    let job = wait::within("a run", CAMERA_NET, invocation.output::<Value>()).await;
    let said = match job.unwrap() {
        Ok(job) => job["error"]["message"].as_str().map(str::to_owned),
        Err(e) => Some(e.to_string()),
    };
    let said = said.expect("the colour detector is refused");
    assert!(
        said.contains("a monochrome camera sees no colour"),
        "{said}"
    );
    let job = run(&client, "background_detection", json!({})).await;
    assert_eq!(job["state"], "succeeded", "{job}");
}
