//! Running a plan: values kept on the GPU between nodes that run there, copied across once,
//! and freed after their last reader; held inputs and the nodes they alone feed; budgets;
//! each node timed; a node that breaks its contract, or panics, caught; batches; and
//! cancellation.

mod common;

use common::*;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tetera_compute::VramBudgets;
use tetera_ext_api::core::{Cancel, ErrorKind, ManualClock};
use tetera_node_api::{Channels, Image, Recipe, Value};
use tetera_pipeline::{Copies, Options, Where};

const MS: Duration = Duration::from_millis(1);

/// A frame inverted twice on the GPU, measured on the CPU, and given back.
fn twice_and_measure() -> Recipe {
    recipe(json!({
        "name": "twice",
        "inputs": { "frame": { "kind": "image", "channels": 1, "sample": "u8" } },
        "nodes": [
            { "id": "i", "node": "toy.invert", "inputs": { "image": "frame" } },
            { "id": "j", "node": "toy.invert", "inputs": { "image": "i.image" } },
            { "id": "m", "node": "toy.mean", "inputs": { "image": "j.image" } }
        ],
        "outputs": { "image": "j.image", "mean": "m.mean" }
    }))
}

#[test]
fn values_stay_on_the_gpu_between_nodes_that_run_there() {
    let gpu = FakeGpu::new();
    let engine = engine(toys().0, as_gpu(&gpu));
    let mut plan = engine.plan(&twice_and_measure(), batch()).unwrap();
    assert_eq!(
        plan.placement(),
        [("i", Where::Gpu), ("j", Where::Gpu), ("m", Where::Cpu)]
    );
    let frame = grey(3, 2, vec![0, 10, 20, 30, 40, 50]);
    let run = plan.run(inputs([("frame", frame.clone())])).unwrap();
    assert_eq!(run.outputs["image"], frame);
    assert_eq!(run.outputs["mean"], Value::Scalar(25.0));
    // Up once for `i`; down once, for `m`, and the output is that copy: 6 bytes each way.
    let copies = Copies {
        uploads: 1,
        downloads: 1,
        bytes: 12,
    };
    assert_eq!(run.report.copies, copies);
    assert_eq!(gpu.copies(), (1, 1));
    assert_eq!(gpu.live(), 0, "nothing is left on the GPU");
    let ran: Vec<(&str, Where)> = (run.report.ran.iter())
        .map(|n| (n.id.as_str(), n.on))
        .collect();
    assert_eq!(ran, plan.placement());
    assert!(run.report.kept.is_empty());
}

#[test]
fn a_node_on_the_host_between_nodes_on_the_gpu_takes_its_input_down_and_its_output_up() {
    let gpu = FakeGpu::new();
    let engine = engine(toys().0, as_gpu(&gpu));
    let between = recipe(json!({
        "name": "between",
        "inputs": { "frame": { "kind": "image", "channels": 1, "sample": "u8" } },
        "nodes": [
            { "id": "i", "node": "toy.invert", "inputs": { "image": "frame" } },
            {
                "id": "c",
                "node": "tetera.crop",
                "parameters": { "x": 1, "y": 0, "width": 2, "height": 2 },
                "inputs": { "image": "i.image" }
            },
            { "id": "j", "node": "toy.invert", "inputs": { "image": "c.image" } }
        ],
        "outputs": { "image": "j.image" }
    }));
    let mut plan = engine.plan(&between, batch()).unwrap();
    assert_eq!(
        plan.placement(),
        [("i", Where::Gpu), ("c", Where::Cpu), ("j", Where::Gpu)]
    );
    let frame = grey(3, 2, vec![0, 10, 20, 30, 40, 50]);
    let run = plan.run(inputs([("frame", frame)])).unwrap();
    assert_eq!(run.outputs["image"], grey(2, 2, vec![10, 20, 40, 50]));
    // The frame up for `i`, its image down for `c`, `c`'s up for `j`, and `j`'s down.
    let copies = Copies {
        uploads: 2,
        downloads: 2,
        bytes: 6 + 6 + 4 + 4,
    };
    assert_eq!(run.report.copies, copies);
    assert_eq!(gpu.live(), 0, "nothing is left on the GPU");
}

#[test]
fn a_recipe_gives_the_same_result_on_the_cpu_and_the_gpu() {
    let gpu = FakeGpu::new();
    let engine = engine(toys().0, as_gpu(&gpu));
    let blend = recipe(json!({
        "name": "blend",
        "inputs": { "frame": { "kind": "image", "channels": 3, "sample": "u8" } },
        "nodes": [
            { "id": "i", "node": "toy.invert", "inputs": { "image": "frame" } },
            { "id": "b", "node": "toy.blend", "inputs": { "a": "frame", "b": "i.image" } },
            { "id": "p", "node": "toy.pass", "inputs": { "image": "b.image" } },
            { "id": "s", "node": "tetera.statistics", "inputs": { "image": "p.image" } }
        ],
        "outputs": { "blended": "p.image", "inverted": "i.image", "statistics": "s.table" }
    }));
    let samples: Vec<u8> = (0..4 * 3 * 3).map(|i| (i * 37 % 256) as u8).collect();
    let frame: Value = Image::new(4, 3, Channels::Three, samples).unwrap().into();
    let mut on_gpu = engine.plan(&blend, batch()).unwrap();
    let mut on_cpu = engine.plan(&blend, batch().on_cpu()).unwrap();
    let gpu_run = on_gpu.run(inputs([("frame", frame.clone())])).unwrap();
    let cpu_run = on_cpu.run(inputs([("frame", frame)])).unwrap();
    assert_eq!(gpu_run.outputs, cpu_run.outputs);
    assert_eq!(cpu_run.report.copies, Copies::default());
    assert_eq!(
        (
            gpu_run.report.copies.uploads,
            gpu_run.report.copies.downloads
        ),
        (1, 2),
        "the frame up once; `inverted` and `p`'s image down, once each"
    );
    assert_eq!(gpu.live(), 0);
}

#[test]
fn held_inputs_go_up_once_and_the_nodes_they_alone_feed_run_once() {
    let gpu = FakeGpu::new();
    let (nodes, log) = toys();
    let engine = engine(nodes, as_gpu(&gpu));
    let flat_field = recipe(json!({
        "name": "flat field",
        "inputs": {
            "flat": { "kind": "image", "channels": 1, "sample": "u8" },
            "frame": { "kind": "image", "channels": 1, "sample": "u8" }
        },
        "nodes": [
            { "id": "f", "node": "toy.invert", "inputs": { "image": "flat" } },
            { "id": "b", "node": "toy.blend", "inputs": { "a": "frame", "b": "f.image" } }
        ],
        "outputs": { "image": "b.image" }
    }));
    let mut plan = engine.plan(&flat_field, batch()).unwrap();
    plan.hold("flat", grey(2, 1, vec![255, 155])).unwrap();
    let frame = || inputs([("frame", grey(2, 1, vec![10, 100]))]);
    let ids = |run: &tetera_pipeline::Run| -> (Vec<String>, Vec<String>) {
        let ran = run.report.ran.iter().map(|n| n.id.clone()).collect();
        (ran, run.report.kept.clone())
    };

    let first = plan.run(frame()).unwrap();
    assert_eq!(first.outputs["image"], grey(2, 1, vec![5, 100]));
    assert_eq!(ids(&first), (vec!["f".into(), "b".into()], vec![]));
    assert_eq!(
        (first.report.copies.uploads, first.report.copies.downloads),
        (2, 1)
    );
    let second = plan.run(frame()).unwrap();
    assert_eq!(second.outputs, first.outputs);
    assert_eq!(ids(&second), (vec!["b".into()], vec!["f".into()]));
    assert_eq!(
        (second.report.copies.uploads, second.report.copies.downloads),
        (1, 1),
        "the frame alone goes up"
    );
    assert_eq!(gpu.live(), 2, "the flat and its inverse stay on the GPU");
    plan.release("flat").unwrap();
    assert_eq!(gpu.live(), 0, "let go, they are freed");
    assert!(plan.run(frame()).is_err());
    plan.hold("flat", grey(2, 1, vec![55, 255])).unwrap();
    let third = plan.run(frame()).unwrap();
    assert_eq!(third.outputs["image"], grey(2, 1, vec![105, 50]));
    assert_eq!(
        ids(&third).0,
        ["f", "b"],
        "held again, its readers run again"
    );

    // A node that keeps state runs every time, though held inputs alone feed it.
    let counted = recipe(json!({
        "name": "counted",
        "inputs": { "a": { "kind": "scalar" }, "b": { "kind": "scalar" } },
        "nodes": [
            { "id": "s", "node": "toy.add", "inputs": { "a": "a", "b": "b" } },
            { "id": "c", "node": "toy.count", "inputs": { "tick": "s.sum" } }
        ],
        "outputs": { "sum": "s.sum", "runs": "c.runs" }
    }));
    let mut plan = engine.plan(&counted, batch()).unwrap();
    plan.hold("a", Value::Scalar(1.0)).unwrap();
    plan.hold("b", Value::Scalar(2.0)).unwrap();
    for runs in 1..=3 {
        let run = plan.run(inputs([])).unwrap();
        assert_eq!(run.outputs["runs"], Value::Scalar(f64::from(runs)));
        assert_eq!(run.outputs["sum"], Value::Scalar(3.0));
    }
    assert_eq!(*log.lock().unwrap(), [3.0], "`s` ran once");
    plan.hold("a", Value::Scalar(5.0)).unwrap();
    assert_eq!(
        plan.run(inputs([])).unwrap().outputs["sum"],
        Value::Scalar(7.0)
    );
    assert_eq!(*log.lock().unwrap(), [3.0, 7.0]);
}

#[test]
fn each_value_is_freed_after_its_last_reader() {
    let gpu = FakeGpu::new();
    let engine = engine(toys().0, as_gpu(&gpu));
    let chain = recipe(json!({
        "name": "chain",
        "inputs": { "frame": { "kind": "image", "channels": 1, "sample": "u8" } },
        "nodes": [
            { "id": "i", "node": "toy.invert", "inputs": { "image": "frame" } },
            { "id": "j", "node": "toy.invert", "inputs": { "image": "i.image" } },
            { "id": "k", "node": "toy.invert", "inputs": { "image": "j.image" } },
            { "id": "c", "node": "toy.census", "inputs": { "image": "k.image" } }
        ],
        "outputs": { "buffers": "c.buffers" }
    }));
    let mut plan = engine.plan(&chain, batch()).unwrap();
    let run = plan.run(inputs([("frame", grey(1, 1, vec![9]))])).unwrap();
    // When `c` runs, `k`'s image alone is on the GPU: the frame's copy, `i`'s and `j`'s
    // were each freed after their last reader.
    assert_eq!(run.outputs["buffers"], Value::Scalar(1.0));
    assert_eq!(gpu.live(), 0);
}

#[test]
fn a_budget_grants_what_a_plan_keeps_on_the_gpu_and_a_run_past_it_fails_as_busy() {
    let gpu = FakeGpu::new();
    let engine = engine(toys().0, as_gpu(&gpu));
    let budgets = VramBudgets::new(1 << 20);
    let budget = Arc::new(budgets.reserve("test", 1000).unwrap());
    let flat_field = recipe(json!({
        "name": "flat field",
        "inputs": {
            "flat": { "kind": "image", "channels": 1, "sample": "u8" },
            "frame": { "kind": "image", "channels": 1, "sample": "u8" }
        },
        "nodes": [
            { "id": "p", "node": "toy.pass", "inputs": { "image": "flat" } },
            { "id": "b", "node": "toy.blend", "inputs": { "a": "frame", "b": "p.image" } }
        ],
        "outputs": { "image": "b.image" }
    }));
    let mut plan = engine
        .plan(&flat_field, batch().within(budget.clone()))
        .unwrap();
    plan.hold("flat", grey(10, 10, vec![200; 100])).unwrap();
    assert_eq!(
        budget.used(),
        0,
        "a held input goes up when a node needs it there"
    );
    let frame =
        |side: u32| inputs([("frame", grey(side, side, vec![100; (side * side) as usize]))]);
    plan.run(frame(10)).unwrap();
    // The flat is kept up, and `p`'s image is the same buffer, so it takes no more; the
    // frame's copy and `b`'s image were let go.
    assert_eq!(budget.used(), 100);
    // A frame bigger than what is left, 900 bytes, fails as busy, before it is copied.
    let uploads = gpu.copies().0;
    let e = plan.run(frame(31)).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Busy);
    assert!(
        e.to_string()
            .starts_with("node `b` (toy.blend), input `a`: test's VRAM budget"),
        "{e}"
    );
    assert_eq!(gpu.copies().0, uploads);
    assert_eq!(budget.used(), 100);
    plan.release("flat").unwrap();
    assert_eq!(budget.used(), 0);
}

#[test]
fn each_node_is_timed_by_the_plans_clock() {
    let clock = ManualClock::default();
    let gpu = FakeGpu::timed(clock.clone(), 2 * MS);
    let (mut nodes, _) = toys();
    nodes.push(slow(clock.clone()));
    let engine = engine(nodes, as_gpu(&gpu));
    let timed = recipe(json!({
        "name": "timed",
        "inputs": {
            "x": { "kind": "scalar" },
            "frame": { "kind": "image", "channels": 1, "sample": "u8" }
        },
        "nodes": [
            { "id": "s", "node": "toy.slow", "parameters": { "ms": 5 }, "inputs": { "x": "x" } },
            { "id": "i", "node": "toy.invert", "inputs": { "image": "frame" } },
            { "id": "m", "node": "toy.mean", "inputs": { "image": "i.image" } },
            { "id": "j", "node": "toy.invert", "inputs": { "image": "i.image" } }
        ],
        "outputs": { "x": "s.x", "mean": "m.mean", "image": "j.image" }
    }));
    let mut plan = engine
        .plan(&timed, Options::batch(Arc::new(clock.clone())))
        .unwrap();
    let given = inputs([("x", Value::Scalar(1.0)), ("frame", grey(1, 1, vec![1]))]);
    let report = plan.run(given).unwrap().report;
    let times: Vec<(&str, Where, Duration, Duration)> = (report.ran.iter())
        .map(|n| (n.id.as_str(), n.on, n.copying, n.running))
        .collect();
    assert_eq!(
        times,
        [
            ("s", Where::Cpu, Duration::ZERO, 5 * MS),
            ("i", Where::Gpu, 2 * MS, Duration::ZERO),
            ("m", Where::Cpu, 2 * MS, Duration::ZERO),
            ("j", Where::Gpu, Duration::ZERO, Duration::ZERO),
        ]
    );
    assert_eq!(report.outputs, 2 * MS, "`j`'s image comes down");
    assert_eq!(report.total, 11 * MS);
}

#[test]
fn a_node_that_breaks_its_contract_fails_the_run_and_names_itself() {
    let gpu = FakeGpu::new();
    let (mut nodes, _) = toys();
    nodes.push(stray(FakeGpu::named("fake:1")));
    let engine = engine(nodes, as_gpu(&gpu));
    let image = json!({ "kind": "image", "channels": 1, "sample": "u8" });
    let scalar = json!({ "kind": "scalar" });
    // Each node, the type of its input and the names of its ports, where it runs, and
    // what the run says.
    let cases = [
        (
            "toy.liar",
            &scalar,
            ("x", "out"),
            Where::Cpu,
            "node `n` (toy.liar): its output `out` is a scalar, but it gave a table",
        ),
        (
            "toy.two",
            &scalar,
            ("x", "out"),
            Where::Cpu,
            "node `n` (toy.two) gave 2 outputs, not 1",
        ),
        (
            "toy.astray",
            &image,
            ("image", "image"),
            Where::Gpu,
            "node `n` (toy.astray) ran on `fake:0`, and gave its output `image` on the host",
        ),
        (
            "toy.stray",
            &image,
            ("image", "image"),
            Where::Cpu,
            "node `n` (toy.stray) ran on the CPU, and gave its output `image` on `fake:1`",
        ),
        (
            "toy.stray",
            &image,
            ("image", "image"),
            Where::Gpu,
            "node `n` (toy.stray) ran on `fake:0`, and gave its output `image` on `fake:1`",
        ),
        (
            "toy.panic",
            &scalar,
            ("x", "x"),
            Where::Cpu,
            "node `n` (toy.panic): it panicked: boom",
        ),
    ];
    for (node, ty, (input, output), on, said) in cases {
        let r = recipe(json!({
            "name": "r",
            "inputs": { "in": ty },
            "nodes": [{ "id": "n", "node": node, "inputs": { input: "in" } }],
            "outputs": { "out": format!("n.{output}") }
        }));
        let options = match on {
            Where::Gpu => batch(),
            Where::Cpu => batch().on_cpu(),
        };
        let mut plan = engine.plan(&r, options).unwrap();
        assert_eq!(plan.placement(), [("n", on)]);
        let value = if *ty == image {
            grey(1, 1, vec![1])
        } else {
            Value::Scalar(1.0)
        };
        let e = plan.run(inputs([("in", value)])).unwrap_err();
        assert_eq!(
            (e.kind(), e.to_string().as_str()),
            (ErrorKind::Internal, said)
        );
    }
}

#[test]
fn a_node_that_fails_fails_the_run_and_the_plan_runs_again() {
    let engine = engine(toys().0, None);
    let sum = recipe(json!({
        "name": "sum",
        "inputs": { "a": { "kind": "scalar" }, "b": { "kind": "scalar" } },
        "nodes": [{ "id": "s", "node": "toy.add", "inputs": { "a": "a", "b": "b" } }],
        "outputs": { "sum": "s.sum" }
    }));
    let mut plan = engine.plan(&sum, batch()).unwrap();
    let given = |a: f64, b: f64| inputs([("a", Value::Scalar(a)), ("b", Value::Scalar(b))]);
    let e = plan.run(given(-5.0, 1.0)).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(e.to_string(), "node `s` (toy.add): a sum under zero: -4");
    assert_eq!(
        plan.run(given(5.0, 1.0)).unwrap().outputs["sum"],
        Value::Scalar(6.0)
    );
}

#[test]
fn a_batch_runs_each_item_in_order_and_names_the_one_that_fails() {
    let engine = engine(toys().0, None);
    let counted = recipe(json!({
        "name": "counted",
        "inputs": { "a": { "kind": "scalar" }, "b": { "kind": "scalar" } },
        "nodes": [
            { "id": "s", "node": "toy.add", "inputs": { "a": "a", "b": "b" } },
            { "id": "c", "node": "toy.count", "inputs": { "tick": "s.sum" } }
        ],
        "outputs": { "sum": "s.sum", "runs": "c.runs" }
    }));
    let mut plan = engine.plan(&counted, batch()).unwrap();
    let item = |a: f64, b: f64| inputs([("a", Value::Scalar(a)), ("b", Value::Scalar(b))]);
    let runs = plan
        .run_batch([item(1.0, 2.0), item(3.0, 4.0)], None)
        .unwrap();
    let got: Vec<(&Value, &Value)> = runs
        .iter()
        .map(|r| (&r.outputs["sum"], &r.outputs["runs"]))
        .collect();
    assert_eq!(
        got,
        [
            (&Value::Scalar(3.0), &Value::Scalar(1.0)),
            (&Value::Scalar(7.0), &Value::Scalar(2.0))
        ]
    );
    let items = [item(1.0, 1.0), item(-10.0, 1.0), item(5.0, 6.0)];
    let e = plan.run_batch(items, None).unwrap_err();
    assert_eq!(
        e.to_string(),
        "item 2 of the batch: node `s` (toy.add): a sum under zero: -9"
    );
    // The count carried on from item to item, and from batch to batch.
    let runs = plan.run_batch([item(0.0, 0.0)], None).unwrap();
    assert_eq!(runs[0].outputs["runs"], Value::Scalar(4.0));
    let cancel = Cancel::new();
    cancel.cancel();
    let e = plan.run_batch([item(0.0, 0.0)], Some(&cancel)).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Cancelled);
    assert!(plan.run_batch([], None).unwrap().is_empty());
}

#[test]
fn a_cancelled_run_stops_before_its_next_node_and_its_steps_see_it() {
    let cancel = Cancel::new();
    let (mut nodes, log) = toys();
    nodes.push(cancels(cancel.clone()));
    let engine = engine(nodes, None);
    let r = recipe(json!({
        "name": "r",
        "inputs": { "x": { "kind": "scalar" } },
        "nodes": [
            { "id": "c", "node": "toy.cancel", "inputs": { "x": "x" } },
            { "id": "s", "node": "toy.add", "inputs": { "a": "c.x", "b": "c.seen" } }
        ],
        "outputs": { "sum": "s.sum" }
    }));
    let mut plan = engine.plan(&r, batch()).unwrap();
    let x = || inputs([("x", Value::Scalar(1.0))]);
    let e = plan.run_cancellable(x(), &cancel).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Cancelled);
    assert_eq!(
        e.to_string(),
        "recipe `r` was cancelled before node `s` (toy.add)"
    );
    assert!(log.lock().unwrap().is_empty(), "`s` never ran");
    // Without the token, `c`'s step sees nothing cancelled, and the run goes on.
    let run = plan.run(x()).unwrap();
    assert_eq!(run.outputs["sum"], Value::Scalar(1.0));
    // With it, already cancelled, nothing runs.
    let e = plan.run_cancellable(x(), &cancel).unwrap_err();
    assert_eq!(
        e.to_string(),
        "recipe `r` was cancelled before node `c` (toy.cancel)"
    );
}
