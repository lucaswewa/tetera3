//! P2.12b's Done when, through the test kit (P1.16): the workspace's own server, simulated,
//! with the fixture installed as a package in its data root, as P2.09's host installs one. A
//! workflow of the fixture's runs from its Thing, drives the simulated stage and camera, writes
//! a dataset, and is cancelled on its way; a worker killed in the middle of a run fails its job,
//! and the server goes on.
//!
//! The server makes the fixture's environment as it starts, from what uv's cache holds, which
//! the gates fill before the tests: `UV_OFFLINE` keeps it off the network. In real time, on the
//! simulator's own clock: every wait is for a condition, the kit's net only catching what would
//! otherwise hang.

use super::supervision::{kill, listener, told};
use super::{ID, fixture};
use serde_json::{Value as Json, json};
use std::io::Cursor;
use tetera_client::{Client, Status, Thing};
use tetera_ext_host::{Extensions, Writer};
use tetera_testkit::wait::{self, NET};
use tetera_testkit::{DataRoot, Server};

/// The fixture's package, as an author would make it: its manifest, which lends its workflows
/// the instrument, its project, its lock, and its module `flows`.
fn package() -> Vec<u8> {
    let manifest = format!(
        r#"[extension]
id = "{ID}"
name = "P2.12b's fixture"
publisher = "Tetera"
version = "0.1.0"
license = "MIT"
description = "Workflows for P2.12b's tests."
extension_api = "^1.0.0-alpha.2"
permissions = ["instrument"]

[extension.provides]
workflows = {workflows:?}
panels = ["fixture.stack"]
card_types = ["fixture.stack"]

[python]
entry = "flows"
requires_python = ">=3.13"
"#,
        workflows = super::workflows::WORKFLOWS,
    );
    let read = |name: &str| std::fs::read(fixture().join(name)).unwrap();
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", manifest.as_bytes())
        .unwrap()
        .file("pyproject.toml", &read("pyproject.toml"))
        .unwrap()
        .file("uv.lock", &read("uv.lock"))
        .unwrap()
        .file("flows.py", &read("flows.py"))
        .unwrap();
    writer.finish().unwrap()
}

/// Installs the fixture's package into `root`'s extensions, to load at the server's start.
fn install(root: &DataRoot) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let extensions = Extensions::open(&root.path().join("extensions"))?;
    extensions.install(Cursor::new(package()))?;
    Ok(())
}

/// The workflow `id`'s Thing.
async fn thing(client: &Client, id: &str) -> Thing {
    let found = client.thing(id).await;
    found.unwrap_or_else(|e| panic!("there is no Thing `{id}`: {e}"))
}

/// Runs the workflow `id`'s Thing with `settings`: the job, once its run has completed.
async fn run(client: &Client, id: &str, settings: Json) -> Json {
    let thing = thing(client, id).await;
    let mut invocation = thing
        .invoke("run", json!({ "settings": settings }))
        .await
        .unwrap();
    let job = wait::within("a run", NET, invocation.output::<Json>()).await;
    job.unwrap()
        .unwrap_or_else(|e| panic!("`{id}`'s run didn't complete: {e}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_runs_from_its_thing_on_the_simulator_and_the_server_outlives_its_worker() {
    let started = Server::builder()
        .named("python-workflows")
        .simulated()
        .env("UV_OFFLINE", "1")
        .seed(install)
        .start_async()
        .await;
    let mut server = started.unwrap();
    let client = server.client();

    // A stack, of the simulated camera's frames, a step apart on the simulated stage: on its
    // defaults, which the host fills in.
    let job = run(&client, "stack", json!({})).await;
    assert_eq!(job["state"], "succeeded", "{job}");
    let result = &job["result"];
    assert_eq!(result["summary"], "Took 3 frames");
    assert_eq!(result["output"]["frames"], 3);
    assert_eq!(
        result["datasets"],
        json!([result["output"]["dataset"]]),
        "{job}"
    );

    // A move along x, 2 s at the simulated stage's speed, cancelled on its way.
    let stage = client.thing("stage").await.unwrap();
    let mut moving = stage.observe::<bool>("moving").await.unwrap();
    let mut invocation = (thing(&client, "moves").await)
        .invoke("run", json!({ "settings": { "x_um": 40_000.0 } }))
        .await
        .unwrap();
    let under_way = async {
        loop {
            match moving.next().await.unwrap() {
                Some(true) => return,
                Some(false) => {}
                None => panic!("the stage's `moving` ended"),
            }
        }
    };
    wait::within("the stage to move", NET, under_way)
        .await
        .unwrap();
    assert!(invocation.cancel().await.unwrap());
    let ended = wait::within("the cancelled run", NET, invocation.wait()).await;
    assert_eq!(ended.unwrap().unwrap().status, Status::Cancelled);
    assert!(
        !stage.read::<bool>("moving").await.unwrap(),
        "halted, and still"
    );
    let at: Json = stage.read("position").await.unwrap();
    let x = at["x"].as_f64().unwrap();
    assert!(0.0 < x && x < 40_000.0, "halted on its way, at x {x} µm");

    // A run whose worker is killed fails, saying so; the server goes on, and runs the next.
    let (listener, port) = listener();
    let mut invocation = (thing(&client, "blocks").await)
        .invoke("run", json!({ "settings": { "port": port } }))
        .await
        .unwrap();
    let (_told, pid) = tokio::task::spawn_blocking(move || told(listener))
        .await
        .unwrap();
    kill(pid);
    let ended = wait::within("the killed run", NET, invocation.wait()).await;
    let record = ended.unwrap().unwrap();
    assert_eq!(record.status, Status::Error);
    let problem = format!("{:?}", record.error);
    assert!(
        problem.contains("extension `fixture.nodes`'s worker failed during `blocks`"),
        "{problem}"
    );
    assert!(server.is_running(), "the server died with its worker");
    let job = run(&client, "stack", json!({ "frames": 1 })).await;
    assert_eq!(job["result"]["output"]["frames"], 1, "{job}");
}
