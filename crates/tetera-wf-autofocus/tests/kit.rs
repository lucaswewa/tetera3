//! Through the test kit (P1.16): the workspace's own server, simulated, the three workflows
//! each a Thing of its own as the app runs them. With the stage 50 µm out of focus,
//! `autofocus` focuses: the stage ends within the depth of field of the simulator's focus. A
//! basic z-stack and a smart z-stack are taken, and each is a dataset in the Gallery
//! (Checkpoint C's step 3). On an empty slide, each fails, and the stage is back where it
//! was. In real time, on the server's own clock: every wait is for a run to end, the kit's
//! net only catching what would otherwise hang.

use serde_json::{Value as Json, json};
use std::time::Duration;
use tetera_client::Thing;
use tetera_testkit::{Server, wait};

/// The net a run takes, failing rather than hanging: long, as the server renders the
/// simulator's frames on the CPU, a second or more each on a machine that builds while it
/// tests, and autofocus sweeps a step for each frame as they come.
const RUN_NET: Duration = Duration::from_secs(900);

/// The depth of field of the simulator's 10× NA 0.28 on its 2.4 µm sites, µm:
/// `λ n / NA² + n e / (M NA)`.
fn depth_of_field() -> f64 {
    0.55 / (0.28 * 0.28) + 2.4 / (10.0 * 0.28)
}

/// The stage's z, µm, as the `stage` Thing reads it.
async fn z(stage: &Thing) -> f64 {
    let position: Json = stage.read("position").await.unwrap();
    position["z"].as_f64().unwrap()
}

/// The stage's z that puts the slide in focus at the sensor's middle, µm, as the
/// simulation's truth says.
async fn in_focus(simulation: &Thing) -> f64 {
    let truth: Json = simulation.read("camera_truth").await.unwrap();
    truth["in_focus_z"].as_f64().unwrap()
}

/// The datasets the Gallery lists, the newest first: their cards.
async fn gallery(thing: &Thing) -> Vec<Json> {
    let listed: Json = thing.run("list_data", json!({})).await.unwrap();
    let entries = listed["entries"].as_array().unwrap();
    entries.iter().map(|e| e["card"].clone()).collect()
}

/// A run of `thing`'s workflow, given `input` (`{}` for the settings kept), within
/// [`RUN_NET`]: its job, or the error it ended with.
async fn run(thing: &Thing, input: Json) -> tetera_client::Result<Json> {
    wait::within("a run", RUN_NET, thing.run("run", input))
        .await
        .unwrap()
}

/// A run of `thing`'s workflow, given `input`, that succeeded: its job's output.
async fn ran(thing: &Thing, input: Json) -> Json {
    let job = run(thing, input).await.unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    job["result"]["output"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn autofocus_focuses_from_50_um_out_and_each_stack_is_in_the_gallery() {
    let server = Server::builder().simulated().start_async().await.unwrap();
    let client = server.client();
    let stage = client.thing("stage").await.unwrap();
    let simulation = client.thing("simulation").await.unwrap();
    let focus = in_focus(&simulation).await;
    // The stage out of focus by 50 µm.
    let out = focus + 50.0;
    let _: Json = stage.run("move_absolute", json!({"z": out})).await.unwrap();
    assert!((z(&stage).await - out).abs() <= 0.32);
    // `a` runs autofocus as its settings are kept.
    let autofocus = client.thing("autofocus").await.unwrap();
    let found = ran(&autofocus, json!({})).await;
    assert_eq!(
        found["mode"], "fast",
        "it sweeps, as the camera streams: {found}"
    );
    let at = z(&stage).await;
    let off = at - in_focus(&simulation).await;
    assert!(
        off.abs() <= depth_of_field() / 2.0,
        "the stage at {at:.2} µm, {off:+.2} µm from the focus"
    );
    let found_z = found["z_um"].as_f64().unwrap();
    assert!((found_z - at).abs() <= 0.32, "{found_z} and {at}");
    // Its curve: some frames of each sweep, however many a loaded machine lost.
    let curve = found["curve"].as_array().unwrap();
    for pass in ["coarse", "fine"] {
        let seen = curve.iter().filter(|p| p["pass"] == pass).count();
        assert!(seen >= 5, "{seen} {pass} frames: {found}");
    }

    // A basic z-stack about where it is now, and a smart one.
    let z_stack = client.thing("z_stack").await.unwrap();
    let basic = ran(&z_stack, json!({})).await;
    assert_eq!(basic["planes"].as_array().unwrap().len(), 9, "{basic}");
    assert!(
        (z(&stage).await - at).abs() <= 0.32,
        "back where it started"
    );
    let smart_stack = client.thing("smart_stack").await.unwrap();
    let smart = ran(&smart_stack, json!({})).await;
    assert_eq!(smart["focused"], true, "{smart}");
    let off = z(&stage).await - in_focus(&simulation).await;
    assert!(
        off.abs() <= depth_of_field() / 2.0,
        "{off:+.2} µm from the focus"
    );

    // Each a dataset in the Gallery, as a z-stack's card shows it.
    let gallery_thing = client.thing("gallery").await.unwrap();
    let cards = gallery(&gallery_thing).await;
    let stacks: Vec<&Json> = (cards.iter())
        .filter(|c| c["card_type"] == "stack")
        .collect();
    assert_eq!(stacks.len(), 2, "{cards:?}");
    for (card, made) in stacks.iter().zip([&smart, &basic]) {
        assert_eq!(card["dataset"], made["dataset"], "{card}");
        assert_eq!(card["kind"], "stack");
        assert_eq!(card["state"], "complete");
    }
    assert!(
        stacks[0]["name"]
            .as_str()
            .unwrap()
            .starts_with("Smart stack "),
        "{}",
        stacks[0]
    );
    assert!(
        stacks[1]["name"].as_str().unwrap().starts_with("Z-stack "),
        "{}",
        stacks[1]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn on_an_empty_slide_autofocus_and_a_smart_stack_fail_and_put_the_stage_back() {
    let server = Server::builder().simulated().start_async().await.unwrap();
    let client = server.client();
    let stage = client.thing("stage").await.unwrap();
    let simulation = client.thing("simulation").await.unwrap();
    let _: Json = simulation.run("remove_sample", json!({})).await.unwrap();
    let start = z(&stage).await;
    let autofocus = client.thing("autofocus").await.unwrap();
    let refused = run(&autofocus, json!({})).await.unwrap_err();
    let said = refused.to_string();
    assert!(said.contains("nothing to focus on"), "{said}");
    assert_eq!(z(&stage).await, start, "back where it started");
    let smart_stack = client.thing("smart_stack").await.unwrap();
    let refused = run(&smart_stack, json!({})).await.unwrap_err();
    let said = refused.to_string();
    assert!(said.contains("no plane was in focus"), "{said}");
    assert_eq!(z(&stage).await, start, "back where it started");
    let gallery_thing = client.thing("gallery").await.unwrap();
    assert!(gallery(&gallery_thing).await.is_empty());
}
