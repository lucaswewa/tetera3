//! Values of every kind through a worker and back; parameters and errors; and a fixture's node
//! in a pipeline, beside the stock nodes, on a frame in shared memory.

use super::{ID, installed, load, provides, run};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use tetera_compute::Compute;
use tetera_core::frame::BayerPattern;
use tetera_core::{Cancel, ErrorKind, ManualClock};
use tetera_ext_api::{About, Registrar, extension, semver::Version};
use tetera_node_api::node::pointer_of;
use tetera_node_api::{
    AnyImage, Channels, Context, Image, Mask, Mosaic, Recipe, Sites, Table, Value,
};
use tetera_pipeline::{Engine, Options};

/// The kinds module's nodes, by ID.
const KINDS: [&str; 10] = [
    "fixture.add",
    "fixture.area",
    "fixture.both",
    "fixture.bright",
    "fixture.halve",
    "fixture.invert",
    "fixture.keys",
    "fixture.measure",
    "fixture.picky",
    "fixture.scale",
];

#[test]
fn a_modules_nodes_are_described_and_checked_against_its_manifest() {
    let (_, module) = load("kinds");
    assert_eq!(module.entry(), "kinds");
    let mut ids: Vec<&str> = module.nodes().map(|d| d.id.as_ref()).collect();
    ids.sort_unstable();
    assert_eq!(ids, KINDS);
    let invert = module.nodes().find(|d| d.id == "fixture.invert").unwrap();
    assert_eq!(invert.version, Version::new(1, 0, 0));
    assert!(invert.live);
    assert_eq!(invert.summary, "Inverts an image of bytes.");
    module.check(&provides(&KINDS)).unwrap();
    // One left out, one more, and something else besides: each said, in the library's words.
    let mut other = provides(&KINDS[1..]);
    other.nodes.push("fixture.subtract".to_owned());
    other.panels.push("fixture.panel".to_owned());
    let e = module.check(&other).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.message(),
        format!(
            "extension `{ID}`'s module `kinds` doesn't register what its manifest provides: \
             it registers nodes {KINDS:?}, and its manifest provides {:?}; it registers \
             panels [], and its manifest provides [\"fixture.panel\"]",
            [&KINDS[1..], &["fixture.subtract"]].concat()
        )
    );
    let registrar = installed(&module);
    assert_eq!(registrar.nodes().len(), KINDS.len());
    assert_eq!(registrar.extensions()[0].id, ID);
}

/// An image of `channels` of bytes, `width` × `height`, each sample its index, with rows
/// `stride` samples apart.
fn bytes(width: u32, height: u32, channels: Channels, stride: usize) -> Image<u8> {
    let count = stride * height as usize;
    let samples = (0..count).map(|i| (i % 251) as u8).collect();
    Image::with_stride(width, height, channels, stride, samples).unwrap()
}

#[test]
fn every_kind_of_value_goes_to_a_worker_and_back() {
    let (_, module) = load("kinds");
    let registrar = installed(&module);
    // An image of bytes, with padding at the end of each row, which isn't sent.
    let image = bytes(5, 3, Channels::Three, 17);
    let given = Value::from(image.clone());
    let [Value::Image(AnyImage::U8(inverted))] =
        &run(&registrar, "fixture.invert", json!({}), &[given]).unwrap()[..]
    else {
        panic!("not one image of bytes");
    };
    assert_eq!((inverted.width(), inverted.height()), (5, 3));
    assert_eq!(inverted.channels(), Channels::Three);
    for y in 0..3 {
        let expected: Vec<u8> = image.row(y).iter().map(|s| 255 - s).collect();
        assert_eq!(inverted.row(y), &expected[..], "row {y}");
    }
    // Floats, scaled by a parameter, and by its default.
    let floats = Image::new(2, 2, Channels::One, vec![0.5_f32, -1.0, 3.25, f32::MAX]).unwrap();
    let scaled = run(
        &registrar,
        "fixture.scale",
        json!({ "by": -4 }),
        &[floats.clone().into()],
    );
    let expected = Image::new(
        2,
        2,
        Channels::One,
        vec![-2.0_f32, 4.0, -13.0, f32::NEG_INFINITY],
    );
    assert_eq!(scaled.unwrap(), [Value::from(expected.unwrap())]);
    let doubled = run(&registrar, "fixture.scale", json!({}), &[floats.into()]).unwrap();
    let expected = Image::new(2, 2, Channels::One, vec![1.0_f32, -2.0, 6.5, f32::INFINITY]);
    assert_eq!(doubled, [Value::from(expected.unwrap())]);
    // A raw mosaic of words, its pattern and significant bits kept.
    let sites = Image::new(
        4,
        2,
        Channels::One,
        vec![0_u16, 1, 2, 3, 4000, 4001, 4094, 4095],
    );
    let mosaic = Mosaic::new(BayerPattern::Gbrg, 12, sites.unwrap()).unwrap();
    let [Value::Raw(halved)] =
        &run(&registrar, "fixture.halve", json!({}), &[mosaic.into()]).unwrap()[..]
    else {
        panic!("not one mosaic");
    };
    assert_eq!(halved.pattern(), BayerPattern::Gbrg);
    assert_eq!(halved.significant_bits(), 11);
    let Sites::U16(halved) = halved.sites() else {
        panic!("not words")
    };
    assert_eq!(halved.samples(), [0, 0, 1, 1, 2000, 2000, 2047, 2047]);
    // A grey image of words to a mask, and the mask to a scalar.
    let words = Image::new(3, 1, Channels::One, vec![999_u16, 1000, 1001]).unwrap();
    let marked = run(&registrar, "fixture.bright", json!({}), &[words.into()]).unwrap();
    let mask = Mask::new(Image::new(3, 1, Channels::One, vec![0_u8, 0, 255]).unwrap()).unwrap();
    assert_eq!(marked, [Value::Mask(mask.clone())]);
    let area = run(&registrar, "fixture.area", json!({}), &[mask.into()]).unwrap();
    assert_eq!(area, [Value::Scalar(1.0)]);
    // Scalars, NaN and the infinities among them, which JSON hasn't.
    for (a, b, sum) in [
        (1.5, 2.25, 3.75),
        (f64::INFINITY, 1.0, f64::INFINITY),
        (f64::NEG_INFINITY, -1.0, f64::NEG_INFINITY),
        (0.1, 0.2, 0.1 + 0.2),
    ] {
        let added = run(&registrar, "fixture.add", json!({}), &[a.into(), b.into()]).unwrap();
        assert_eq!(added, [Value::Scalar(sum)], "{a} + {b}");
    }
    let nan = run(
        &registrar,
        "fixture.add",
        json!({}),
        &[f64::NAN.into(), 1.0.into()],
    );
    assert!(matches!(&nan.unwrap()[..], [Value::Scalar(x)] if x.is_nan()));
    // A table in, and two outputs out: a table and a scalar.
    let table: Table = serde_json::from_value(json!({ "b": [1, 2], "a": { "c": null } })).unwrap();
    let keyed = run(
        &registrar,
        "fixture.keys",
        json!({}),
        &[Value::Table(table)],
    )
    .unwrap();
    let keys: Table = serde_json::from_value(json!({ "keys": ["a", "b"] })).unwrap();
    assert_eq!(keyed, [Value::Table(keys), Value::Scalar(2.0)]);
    let image = Image::new(2, 1, Channels::Four, vec![1_u8, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    let measured = run(
        &registrar,
        "fixture.measure",
        json!({}),
        &[image.clone().into()],
    );
    let table: Table = serde_json::from_value(json!({
        "width": 2, "height": 1, "channels": 4, "least": 1.0, "most": 8.0
    }))
    .unwrap();
    assert_eq!(measured.unwrap(), [Value::Table(table), Value::Scalar(4.5)]);
    // Two images out of one run, each in memory of its own.
    let both = run(
        &registrar,
        "fixture.both",
        json!({}),
        &[image.clone().into()],
    )
    .unwrap();
    let inverted = Image::new(
        2,
        1,
        Channels::Four,
        vec![254_u8, 253, 252, 251, 250, 249, 248, 247],
    );
    assert_eq!(both, [Value::from(image), Value::from(inverted.unwrap())]);
}

#[test]
fn parameters_are_checked_before_the_worker_is_asked_and_its_refusal_is_placed() {
    let (_, module) = load("kinds");
    let registrar = installed(&module);
    let node = registrar.nodes().find("fixture.scale", None).unwrap();
    // The schema's: before the worker is asked anything.
    for (parameters, at) in [
        (json!({ "by": "two" }), "/by"),
        (json!({ "by": 101 }), "/by"),
        (json!({ "times": 2 }), "/times"),
    ] {
        let e = node.prepare(&parameters).err().expect("refused");
        assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
        assert_eq!(pointer_of(&e).unwrap_or(""), at, "{parameters}: {e}");
    }
    // The node's own: its words, and where.
    let e = run(
        &registrar,
        "fixture.picky",
        json!({ "level": 13 }),
        &[2.0.into()],
    )
    .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(e.message(), "13 is unlucky");
    assert_eq!(pointer_of(&e), Some("/level"));
    let tripled = run(
        &registrar,
        "fixture.picky",
        json!({ "level": 3 }),
        &[2.0.into()],
    );
    assert_eq!(tripled.unwrap(), [Value::Scalar(6.0)]);
}

#[test]
fn a_step_cancelled_before_it_runs_is_never_sent_to_its_worker() {
    let (_, module) = load("behaviour");
    let registrar = installed(&module);
    let worker = module.worker();
    let node = registrar.nodes().find("fixture.crash", None).unwrap();
    let mut step = node.prepare(&json!({})).unwrap();
    let cancel = Cancel::new();
    cancel.cancel();
    let context = Context::cpu().with_cancel(&cancel);
    let e = step.run(&context, &[&Value::Scalar(0.0)]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Cancelled);
    assert_eq!(e.message(), "`fixture.crash` was cancelled before it ran");
    // Sent, it would have ended its worker.
    assert_eq!(module.worker(), worker);
}

#[test]
fn a_nodes_error_keeps_its_kind_and_words_and_its_worker_goes_on() {
    let (_, module) = load("behaviour");
    let registrar = installed(&module);
    let pid = module.worker().unwrap();
    for (parameters, kind, words) in [
        (json!({}), ErrorKind::Busy, "every camera is in use"),
        (
            json!({ "kind": "hardware", "words": "the lamp is out" }),
            ErrorKind::Hardware,
            "the lamp is out",
        ),
        (
            json!({ "kind": "timeout", "words": "no frame came" }),
            ErrorKind::Timeout,
            "no frame came",
        ),
    ] {
        let e = run(&registrar, "fixture.fail", parameters, &[1.0.into()]).unwrap_err();
        assert_eq!((e.kind(), e.message()), (kind, words));
    }
    let e = run(&registrar, "fixture.oops", json!({}), &[1.0.into()]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(e.message(), "ZeroDivisionError: float division by zero");
    // What it prints goes to the log, never into the channel.
    let noisy = run(&registrar, "fixture.noisy", json!({}), &[1.0.into()]).unwrap();
    assert_eq!(noisy, [Value::Scalar(2.0)]);
    assert_eq!(module.worker(), Some(pid));
}

#[test]
fn frames_of_every_size_go_through_the_workers_ring_one_after_another() {
    let (_, module) = load("behaviour");
    let registrar = installed(&module);
    // Larger each time, past the ring's 8 regions, so that the ring gives up its smallest,
    // and the worker is told to let it go; then smaller again.
    for (side, value) in [
        (1, 1),
        (3, 2),
        (40, 3),
        (64, 4),
        (65, 5),
        (200, 6),
        (512, 7),
        (700, 8),
    ]
    .into_iter()
    .chain([(1024, 9), (1500, 10), (2, 11), (1500, 12), (1, 13)])
    {
        let parameters = json!({ "width": side, "height": side + 1, "value": value });
        let made = run(&registrar, "fixture.grey", parameters, &[0.0.into()]).unwrap();
        let [Value::Image(AnyImage::U8(grey))] = &made[..] else {
            panic!("not an image of bytes");
        };
        assert_eq!((grey.width(), grey.height()), (side, side + 1));
        assert!(grey.samples().iter().all(|&s| s == value), "{side}");
    }
}

#[test]
fn the_worker_lets_go_of_each_mapping_its_ring_gives_up() {
    let (_, module) = load("behaviour");
    let registrar = installed(&module);
    let grey = |side: u32| {
        let parameters = json!({ "width": side, "height": side });
        run(&registrar, "fixture.grey", parameters, &[0.0.into()]).unwrap();
    };
    // Eight frames, each larger than the last: the ring's eight regions, each kept, and each
    // kept by the worker too.
    for side in [1, 80, 120, 160, 240, 320, 480, 640] {
        grey(side);
    }
    // The smallest used again, then a frame larger than all: the ring gives up the smallest,
    // the one used last but one, for a larger, and tells the worker to let it go. The worker,
    // which keeps at most eight, lets go of the one it used longest ago as it maps the new one,
    // and then of the one the ring gave up: seven are left. Without the ring's word, eight.
    grey(1);
    grey(800);
    let views = run(&registrar, "fixture.views", json!({}), &[0.0.into()]).unwrap();
    assert_eq!(views, [Value::Scalar(7.0)]);
}

#[test]
fn a_python_fixtures_node_runs_in_a_pipeline_on_a_frame_in_shared_memory() {
    let (_, module) = load("kinds");
    let mut registrar = Registrar::new();
    let stock = About::new(
        "tetera.pipeline",
        "The pipeline's glue",
        Version::new(0, 1, 0),
    );
    (registrar.install(&extension::from_fn(stock, tetera_pipeline::register))).unwrap();
    module.check(&provides(&KINDS)).unwrap();
    registrar.install(&module).unwrap();
    let compute = Arc::new(Compute::cpu_only().expect("the CPU computes"));
    let engine = Engine::new(registrar.nodes().clone(), compute);
    // The stock crop, the fixture's inversion in its worker, then the stock statistics.
    let recipe = json!({
        "name": "a Python node beside the stock nodes",
        "inputs": { "frame": { "kind": "image", "channels": 3, "sample": "u8" } },
        "nodes": [
            { "id": "crop", "node": "tetera.crop", "inputs": { "image": "frame" },
              "parameters": { "x": 1, "y": 1, "width": 3, "height": 2 } },
            { "id": "invert", "node": "fixture.invert", "inputs": { "image": "crop.image" } },
            { "id": "stats", "node": "tetera.statistics", "inputs": { "image": "invert.image" } }
        ],
        "outputs": { "inverted": "invert.image", "stats": "stats.table" }
    });
    let recipe = Recipe::from_json(&recipe.to_string()).expect("a recipe");
    let clock = Arc::new(ManualClock::default());
    let mut plan = engine.plan(&recipe, Options::batch(clock)).unwrap();
    // A frame of 5 × 4 pixels of 3 bytes, each pixel's samples its column, its row and 7.
    let samples = (0..4_u8)
        .flat_map(|y| (0..5_u8).flat_map(move |x| [x, y, 7]))
        .collect();
    let frame = Image::new(5, 4, Channels::Three, samples).unwrap();
    for _ in 0..3 {
        let run = plan
            .run(BTreeMap::from([("frame".to_owned(), frame.clone().into())]))
            .unwrap();
        let expected: Vec<u8> = (1..3_u8)
            .flat_map(|y| (1..4_u8).flat_map(move |x| [255 - x, 255 - y, 248]))
            .collect();
        let inverted = Image::new(3, 2, Channels::Three, expected).unwrap();
        assert_eq!(run.outputs["inverted"], Value::from(inverted));
        let Value::Table(stats) = &run.outputs["stats"] else {
            panic!("no table");
        };
        assert_eq!(stats["pixels"], json!(6));
        assert_eq!(stats["mean"], json!([253.0, 253.5, 248.0]));
        assert_eq!(stats["min"], json!([252.0, 253.0, 248.0]));
    }
}
