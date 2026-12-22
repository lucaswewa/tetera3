//! Recipes checked and planned: every problem with its JSON path, the nodes in order and
//! placed, the catalogue, and a run's inputs checked by name, type and place.

mod common;

use common::*;
use serde_json::json;
use std::sync::Arc;
use tetera_ext_api::core::{Error, ErrorKind};
use tetera_node_api::{Channels, Image, PortType, ProblemKind, SampleType, Value};
use tetera_pipeline::{Mode, Where};

use ProblemKind as K;

/// A recipe with a problem of each kind a node can have, and some of the graph's.
fn broken() -> tetera_node_api::Recipe {
    recipe(json!({
        "name": "broken",
        "inputs": {
            "frame": { "kind": "image", "channels": 1, "sample": "u8" },
            "x": { "kind": "scalar" }
        },
        "nodes": [
            { "id": "a", "node": "toy.ad", "inputs": { "a": "x", "b": "x" } },
            { "id": "b", "node": "toy.add", "parameters": { "offset": "one" }, "inputs": { "a": "x" } },
            {
                "id": "c", "node": "tetera.crop",
                "parameters": { "x": 0, "y": 0, "width": 0, "height": 1 },
                "inputs": { "image": "x" }
            },
            { "id": "d", "node": "toy.deconvolve", "inputs": { "image": "frame" } },
            { "id": "e", "node": "toy.mean", "inputs": { "image": "nowhere.image", "extra": "x" } }
        ],
        "outputs": { "sum": "b.sum", "sharp": "d.image" }
    }))
}

#[test]
fn a_broken_recipe_names_each_problem_with_its_path() {
    let engine = engine(toys().0, None);
    let problems = engine.check(&broken(), Mode::Batch).unwrap_err();
    let found: Vec<(&str, ProblemKind, &str)> = (problems.problems.iter())
        .map(|p| (p.path.as_str(), p.kind, p.message.as_str()))
        .collect();
    // In the check's order: each node, then the inputs it is fed on, what feeds them, and
    // last their types.
    assert_eq!(
        found,
        [
            (
                "/nodes/0/node",
                K::UnknownNode,
                "node `a`: no node `toy.ad` is registered"
            ),
            (
                "/nodes/1/parameters/offset",
                K::Parameters,
                "node `b`, parameters at `/offset`: it is a string, not a number"
            ),
            (
                "/nodes/2/parameters/width",
                K::Parameters,
                "node `c`, parameters at `/width`: a crop is at least 1 × 1, not 0 × 1"
            ),
            (
                "/nodes/3/node",
                K::NeedsGpu,
                "node `d`: `toy.deconvolve` runs on a GPU alone, and there is none"
            ),
            (
                "/nodes/4/inputs/extra",
                K::UnknownPort,
                "node `e`, input `extra`: `toy.mean` has no such input; its inputs are `image`"
            ),
            (
                "/nodes/1/inputs/b",
                K::Unfed,
                "node `b`, input `b`: nothing feeds it"
            ),
            (
                "/nodes/4/inputs/image",
                K::BadReference,
                "node `e`, input `image`: `nowhere.image` names no node of the recipe"
            ),
            (
                "/nodes/2/inputs/image",
                K::WrongType,
                "node `c`, input `image`: it takes an image, but `x` gives a scalar"
            ),
        ]
    );
    // Planning says the same, and as an error it says every problem.
    let planned = engine.plan(&broken(), batch()).unwrap_err();
    assert_eq!(planned, problems);
    let error = Error::from(planned);
    assert_eq!(error.kind(), ErrorKind::InvalidArgument);
    assert!(
        (error.to_string()).starts_with(
            "recipe `broken` has 8 problems: node `a`: no node `toy.ad` is registered; node `b`"
        ),
        "{error}"
    );
}

#[test]
fn a_live_recipe_takes_only_nodes_that_may_run_live() {
    let gpu = FakeGpu::new();
    let engine = engine(toys().0, as_gpu(&gpu));
    let sharpen = recipe(json!({
        "name": "sharpen",
        "inputs": { "frame": { "kind": "image", "channels": 1, "sample": "u8" } },
        "nodes": [{ "id": "d", "node": "toy.deconvolve", "inputs": { "image": "frame" } }],
        "outputs": { "sharp": "d.image" }
    }));
    engine.check(&sharpen, Mode::Batch).unwrap();
    let problems = engine.check(&sharpen, Mode::Live).unwrap_err().problems;
    assert_eq!(problems.len(), 1);
    assert_eq!(
        (problems[0].path.as_str(), problems[0].kind),
        ("/nodes/0/node", K::NotLive)
    );
    assert_eq!(
        engine.plan(&sharpen, live()).unwrap_err().problems,
        problems
    );
}

/// A frame inverted and measured, and sharpened on a GPU alone.
fn sharpen_and_measure() -> tetera_node_api::Recipe {
    recipe(json!({
        "name": "sharpen and measure",
        "inputs": { "frame": { "kind": "image", "channels": 1, "sample": "u8" } },
        "nodes": [
            { "id": "m", "node": "toy.mean", "inputs": { "image": "i.image" } },
            { "id": "i", "node": "toy.invert", "inputs": { "image": "frame" } },
            { "id": "d", "node": "toy.deconvolve", "inputs": { "image": "i.image" } }
        ],
        "outputs": { "sharp": "d.image", "mean": "m.mean" }
    }))
}

#[test]
fn nodes_run_in_order_each_on_the_gpu_if_it_runs_there() {
    let gpu = FakeGpu::new();
    let engine = engine(toys().0, as_gpu(&gpu));
    let plan = engine.plan(&sharpen_and_measure(), batch()).unwrap();
    assert_eq!(plan.name(), "sharpen and measure");
    assert_eq!(plan.mode(), Mode::Batch);
    assert_eq!(plan.order(), ["i", "m", "d"]);
    assert_eq!(
        plan.placement(),
        [("i", Where::Gpu), ("m", Where::Cpu), ("d", Where::Gpu)]
    );
    assert_eq!(plan.gpu().map(|g| g.name()), Some("fake:0"));
    let grey = PortType::image(Channels::One, SampleType::U8);
    assert_eq!(plan.inputs(), [("frame".to_owned(), grey)]);
    assert_eq!(
        plan.outputs(),
        [("mean", PortType::Scalar), ("sharp", grey)]
    );
    assert!(plan.held().is_empty());

    // On the CPU alone, a node that needs the GPU is refused; the rest run on the CPU.
    let on_cpu = engine.plan(&sharpen_and_measure(), batch().on_cpu());
    let problems = on_cpu.unwrap_err().problems;
    assert_eq!(
        (problems[0].path.as_str(), problems[0].kind, problems.len()),
        ("/nodes/2/node", K::NeedsGpu, 1)
    );
    let mut measure = sharpen_and_measure();
    measure.nodes.pop();
    measure.outputs.remove("sharp");
    let plan = engine.plan(&measure, batch().on_cpu()).unwrap();
    assert_eq!(plan.placement(), [("i", Where::Cpu), ("m", Where::Cpu)]);
    assert!(plan.gpu().is_none());
}

#[test]
fn the_catalogue_lists_every_node_who_registered_it_and_why_it_cant_run() {
    let (nodes, _) = toys();
    let on_cpu = engine(nodes.clone(), None);
    let entries = on_cpu.catalogue();
    let ids: Vec<&str> = entries.iter().map(|e| e.descriptor.id.as_ref()).collect();
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(ids, sorted, "by id");
    assert_eq!(entries.len(), nodes.len() + 2);
    let entry = |id: &str| entries.iter().find(|e| e.descriptor.id == id).unwrap();
    assert_eq!(entry("tetera.crop").by, "tetera.pipeline");
    assert_eq!(entry("toy.add").by, "test.toys");
    assert_eq!(entry("toy.add").unavailable, None);
    assert_eq!(
        entry("toy.deconvolve").unavailable.as_deref(),
        Some(
            "it runs on a GPU alone, and there is none: the engine computes on the CPU, as \
             asked for alone"
        )
    );
    // Listed for the app: the descriptor's fields, who registered it, and why not.
    let listed = serde_json::to_value(entry("toy.deconvolve")).unwrap();
    assert_eq!(listed["id"], "toy.deconvolve");
    assert_eq!(listed["backends"], "gpu");
    assert_eq!(listed["by"], "test.toys");
    assert!(listed["unavailable"].is_string());
    let listed = serde_json::to_value(entry("toy.add")).unwrap();
    assert!(listed.get("unavailable").is_none());

    let with_gpu = engine(nodes, as_gpu(&FakeGpu::new()));
    assert!(with_gpu.catalogue().iter().all(|e| e.unavailable.is_none()));
}

#[test]
fn an_engine_runs_on_the_compute_backends_gpu_unless_told_otherwise() {
    // The server's: the compute backend's CUDA device when it chose one; here, the CPU.
    let engine = tetera_pipeline::Engine::new(Default::default(), COMPUTE.clone());
    assert!(engine.gpu().is_none());
    assert!(engine.nodes().is_empty());
    assert!(Arc::ptr_eq(engine.compute(), &COMPUTE));
    let gpu = FakeGpu::new();
    let engine = engine.with_gpu(as_gpu(&gpu));
    assert_eq!(engine.gpu().map(|g| g.name()), Some("fake:0"));
    assert!(format!("{engine:?}").contains("fake:0"));
    assert!(engine.with_gpu(None).gpu().is_none());
}

#[test]
fn a_runs_inputs_are_checked_by_name_type_and_place() {
    let gpu = FakeGpu::new();
    let engine = engine(toys().0, as_gpu(&gpu));
    let measure = recipe(json!({
        "name": "measure",
        "inputs": {
            "frame": { "kind": "image", "channels": 1, "sample": "u8" },
            "x": { "kind": "scalar" }
        },
        "nodes": [
            { "id": "m", "node": "toy.mean", "inputs": { "image": "frame" } },
            { "id": "s", "node": "toy.add", "inputs": { "a": "x", "b": "m.mean" } }
        ],
        "outputs": { "sum": "s.sum" }
    }));
    let mut plan = engine.plan(&measure, batch()).unwrap();
    let frame = || grey(2, 1, vec![10, 20]);
    let said = |e: Error| (e.kind(), e.to_string());
    let invalid = |m: &str| (ErrorKind::InvalidArgument, m.to_owned());

    let run = plan.run(inputs([("frame", frame()), ("x", Value::Scalar(1.0))]));
    assert_eq!(run.unwrap().outputs["sum"], Value::Scalar(16.0));
    assert_eq!(
        said(plan.run(inputs([("frame", frame())])).unwrap_err()),
        invalid("recipe `measure` takes input `x`, which wasn't given")
    );
    let extra = inputs([
        ("frame", frame()),
        ("x", Value::Scalar(1.0)),
        ("y", Value::Scalar(2.0)),
    ]);
    assert_eq!(
        said(plan.run(extra).unwrap_err()),
        invalid("recipe `measure` has no input `y`")
    );
    let words: Value = Image::filled(2, 1, Channels::One, 7u16).unwrap().into();
    assert_eq!(
        said(
            plan.run(inputs([("frame", words), ("x", Value::Scalar(1.0))]))
                .unwrap_err()
        ),
        invalid(&format!(
            "recipe `measure` takes {} as input `frame`, not {}",
            PortType::image(Channels::One, SampleType::U8),
            PortType::image(Channels::One, SampleType::U16)
        ))
    );
    // A value on a GPU is taken if it is on the plan's, refused if it is on another.
    let on_gpu = gpu.hold(frame());
    let run = plan.run(inputs([
        ("frame", on_gpu.into()),
        ("x", Value::Scalar(1.0)),
    ]));
    assert_eq!(
        run.unwrap().report.copies.downloads,
        1,
        "it comes down for `m`"
    );
    let elsewhere = FakeGpu::named("fake:1").hold(frame());
    assert_eq!(
        said(
            plan.run(inputs([
                ("frame", elsewhere.clone().into()),
                ("x", Value::Scalar(1.0))
            ]))
            .unwrap_err()
        ),
        invalid("recipe `measure` was given input `frame` on `fake:1`, and runs on `fake:0`")
    );
    let mut on_cpu = engine.plan(&measure, batch().on_cpu()).unwrap();
    assert_eq!(
        said(
            on_cpu
                .run(inputs([
                    ("frame", elsewhere.into()),
                    ("x", Value::Scalar(1.0))
                ]))
                .unwrap_err()
        ),
        invalid("recipe `measure` was given input `frame` on `fake:1`, and runs on the CPU alone")
    );

    // A held input is given by the plan, and refused from the run until it is let go.
    plan.hold("x", Value::Scalar(2.0)).unwrap();
    assert_eq!(plan.held(), ["x"]);
    let run = plan.run(inputs([("frame", frame())])).unwrap();
    assert_eq!(run.outputs["sum"], Value::Scalar(17.0));
    assert_eq!(
        said(
            plan.run(inputs([("frame", frame()), ("x", Value::Scalar(1.0))]))
                .unwrap_err()
        ),
        invalid("recipe `measure` holds input `x`; let it go to give it each run")
    );
    assert_eq!(
        said(plan.hold("y", Value::Scalar(2.0)).unwrap_err()),
        invalid("recipe `measure` has no input `y`")
    );
    assert_eq!(
        said(plan.hold("x", frame()).unwrap_err()),
        invalid(&format!(
            "recipe `measure` takes a scalar as input `x`, not {}",
            frame().port_type()
        ))
    );
    assert_eq!(plan.held(), ["x"], "a refused hold keeps what was held");
    plan.release("x").unwrap();
    assert!(plan.held().is_empty());
    assert!(plan.release("y").is_err());
    assert!(plan.run(inputs([("frame", frame())])).is_err());
}

#[test]
fn the_crop_and_measure_example_runs_on_a_full_frame() {
    let engine = engine(Vec::new(), None);
    let example = include_str!("../../tetera-node-api/schema/examples/crop-and-measure.json");
    let example = tetera_node_api::Recipe::from_json(example).unwrap();
    for mode in [Mode::Batch, Mode::Live] {
        engine.check(&example, mode).unwrap();
    }
    let mut plan = engine.plan(&example, batch()).unwrap();
    assert_eq!(
        plan.placement(),
        [("crop", Where::Cpu), ("stats", Where::Cpu)]
    );
    // A full HD frame of three channels of words, each sample its column, row and channel.
    let (w, h) = (1920u32, 1080u32);
    let samples = (0..h)
        .flat_map(|y| (0..w).flat_map(move |x| [x as u16, y as u16, 7]))
        .collect();
    let frame = Image::new(w, h, Channels::Three, samples).unwrap();
    let run = plan.run(inputs([("frame", frame.into())])).unwrap();
    let Value::Image(tetera_node_api::AnyImage::U16(region)) = &run.outputs["region"] else {
        panic!("a region of words")
    };
    assert_eq!((region.width(), region.height()), (64, 64));
    assert_eq!(region.pixel(63, 2), Some(&[63, 2, 7][..]));
    let Value::Table(stats) = &run.outputs["statistics"] else {
        panic!("a table")
    };
    assert_eq!(stats["pixels"], 4096);
    assert_eq!(stats["mean"], json!([31.5, 31.5, 7.0]));
    assert_eq!(stats["min"], json!([0.0, 0.0, 7.0]));
    assert_eq!(stats["max"], json!([63.0, 63.0, 7.0]));
    assert_eq!(run.report.copies, Default::default());
    let ran: Vec<&str> = run.report.ran.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ran, ["crop", "stats"]);
}
