//! Live runs: on the newest input, an older one that waits dropped and counted, each run
//! delivered with what it dropped and each node's time; stopped, failed and refused.
//!
//! The gate node holds each run until the test sends it a token, so the test decides when
//! each run ends; every wait is for a condition, with a safety net that fails a broken
//! test rather than hanging it.

mod common;

use common::*;
use serde_json::json;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use tetera_ext_api::core::{ErrorKind, ManualClock};
use tetera_node_api::{Recipe, Value};
use tetera_pipeline::{Delivery, Engine, Live, LiveStats, Options, Plan};

/// Long enough that only a broken test waits it out.
const SAFETY: Duration = Duration::from_secs(30);

/// A frame plus a held offset, through the gate.
fn gated() -> Recipe {
    recipe(json!({
        "name": "gated",
        "inputs": { "frame": { "kind": "scalar" }, "offset": { "kind": "scalar" } },
        "nodes": [{ "id": "g", "node": "toy.gate", "inputs": { "frame": "frame", "offset": "offset" } }],
        "outputs": { "out": "g.out" }
    }))
}

/// A test's side of a gated live run.
struct Gate {
    tokens: mpsc::Sender<()>,
    started: mpsc::Receiver<f64>,
    delivered: mpsc::Receiver<Delivery>,
}

impl Gate {
    /// The frame the gate took next.
    fn started(&self) -> f64 {
        self.started.recv_timeout(SAFETY).expect("a run starts")
    }

    /// Lets the run under way finish, and gives what it delivered.
    fn open(&self) -> Delivery {
        self.tokens.send(()).unwrap();
        self.delivered
            .recv_timeout(SAFETY)
            .expect("a run is delivered")
    }
}

/// An engine with the gate, and the gate's controls.
fn gate_engine() -> (Engine, mpsc::Sender<()>, mpsc::Receiver<f64>) {
    let (tokens, waiting) = mpsc::channel();
    let (started, starts) = mpsc::channel();
    let (mut nodes, _) = toys();
    nodes.push(gate(Arc::new(Mutex::new(waiting)), started));
    (engine(nodes, None), tokens, starts)
}

/// `plan` started live on `frame`, each run delivered to the test.
fn start(plan: Plan) -> (Live, mpsc::Receiver<Delivery>) {
    let (deliver, delivered) = mpsc::channel();
    let live = Live::start(plan, "frame", move |d| {
        let _ = deliver.send(d);
    });
    (live.unwrap(), delivered)
}

/// The gated recipe running live, its offset held at 0.5.
fn running() -> (Live, Gate) {
    let (engine, tokens, started) = gate_engine();
    let mut plan = engine.plan(&gated(), live()).unwrap();
    plan.hold("offset", Value::Scalar(0.5)).unwrap();
    let (live, delivered) = start(plan);
    (
        live,
        Gate {
            tokens,
            started,
            delivered,
        },
    )
}

fn out(delivery: &Delivery) -> &Value {
    &delivery
        .result
        .as_ref()
        .expect("a run that succeeded")
        .outputs["out"]
}

#[test]
fn a_live_run_under_load_drops_inputs_and_counts_them() {
    let (live, gate) = running();
    assert!(!live.offer(Value::Scalar(1.0)).unwrap(), "nothing waited");
    assert_eq!(gate.started(), 1.0);
    // While 1 runs, 2 to 100 are offered: each takes the place of the one before.
    assert!(!live.offer(Value::Scalar(2.0)).unwrap());
    for frame in 3..=100 {
        assert!(
            live.offer(Value::Scalar(f64::from(frame))).unwrap(),
            "{frame}"
        );
    }
    assert_eq!(
        live.stats(),
        LiveStats {
            offered: 100,
            dropped: 98,
            ..LiveStats::default()
        }
    );
    assert!(!live.is_idle());
    let first = gate.open();
    assert_eq!(
        (first.input, first.dropped, out(&first)),
        (1, 0, &Value::Scalar(1.5))
    );
    // The newest runs next, saying how many were dropped for it.
    assert_eq!(gate.started(), 100.0);
    let newest = gate.open();
    assert_eq!(
        (newest.input, newest.dropped, out(&newest)),
        (100, 98, &Value::Scalar(100.5))
    );
    let ran: Vec<&str> = (newest.result.as_ref().unwrap().report.ran.iter())
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(ran, ["g"]);
    assert!(live.is_idle());
    // The next says only what was dropped since the run before.
    assert!(!live.offer(Value::Scalar(101.0)).unwrap());
    assert_eq!(gate.started(), 101.0);
    let next = gate.open();
    assert_eq!((next.input, next.dropped), (101, 0));
    let (_, stats) = live.stop().unwrap();
    assert_eq!(
        stats,
        LiveStats {
            offered: 101,
            ran: 3,
            failed: 0,
            dropped: 98,
            left: 0
        }
    );
}

#[test]
fn a_live_run_that_keeps_up_drops_nothing() {
    let (live, gate) = running();
    for frame in 1..=5u32 {
        assert!(!live.offer(Value::Scalar(f64::from(frame))).unwrap());
        assert_eq!(gate.started(), f64::from(frame));
        let delivery = gate.open();
        assert_eq!((delivery.input, delivery.dropped), (u64::from(frame), 0));
    }
    let (_, stats) = live.stop().unwrap();
    assert_eq!((stats.ran, stats.dropped, stats.left), (5, 0, 0));
}

#[test]
fn stopping_cancels_the_run_under_way_and_leaves_the_input_waiting() {
    let (live, gate) = running();
    live.offer(Value::Scalar(1.0)).unwrap();
    assert_eq!(gate.started(), 1.0);
    live.offer(Value::Scalar(2.0)).unwrap();
    // The gate is never opened: the stop cancels its run, which looks, and stops.
    let (plan, stats) = live.stop().unwrap();
    let cancelled = gate
        .delivered
        .recv_timeout(SAFETY)
        .expect("the run under way is delivered");
    let e = cancelled.result.unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Cancelled);
    assert_eq!(e.to_string(), "node `g` (toy.gate): the gate was cancelled");
    assert_eq!(
        stats,
        LiveStats {
            offered: 2,
            ran: 1,
            failed: 1,
            dropped: 0,
            left: 1
        }
    );
    assert!(
        gate.delivered.try_recv().is_err(),
        "the input left never ran"
    );
    // The plan comes back as it was, and runs again.
    assert_eq!(plan.held(), ["offset"]);
    let (live, delivered) = start(plan);
    live.offer(Value::Scalar(3.0)).unwrap();
    assert_eq!(gate.started(), 3.0);
    gate.tokens.send(()).unwrap();
    let delivery = delivered.recv_timeout(SAFETY).unwrap();
    assert_eq!(out(&delivery), &Value::Scalar(3.5));
    drop(live);
}

#[test]
fn dropping_a_live_run_cancels_its_run_and_ends_its_thread() {
    let (live, gate) = running();
    assert!(!live.offer(Value::Scalar(1.0)).unwrap());
    assert_eq!(gate.started(), 1.0);
    drop(live);
    // The run under way was cancelled and delivered; then the thread ended, and the
    // callback with it, so the channel has closed.
    let cancelled = gate
        .delivered
        .recv_timeout(SAFETY)
        .expect("a run is delivered");
    assert_eq!(cancelled.result.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(
        gate.delivered.recv_timeout(SAFETY).unwrap_err(),
        mpsc::RecvTimeoutError::Disconnected
    );
}

#[test]
fn a_failed_run_is_delivered_and_counted_and_the_run_goes_on() {
    let (live, gate) = running();
    live.offer(Value::Scalar(-1.0)).unwrap();
    assert_eq!(gate.started(), -1.0);
    let failed = gate.open();
    let e = failed.result.unwrap_err();
    assert_eq!(e.to_string(), "node `g` (toy.gate): frame -1 is negative");
    live.offer(Value::Scalar(2.0)).unwrap();
    assert_eq!(gate.started(), 2.0);
    assert_eq!(out(&gate.open()), &Value::Scalar(2.5));
    let stats = live.stats();
    assert_eq!((stats.ran, stats.failed), (2, 1));
}

#[test]
fn a_live_run_needs_a_live_plan_and_every_other_input_held() {
    let (engine, _tokens, _started) = gate_engine();
    let refused = |plan: Plan, input: &str| {
        let e = Live::start(plan, input, |_| {}).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        e.to_string()
    };
    let mut batch_plan = engine.plan(&gated(), batch()).unwrap();
    batch_plan.hold("offset", Value::Scalar(0.0)).unwrap();
    assert_eq!(
        refused(batch_plan, "frame"),
        "recipe `gated` was planned for batch runs: plan it live to run it live"
    );
    let plan = || engine.plan(&gated(), live()).unwrap();
    assert_eq!(
        refused(plan(), "frame"),
        "recipe `gated` takes input `offset`, which a live run must hold: it gives `frame` alone"
    );
    assert_eq!(
        refused(plan(), "other"),
        "recipe `gated` has no input `other` to run live"
    );
    let mut held = plan();
    held.hold("frame", Value::Scalar(1.0)).unwrap();
    assert_eq!(
        refused(held, "frame"),
        "recipe `gated` holds input `frame`; let it go to run it live"
    );
}

#[test]
fn offers_are_checked_by_type_and_place() {
    let (gated_run, _gate) = running();
    let e = gated_run.offer(grey(1, 1, vec![1])).unwrap_err();
    assert_eq!(
        e.to_string(),
        format!(
            "a live run of recipe `gated` takes a scalar as `frame`, not {}",
            grey(1, 1, vec![1]).port_type()
        )
    );
    let gpu = FakeGpu::new();
    let engine = engine(toys().0, as_gpu(&gpu));
    let inverted = recipe(json!({
        "name": "inverted",
        "inputs": { "frame": { "kind": "image", "channels": 1, "sample": "u8" } },
        "nodes": [{ "id": "i", "node": "toy.invert", "inputs": { "image": "frame" } }],
        "outputs": { "image": "i.image" }
    }));
    let (live, delivered) = start(engine.plan(&inverted, live()).unwrap());
    let elsewhere = FakeGpu::named("fake:1").hold(grey(1, 1, vec![1]));
    assert_eq!(
        live.offer(elsewhere.into()).unwrap_err().to_string(),
        "a live run of recipe `inverted` was given `frame` on `fake:1`, and runs on `fake:0`"
    );
    // On the plan's GPU, it is taken as it is.
    live.offer(gpu.hold(grey(1, 1, vec![1])).into()).unwrap();
    let delivery = delivered.recv_timeout(SAFETY).unwrap();
    assert_eq!(
        delivery.result.unwrap().outputs["image"],
        grey(1, 1, vec![254])
    );
    assert_eq!(gpu.copies(), (0, 1), "nothing went up");
}

#[test]
fn a_live_run_keeps_what_held_inputs_alone_feed_and_times_each_node() {
    let clock = ManualClock::default();
    let (mut nodes, log) = toys();
    nodes.push(slow(clock.clone()));
    let engine = engine(nodes, None);
    let offset = recipe(json!({
        "name": "offset",
        "inputs": {
            "frame": { "kind": "scalar" },
            "a": { "kind": "scalar" },
            "b": { "kind": "scalar" }
        },
        "nodes": [
            { "id": "s", "node": "toy.add", "inputs": { "a": "a", "b": "b" } },
            { "id": "w", "node": "toy.slow", "parameters": { "ms": 7 }, "inputs": { "x": "frame" } },
            { "id": "t", "node": "toy.add", "inputs": { "a": "w.x", "b": "s.sum" } }
        ],
        "outputs": { "out": "t.sum" }
    }));
    let mut plan = engine
        .plan(&offset, Options::live(Arc::new(clock)))
        .unwrap();
    plan.hold("a", Value::Scalar(1.0)).unwrap();
    plan.hold("b", Value::Scalar(2.0)).unwrap();
    let (live, delivered) = start(plan);
    for frame in [10.0, 20.0] {
        live.offer(Value::Scalar(frame)).unwrap();
        let delivery = delivered.recv_timeout(SAFETY).unwrap();
        let run = delivery.result.unwrap();
        assert_eq!(run.outputs["out"], Value::Scalar(frame + 3.0));
        let w = run.report.ran.iter().find(|n| n.id == "w").unwrap();
        assert_eq!(w.running, Duration::from_millis(7));
        assert_eq!(run.report.total, Duration::from_millis(7));
    }
    assert_eq!(*log.lock().unwrap(), [3.0, 13.0, 23.0], "`s` ran once");
}
