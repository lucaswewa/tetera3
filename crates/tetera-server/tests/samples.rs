//! The server with its feature `samples` (P1.29, ADR-0015): the sample extensions installed
//! after the built-ins, before the capture workflow, as anyone's extension would be. Their
//! own tests cover each piece; this one covers the server's assembly of them. The node is
//! in the registry by its extension, and the workflow is a Thing that scans on the simulator
//! into a dataset the Gallery shows with the sample's own card. It runs
//! `tetera-server-samples`, the binary built only with the feature, which the app's
//! end-to-end tests start where a test asks for the samples (P1.30).

#![cfg(feature = "samples")]

mod common;

use common::{Run, Scratch, act, on_the_cpu, request};
use serde_json::{Value, json};
use std::process::Command;

/// The simulated instrument, as `configs/simulated.toml` has it, on a port the system picks.
const SIMULATED: &str =
    "[server]\nport = 0\n[devices]\nstage = \"sim-stage\"\ncamera = \"sim-camera\"\n";

/// The sample extensions' IDs, in the order the server installs them.
const SAMPLES: [&str; 2] = [
    "org.tetera.samples.invert",
    "org.tetera.samples.spiral-scan",
];

/// `tetera-server-samples` with `args`, on the CPU alone unless the test run asks for the
/// GPU, as [`Run::server`]'s plain server is.
fn with_the_samples(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tetera-server-samples"));
    command.args(args);
    on_the_cpu(&mut command);
    command
}

/// `path`'s answer on `address`, which must be a 200, as JSON.
fn read(address: &str, path: &str) -> Value {
    let answer = request(address, "GET", path);
    assert!(
        answer.status.ends_with("200 OK"),
        "GET {path}: {}: {}",
        answer.status,
        answer.text()
    );
    serde_json::from_slice(&answer.body).unwrap()
}

#[test]
fn with_the_samples_the_node_is_registered_and_the_spiral_scan_runs_on_the_simulator() {
    let scratch = Scratch::new("samples");
    let config = scratch.config(SIMULATED);
    let mut server = Run::spawn(with_the_samples(&["--config", config.to_str().unwrap()]));
    let address = server.address().expect("it serves");

    // The samples are installed after the other built-ins; the ISP's nodes, and M4's scans and
    // stitching, after them all, each over the calibration sets (ADR-0039, docs/phases/m4.md);
    // and the capture workflow last.
    let installed = read(&address, "/api/v1/extensions/extensions");
    let ids: Vec<&str> = (installed.as_array().expect("a list").iter())
        .map(|e| e["id"].as_str().expect("an ID"))
        .collect();
    assert!(ids.len() > 6, "{ids:?}");
    assert_eq!(
        ids[ids.len() - 6..],
        [
            SAMPLES[0],
            SAMPLES[1],
            tetera_nodes_isp::EXTENSION,
            tetera_wf_scan::EXTENSION,
            tetera_stitch::EXTENSION,
            "tetera.wf-capture"
        ]
    );

    // What the registries hold, each by the extension that registered it.
    let registered = read(&address, "/api/v1/extensions/registered");
    let by = |what: &str, id: &str| -> Vec<&str> {
        (registered.as_array().expect("a list").iter())
            .filter(|l| l["what"] == what && l["id"] == id)
            .map(|l| l["by"].as_str().expect("its extension"))
            .collect()
    };
    assert_eq!(by("node", "samples.invert"), [SAMPLES[0]], "{registered}");
    assert_eq!(by("workflow", "spiral_scan"), [SAMPLES[1]], "{registered}");
    assert_eq!(
        by("card_type", "samples.spiral_scan"),
        [SAMPLES[1]],
        "{registered}"
    );

    // The workflow is a Thing by its ID: its settings are its properties, and it runs.
    let described = read(&address, "/api/v1/spiral_scan/");
    for property in ["frames", "spacing", "name", "settings_ui"] {
        assert!(
            described["properties"].get(property).is_some(),
            "{property}: {described}"
        );
    }
    assert!(described["actions"].get("run").is_some(), "{described}");

    // Three frames, for this run alone, on the simulated stage and camera at their defaults.
    let run = json!({ "settings": { "frames": 3 }, "title": "Through the server" });
    let record = act(&address, "/api/v1/spiral_scan/run", &run.to_string());
    assert_eq!(record["status"], "completed", "{record}");
    let job = &record["output"];
    assert_eq!(job["state"], "succeeded", "{record}");
    let output = &job["result"]["output"];
    assert_eq!(output["frames"], 3, "{record}");
    let dataset = output["dataset"].as_str().expect("its dataset");

    // The Gallery shows the scan with the sample's card, every frame planned taken.
    let which = json!({ "dataset": dataset }).to_string();
    let details = act(&address, "/api/v1/gallery/details", &which);
    assert_eq!(details["status"], "completed", "{details}");
    let entry = &details["output"]["entry"];
    assert_eq!(
        entry["card"]["card_type"], "samples.spiral_scan",
        "{details}"
    );
    assert_eq!(entry["frames"], 3, "{details}");
    assert_eq!(entry["planned"], 3, "{details}");
    server.kill();
}
