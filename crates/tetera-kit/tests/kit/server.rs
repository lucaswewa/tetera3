//! P2.13's Done when: each sample, made by `new` ([`super::samples`]), built, packed by the
//! kit and installed as the server installs a package, runs in the workspace's own server,
//! simulated, through the test kit (P1.16).
//!
//! - **`ext-hello`,** its library as the gates build it: its node runs in the live view, where
//!   a gain of 0 makes the frames black; its workflow runs from its Thing, taking frames along
//!   x into a dataset, the step's unit in its panel.
//! - **`py-threshold`:** its node runs in the live view, where a level of 1 keeps nothing.
//! - **`py-spiral-scan`:** its workflow runs from its Thing, taking frames along a spiral
//!   into a dataset.
//!
//! **One server for them all,** as each server makes the Python extensions' environments anew,
//! of NumPy's thousands of files: from what uv's cache holds, which the gates fill before the
//! tests, and `UV_OFFLINE` keeps it off the network. In real time, on the simulator's own
//! clock: every wait is for a condition, the kit's net only catching what would otherwise
//! hang. A Thing that isn't there is said as such; the server's log, which the kit prints when
//! a test fails, says why.

use super::samples::SAMPLES;
use super::{Scratch, library, workspace};
use serde_json::{Value as Json, json};
use std::io::Cursor;
use tetera_client::mjpeg::Frames;
use tetera_client::{Client, Thing};
use tetera_ext_host::Extensions;
use tetera_kit::{Tools, pack};
use tetera_testkit::wait::{self, NET};
use tetera_testkit::{DataRoot, Server};

/// The samples, packed by the kit as their authors would pack them: the Rust one with the
/// library the gates built; the Python ones with a uv that says their lock is right, as
/// [`super::samples`] holds it to the template's, which pins the SDK's.
fn packages(scratch: &Scratch) -> Vec<Vec<u8>> {
    let samples = workspace().join("extensions").join("samples");
    let tools = |rust: bool| Tools {
        library: rust.then(|| library("ext-hello")),
        uv: Some(scratch.agreeing_uv()),
        ..Tools::default()
    };
    (SAMPLES.iter())
        .map(|(template, _, folder)| {
            let packed = pack(
                &samples.join(folder),
                Some(&scratch.0),
                &tools(template.is_rust()),
            );
            let packed = packed.unwrap_or_else(|why| panic!("{folder}: {why}"));
            std::fs::read(&packed.path).unwrap()
        })
        .collect()
}

/// Installs `packages` into `root`'s extensions, as the server's route does, to load at its
/// start.
fn install(
    root: &DataRoot,
    packages: &[Vec<u8>],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let extensions = Extensions::open(&root.path().join("extensions"))?;
    for package in packages {
        extensions.install(Cursor::new(package))?;
    }
    Ok(())
}

/// The Thing `id`.
async fn thing(client: &Client, id: &str) -> Thing {
    let found = client.thing(id).await;
    found.unwrap_or_else(|e| panic!("there is no Thing `{id}`: {e}"))
}

/// The `extensions` Thing's property `name`.
async fn extensions(client: &Client, name: &str) -> Json {
    thing(client, "extensions").await.read(name).await.unwrap()
}

/// Runs the workflow `id`'s Thing with `settings`: the job, once its run has completed.
async fn run(client: &Client, id: &str, settings: Json) -> Json {
    let thing = thing(client, id).await;
    let mut invocation = (thing.invoke("run", json!({ "settings": settings })).await).unwrap();
    let job = wait::within("a run", NET, invocation.output::<Json>()).await;
    job.unwrap()
        .unwrap_or_else(|e| panic!("`{id}`'s run didn't complete: {e}"))
}

/// How bright a JPEG is: the mean of its samples, from 0 to 255.
fn brightness(jpeg: &[u8]) -> f64 {
    let decoded = tetera_jpeg::decode(jpeg, 1 << 26).unwrap();
    let samples = decoded.samples();
    let sum: f64 = samples.iter().map(|&s| f64::from(s)).sum();
    sum / samples.len() as f64
}

/// Waits for a part of `frames` as bright as `bright` says, as the frames the session made
/// before what changed reached it come first: its brightness.
async fn until(frames: &mut Frames, what: &str, bright: impl Fn(f64) -> bool) -> f64 {
    let found = wait::within(what, NET, async {
        loop {
            let part = frames.next().await.unwrap().expect("the stream is open");
            let seen = brightness(&part);
            if bright(seen) {
                return seen;
            }
        }
    });
    found
        .await
        .unwrap_or_else(|e| panic!("no frame {what}: {e}"))
}

/// Darker than this, a frame is black, but for the JPEG's ringing.
const BLACK: f64 = 2.0;

#[tokio::test(flavor = "multi_thread")]
async fn each_sample_packed_by_the_kit_and_installed_runs_in_the_server() {
    let scratch = Scratch::new();
    let packages = packages(&scratch);
    let started = Server::builder()
        .named("kit-samples")
        .simulated()
        .env("UV_OFFLINE", "1")
        .seed(move |root| install(root, &packages))
        .start_async()
        .await;
    let server = started.unwrap();
    let client = server.client();

    // Each is loaded, and registers what its manifest provides.
    let plan = extensions(&client, "plan").await;
    for (_, id, _) in SAMPLES {
        let planned = (plan.as_array().unwrap().iter()).find(|p| p["id"] == id);
        let planned = planned.unwrap_or_else(|| panic!("{id} isn't in the plan: {plan}"));
        assert_eq!(planned["does"], "load", "{planned}");
    }
    let registered = extensions(&client, "registered").await;
    let by = |what: &str, id: &str| -> Vec<String> {
        (registered.as_array().unwrap().iter())
            .filter(|r| r["what"] == what && r["id"] == id)
            .map(|r| r["by"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(by("node", "samples.hello"), [SAMPLES[0].1], "{registered}");
    assert_eq!(
        by("workflow", "samples_hello"),
        [SAMPLES[0].1],
        "{registered}"
    );
    assert_eq!(
        by("node", "samples.threshold"),
        [SAMPLES[1].1],
        "{registered}"
    );
    let spiral = by("workflow", "samples_spiral_scan");
    assert_eq!(spiral, [SAMPLES[2].1], "{registered}");

    // Both nodes may run in the live view, which shows the simulator's frames.
    let preview = thing(&client, "preview").await;
    let nodes: Vec<Json> = preview.read("live_nodes").await.unwrap();
    for (node, by) in [
        ("samples.hello", SAMPLES[0].1),
        ("samples.threshold", SAMPLES[1].1),
    ] {
        let found = nodes.iter().any(|n| n["node"] == node && n["by"] == by);
        assert!(found, "{node} isn't one the live view runs: {nodes:?}");
    }
    let mut frames = preview.mjpeg("lores_mjpeg_stream").await.unwrap();
    let shown = until(&mut frames, "with the specimen", |b| b > 4.0 * BLACK).await;

    // In the live view, each node makes the frames black, and they come back without it.
    for (node, parameters) in [
        ("samples.hello", json!({"gain": 0.0})),
        ("samples.threshold", json!({"level": 1.0})),
    ] {
        let chosen = json!({"node": node, "parameters": parameters});
        preview.write("live_node", &chosen).await.unwrap();
        until(&mut frames, &format!("black, by {node}"), |b| b < BLACK).await;
        let error: Option<Json> = preview.read("live_node_error").await.unwrap();
        assert_eq!(error, None, "{node}");
        preview.reset("live_node").await.unwrap();
        let back = |b: f64| b > shown / 2.0;
        until(&mut frames, &format!("back, without {node}"), back).await;
    }

    // The workflows run while the camera streams for the live view, as it does while the app
    // shows it: each takes the preview's frames then.
    // The Rust workflow, from its Thing: frames along x into a dataset, its unit in its panel.
    let hello = thing(&client, "samples_hello").await;
    let panel: Json = hello.read("settings_ui").await.unwrap();
    assert!(panel.to_string().contains(r#""unit":"µm""#), "{panel}");
    let job = run(
        &client,
        "samples_hello",
        json!({"frames": 2, "step_um": 50.0}),
    )
    .await;
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["result"]["summary"], "Took 2 frames along x", "{job}");
    assert_eq!(job["result"]["output"]["frames"], 2, "{job}");

    // The Python workflow, from its Thing, on its defaults but for its frames.
    let job = run(&client, "samples_spiral_scan", json!({"frames": 3})).await;
    assert_eq!(job["state"], "succeeded", "{job}");
    let result = &job["result"];
    assert_eq!(result["summary"], "Took 3 frames along a spiral", "{job}");
    assert_eq!(result["output"]["frames"], 3, "{job}");
    assert_eq!(result["output"]["spacing_um"], 250.0, "{job}");
    assert_eq!(
        result["datasets"],
        json!([result["output"]["dataset"]]),
        "{job}"
    );
    drop(frames);
}
