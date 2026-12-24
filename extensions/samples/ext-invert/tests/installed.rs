//! `samples.invert` installed as the server installs it, after the pipeline's glue nodes and
//! the stock nodes: in the registry as the sample's, and run in recipes by the pipeline's
//! engine, on the CPU, and with `TETERA_CUDA=1` between nodes on the GPU, where the engine
//! copies its image to the host and back.

use std::collections::BTreeMap;
use std::sync::Arc;
use tetera_compute::Compute;
use tetera_compute::cuda_or_skip;
use tetera_ext_api::node::{AnyImage, Channels, Image, Recipe, Value};
use tetera_ext_api::prelude::*;
use tetera_ext_api::registrar::What;
use tetera_ext_api::serde_json::{Value as Json, json};
use tetera_pipeline::{Engine, Options, Where};

/// The extension, as the server installs it (ADR-0015).
const EXTENSION: &str = "org.tetera.samples.invert";

/// An extension's entry point, as the server installs it.
type Register = fn(&mut Registrar) -> Result<()>;

/// A registrar with the pipeline's glue nodes, the stock nodes and the sample, installed in
/// the server's order.
fn registrar() -> Registrar {
    let mut registrar = Registrar::new();
    let builtins: [(&str, Register); 3] = [
        ("tetera.pipeline", tetera_pipeline::register),
        ("tetera.nodes-stock", tetera_nodes_stock::register),
        (EXTENSION, ext_invert::register),
    ];
    for (id, register) in builtins {
        let about = About::new(id, id, Version::new(0, 1, 0));
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
    }
    registrar
}

/// An engine over every node `registrar` holds, on the CPU.
fn engine(registrar: &Registrar) -> Engine {
    Engine::new(
        registrar.nodes().clone(),
        Arc::new(Compute::cpu_only().unwrap()),
    )
}

/// Options for batch runs, on a clock that stands still.
fn batch() -> Options {
    Options::batch(Arc::new(ManualClock::default()))
}

fn recipe(json: Json) -> Recipe {
    Recipe::from_json(&json.to_string()).unwrap()
}

/// A colour image's top left two pixels, inverted to `maximum`.
fn crop_and_invert(maximum: Json) -> Recipe {
    recipe(json!({
        "name": "crop and invert",
        "inputs": { "frame": { "kind": "image", "channels": 3, "sample": "u16" } },
        "nodes": [
            { "id": "crop", "node": "tetera.crop", "parameters": { "x": 0, "y": 0, "width": 2, "height": 1 }, "inputs": { "image": "frame" } },
            { "id": "invert", "node": "samples.invert", "version": "^1", "parameters": { "maximum": maximum }, "inputs": { "image": "crop.image" } }
        ],
        "outputs": { "inverted": "invert.image" }
    }))
}

/// A 4 × 2 colour image of 12-bit words, each its place.
fn frame() -> Value {
    let samples = (0..4 * 2 * 3).map(|i: u16| i * 100).collect();
    Image::new(4, 2, Channels::Three, samples).unwrap().into()
}

fn inputs(frame: Value) -> BTreeMap<String, Value> {
    BTreeMap::from([("frame".to_owned(), frame)])
}

#[test]
fn it_is_in_the_registry_as_the_samples_and_a_recipe_finds_it() {
    let registrar = registrar();
    let node = registrar.nodes().find(ext_invert::ID, None).unwrap();
    let version = node.descriptor().version.clone();
    assert_eq!(version, Version::new(1, 0, 0));
    let registered = registrar.nodes().get(ext_invert::ID, &version).unwrap();
    assert_eq!(registered.by, EXTENSION);
    let listed = registrar.list();
    let ours: Vec<_> = (listed.iter())
        .filter(|l| l.by == EXTENSION)
        .map(|l| (l.what, l.id.as_str()))
        .collect();
    assert_eq!(ours, [(What::Node, ext_invert::ID)], "the node alone");
    // A second extension can't register it again at its version.
    let again = extension::from_fn(
        About::new("org.example.inverts", "Inverts", Version::new(0, 1, 0)),
        ext_invert::register,
    );
    let mut registrar = registrar;
    let e = registrar.install(&again).unwrap_err();
    assert_eq!(
        e.message(),
        "extension `org.example.inverts` is refused: node `samples.invert` version `1.0.0` \
         is `org.tetera.samples.invert`'s already"
    );
}

#[test]
fn a_recipe_inverts_with_it_on_the_cpu_in_batches_and_live() {
    let registrar = registrar();
    let engine = engine(&registrar);
    let mut plan = engine
        .plan(&crop_and_invert(json!(4_095)), batch())
        .unwrap();
    assert_eq!(
        plan.placement(),
        [("crop", Where::Cpu), ("invert", Where::Cpu)]
    );
    let run = plan.run(inputs(frame())).unwrap();
    let inverted: Vec<u16> = (0..6).map(|i: u16| 4_095 - i * 100).collect();
    let expected = Value::from(Image::new(2, 1, Channels::Three, inverted).unwrap());
    assert_eq!(run.outputs["inverted"], expected);
    // It may run live, on every frame of a stream, as it is quick.
    let clock = Arc::new(ManualClock::default());
    engine
        .plan(&crop_and_invert(json!(4_095)), Options::live(clock))
        .unwrap();
}

#[test]
fn a_recipe_giving_it_a_maximum_it_cant_take_is_refused_where_it_says() {
    let engine = engine(&registrar());
    let problems = (engine.plan(&crop_and_invert(json!(-1)), batch()))
        .err()
        .unwrap();
    let [problem] = problems.problems.as_slice() else {
        panic!("{problems}")
    };
    assert_eq!(problem.path, "/nodes/1/parameters/maximum");
    assert!(
        problem
            .message
            .contains("a maximum is a number above 0, not -1"),
        "{problem}"
    );
    // A maximum the frame's samples can't take is the run's to find.
    let mut plan = engine
        .plan(&crop_and_invert(json!(70_000)), batch())
        .unwrap();
    let e = plan.run(inputs(frame())).unwrap_err();
    assert!(
        e.to_string().contains("isn't a whole number up to 65535"),
        "{e}"
    );
}

#[test]
fn between_nodes_on_a_cuda_device_it_runs_on_the_cpu_and_gives_what_it_gives_there() {
    let gpu = cuda_or_skip!();
    let shrink_invert_and_grow = recipe(json!({
        "name": "shrink, invert and grow",
        "inputs": { "frame": { "kind": "image", "channels": 3, "sample": "u8" } },
        "nodes": [
            { "id": "small", "node": "tetera.resize", "parameters": { "width": 160, "height": 120 }, "inputs": { "image": "frame" } },
            { "id": "invert", "node": "samples.invert", "inputs": { "image": "small.image" } },
            { "id": "large", "node": "tetera.resize", "parameters": { "width": 320, "height": 240 }, "inputs": { "image": "invert.image" } }
        ],
        "outputs": { "inverted": "invert.image", "large": "large.image" }
    }));
    let samples = (0..640 * 480 * 3)
        .map(|i: u32| (i * 7 % 256) as u8)
        .collect();
    let frame = Value::from(Image::new(640, 480, Channels::Three, samples).unwrap());

    let engine = engine(&registrar()).with_gpu(Some(Arc::new(gpu)));
    let mut on_gpu = engine.plan(&shrink_invert_and_grow, batch()).unwrap();
    assert_eq!(
        on_gpu.placement(),
        [
            ("small", Where::Gpu),
            ("invert", Where::Cpu),
            ("large", Where::Gpu)
        ]
    );
    let mut on_cpu = (engine.plan(&shrink_invert_and_grow, batch().on_cpu())).unwrap();
    let gpu_run = on_gpu.run(inputs(frame.clone())).unwrap();
    let cpu_run = on_cpu.run(inputs(frame)).unwrap();
    assert_eq!(gpu_run.outputs, cpu_run.outputs, "bit for bit");
    // The frame up, the small image down to be inverted, and its inverse up again.
    let copies = gpu_run.report.copies;
    assert_eq!((copies.uploads, copies.downloads), (2, 2), "{copies:?}");
    let Value::Image(AnyImage::U8(large)) = &gpu_run.outputs["large"] else {
        panic!("{:?}", gpu_run.outputs["large"])
    };
    assert_eq!((large.width(), large.height()), (320, 240));
}
