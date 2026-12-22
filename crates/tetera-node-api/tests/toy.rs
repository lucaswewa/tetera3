//! Toy nodes prepared and run, alone and in checked recipes, on the CPU and a fake GPU.

mod common;

use common::*;
use std::collections::BTreeMap;
use tetera_node_api::node::run_once;
use tetera_node_api::{Channels, Context, Gpu, PortType, SampleType, Source, Target, Value, check};

#[test]
fn every_toy_node_s_descriptor_is_sound() {
    let (nodes, _) = catalog();
    for node in &nodes {
        node.descriptor().check().unwrap();
    }
}

#[test]
fn a_node_is_prepared_once_and_its_step_runs_on_one_input_after_another() {
    let counter = count();
    let mut step = counter.prepare(&serde_json::json!({})).unwrap();
    let tick = Value::Scalar(0.0);
    let runs: Vec<Value> = (0..3)
        .map(|_| step.run(&Context::cpu(), &[&tick]).unwrap().remove(0))
        .collect();
    assert_eq!(
        runs,
        [Value::Scalar(1.0), Value::Scalar(2.0), Value::Scalar(3.0)]
    );
    let mut again = counter.prepare(&serde_json::json!({})).unwrap();
    let first = again.run(&Context::cpu(), &[&tick]).unwrap();
    assert_eq!(first, [Value::Scalar(1.0)], "a new step starts afresh");
    assert!(counter.descriptor().stateful);
}

#[test]
fn running_a_node_once_checks_what_it_is_given_and_what_it_gives() {
    let (_, log) = catalog();
    let adder = add("1.0.0", log.clone());
    let (a, b) = (Value::Scalar(1.0), Value::Scalar(2.0));
    let params = serde_json::json!({"offset": 10});
    let out = run_once(adder.as_ref(), &params, &Context::cpu(), &[&a, &b]).unwrap();
    assert_eq!(out, [Value::Scalar(13.0)]);
    assert_eq!(*log.lock().unwrap(), [13.0]);
    let err = |r: tetera_core::Result<Vec<Value>>| r.unwrap_err().to_string();
    assert_eq!(
        err(run_once(adder.as_ref(), &params, &Context::cpu(), &[&a])),
        "node `toy.add` takes 2 inputs, not 1"
    );
    let grey = bytes(1, 1, vec![0]);
    assert_eq!(
        err(run_once(
            adder.as_ref(),
            &params,
            &Context::cpu(),
            &[&a, &grey]
        )),
        "node `toy.add`'s input `b` takes a scalar, not an image of 1 channel of u8"
    );
    assert_eq!(
        err(run_once(
            liar().as_ref(),
            &serde_json::json!({}),
            &Context::cpu(),
            &[]
        )),
        "node `toy.liar`'s output `out` is a scalar, but it gave a table"
    );
    assert_eq!(
        err(run_once(
            adder.as_ref(),
            &serde_json::json!({"offset": "x"}),
            &Context::cpu(),
            &[&a, &b]
        )),
        "invalid type: string \"x\", expected f64"
    );
}

#[test]
fn a_node_that_follows_its_input_gives_that_input_s_type() {
    let rgb = Value::from(tetera_node_api::Image::filled(2, 1, Channels::Three, 10u8).unwrap());
    let out = run_once(
        invert().as_ref(),
        &serde_json::json!({}),
        &Context::cpu(),
        &[&rgb],
    )
    .unwrap();
    assert_eq!(
        out[0].port_type(),
        PortType::image(Channels::Three, SampleType::U8)
    );
    let expected = tetera_node_api::Image::filled(2, 1, Channels::Three, 245u8).unwrap();
    assert_eq!(out, [Value::from(expected)]);
}

const MEASURE: &str = r#"{
    "name": "invert and measure",
    "inputs": { "frame": { "kind": "image", "channels": 1, "sample": "u8" } },
    "nodes": [
        { "id": "stats", "node": "toy.mean", "inputs": { "image": "dark.image" } },
        { "id": "dark", "node": "toy.invert", "inputs": { "image": "frame" } }
    ],
    "outputs": { "mean": "stats.mean", "size": "stats.size", "inverted": "dark.image" }
}"#;

#[test]
fn a_checked_recipe_runs_its_nodes_after_those_that_feed_them() {
    let (nodes, _) = catalog();
    let mut checked = check(&recipe(MEASURE), &nodes, Target::live()).unwrap();
    assert_eq!(
        checked.order(),
        ["dark", "stats"],
        "invert first, though listed second"
    );
    assert_eq!(checked.nodes[0].sources, [Source::Input(0)]);
    assert_eq!(
        checked.nodes[1].sources,
        [Source::Output { node: 0, port: 0 }]
    );
    assert_eq!(checked.nodes[1].index, 0);
    let grey = PortType::image(Channels::One, SampleType::U8);
    assert_eq!(
        checked.nodes[0].outputs,
        [grey],
        "its input's type, followed"
    );
    let names: Vec<(&str, PortType)> = checked
        .outputs
        .iter()
        .map(|o| (o.name.as_str(), o.ty))
        .collect();
    assert_eq!(
        names,
        [
            ("inverted", grey),
            ("mean", PortType::Scalar),
            ("size", PortType::Table)
        ]
    );
    assert!(format!("{checked:?}").contains(r#"order: ["dark", "stats"]"#));
    let inputs = BTreeMap::from([("frame", bytes(2, 1, vec![0, 100]))]);
    let out = run(&mut checked, None, &inputs).unwrap();
    assert_eq!(out["inverted"], bytes(2, 1, vec![255, 155]));
    assert_eq!(out["mean"], Value::Scalar(205.0));
    let Value::Table(size) = &out["size"] else {
        panic!("a table")
    };
    assert_eq!((&size["width"], &size["height"]), (&2.into(), &1.into()));
}

#[test]
fn a_diamond_runs_each_node_once_and_ties_keep_the_recipe_s_order() {
    let (nodes, log) = catalog();
    let text = r#"{
        "name": "diamond",
        "inputs": { "x": { "kind": "scalar" }, "y": { "kind": "scalar" } },
        "nodes": [
            { "id": "last", "node": "toy.add", "inputs": { "a": "left.sum", "b": "right.sum" } },
            { "id": "right", "node": "toy.add", "parameters": { "offset": 100 }, "inputs": { "a": "x", "b": "y" } },
            { "id": "left", "node": "toy.add", "inputs": { "a": "x", "b": "x" } }
        ],
        "outputs": { "total": "last.sum", "left": "left.sum" }
    }"#;
    let mut checked = check(&recipe(text), &nodes, Target::batch()).unwrap();
    assert_eq!(checked.order(), ["right", "left", "last"]);
    let inputs = BTreeMap::from([("x", Value::Scalar(1.0)), ("y", Value::Scalar(2.0))]);
    let out = run(&mut checked, None, &inputs).unwrap();
    assert_eq!(
        (&out["total"], &out["left"]),
        (&Value::Scalar(105.0), &Value::Scalar(2.0))
    );
    assert_eq!(
        *log.lock().unwrap(),
        [103.0, 2.0, 105.0],
        "each node once, in order"
    );
}

#[test]
fn the_newest_version_a_recipe_allows_is_chosen() {
    let (nodes, _) = catalog();
    let text = |version: &str| {
        format!(
            r#"{{"name": "r", "inputs": {{"x": {{"kind": "scalar"}}}},
                "nodes": [{{"id": "a", "node": "toy.add", {version} "inputs": {{"a": "x", "b": "x"}}}}],
                "outputs": {{"o": "a.sum"}}}}"#
        )
    };
    let chosen = |version: &str| {
        let checked = check(&recipe(&text(version)), &nodes, Target::batch()).unwrap();
        checked.nodes[0].descriptor.version.to_string()
    };
    assert_eq!(chosen(""), "2.0.0", "the newest, when none is asked for");
    assert_eq!(chosen(r#""version": "^1","#), "1.2.0");
    assert_eq!(chosen(r#""version": "~1.0","#), "1.0.0");
    assert_eq!(chosen(r#""version": ">=1.1, <3","#), "2.0.0");
}

#[test]
fn on_a_gpu_rasters_stay_there_between_the_nodes_that_run_there() {
    let (nodes, _) = catalog();
    let text = r#"{
        "name": "twice",
        "inputs": { "frame": { "kind": "image", "channels": 1, "sample": "u8" } },
        "nodes": [
            { "id": "once", "node": "toy.invert", "inputs": { "image": "frame" } },
            { "id": "twice", "node": "toy.invert", "inputs": { "image": "once.image" } },
            { "id": "stats", "node": "toy.mean", "inputs": { "image": "twice.image" } }
        ],
        "outputs": { "mean": "stats.mean", "image": "twice.image" }
    }"#;
    let gpu = FakeGpu::default();
    let mut checked = check(&recipe(text), &nodes, Target::live().with_gpu()).unwrap();
    let inputs = BTreeMap::from([("frame", bytes(2, 1, vec![10, 20]))]);
    let out = run(&mut checked, Some(&gpu), &inputs).unwrap();
    assert_eq!(out["mean"], Value::Scalar(15.0));
    let Value::Device(on_gpu) = &out["image"] else {
        panic!("left on the GPU")
    };
    assert_eq!(on_gpu.buffer().device(), "fake:0");
    assert_eq!(gpu.download(on_gpu).unwrap(), bytes(2, 1, vec![10, 20]));
    // Up once for the frame, and once for each output a step made there; down once, for
    // the CPU's node, and once above.
    assert_eq!(
        (*gpu.uploads.lock().unwrap(), *gpu.downloads.lock().unwrap()),
        (3, 2)
    );
    let mut on_cpu = check(&recipe(text), &nodes, Target::live()).unwrap();
    let out = run(&mut on_cpu, None, &inputs).unwrap();
    assert_eq!(out["image"], bytes(2, 1, vec![10, 20]), "the CPU agrees");
}
