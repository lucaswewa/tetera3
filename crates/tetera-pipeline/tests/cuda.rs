//! On a CUDA device, with `TETERA_CUDA=1`: a recipe gives the same result on the CPU and
//! the GPU, bit for bit, through P1.03's sample kernel and its twin; its values stay on the
//! device between nodes; and it keeps within its budget.

mod common;

use common::*;
use serde_json::json;
use std::sync::Arc;
use tetera_compute::cuda_or_skip;
use tetera_node_api::{Channels, Image, Recipe, Value};
use tetera_pipeline::Where;

/// A frame of words scaled to floats, then measured, and cropped.
fn scale_and_measure() -> Recipe {
    recipe(json!({
        "name": "scale and measure",
        "inputs": { "frame": { "kind": "image", "channels": 1, "sample": "u16" } },
        "nodes": [
            { "id": "s", "node": "toy.scale", "parameters": { "scale": 0.37, "offset": -3.25 }, "inputs": { "image": "frame" } },
            { "id": "t", "node": "tetera.statistics", "inputs": { "image": "s.image" } },
            { "id": "c", "node": "tetera.crop", "parameters": { "x": 100, "y": 50, "width": 640, "height": 480 }, "inputs": { "image": "s.image" } }
        ],
        "outputs": { "scaled": "s.image", "statistics": "t.table", "crop": "c.image" }
    }))
}

/// A full HD frame of words, of every value a word can take.
fn frame() -> Value {
    let (w, h) = (1920u32, 1080u32);
    let samples = (0..w * h)
        .map(|i| (i.wrapping_mul(7919) % 65536) as u16)
        .collect();
    Image::new(w, h, Channels::One, samples).unwrap().into()
}

#[test]
fn a_recipe_gives_the_same_result_on_the_cpu_and_a_cuda_device() {
    let gpu = cuda_or_skip!();
    let engine = engine(toys().0, Some(Arc::new(gpu.clone())));
    let mut on_gpu = engine.plan(&scale_and_measure(), batch()).unwrap();
    assert_eq!(
        on_gpu.placement(),
        [("s", Where::Gpu), ("t", Where::Cpu), ("c", Where::Cpu)]
    );
    let mut on_cpu = engine.plan(&scale_and_measure(), batch().on_cpu()).unwrap();
    let gpu_run = on_gpu.run(inputs([("frame", frame())])).unwrap();
    let cpu_run = on_cpu.run(inputs([("frame", frame())])).unwrap();
    assert_eq!(gpu_run.outputs, cpu_run.outputs, "bit for bit");
    let copies = gpu_run.report.copies;
    assert_eq!(
        (copies.uploads, copies.downloads),
        (1, 1),
        "up once, down once for both"
    );
    assert_eq!(copies.bytes, 1920 * 1080 * (2 + 4));
    // Again, now that the kernel is compiled: the same.
    let again = on_gpu.run(inputs([("frame", frame())])).unwrap();
    assert_eq!(again.outputs, cpu_run.outputs);
}

#[test]
fn a_plan_on_a_cuda_device_keeps_within_its_budget() {
    let gpu = cuda_or_skip!();
    let budget = Arc::new(gpu.budgets().reserve("p1.08 test", 64 << 20).unwrap());
    let engine = engine(toys().0, Some(Arc::new(gpu.clone())));
    let mut plan = engine
        .plan(&scale_and_measure(), batch().within(budget.clone()))
        .unwrap();
    plan.run(inputs([("frame", frame())])).unwrap();
    assert_eq!(
        budget.used(),
        0,
        "every grant is let go once its value is freed"
    );
    let small = Arc::new(gpu.budgets().reserve("p1.08 small", 1 << 20).unwrap());
    let mut plan = engine
        .plan(&scale_and_measure(), batch().within(small))
        .unwrap();
    let e = plan.run(inputs([("frame", frame())])).unwrap_err();
    assert_eq!(e.kind(), tetera_ext_api::core::ErrorKind::Busy, "{e}");
}
