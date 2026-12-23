//! The stock nodes on a CUDA device (`TETERA_CUDA=1`): each refuses what its CPU twin
//! refuses, in the same words, before its kernel runs.

mod common;

use common::*;
use serde_json::json;
use tetera_compute::cuda_or_skip;
use tetera_ext_api::core::frame::BayerPattern::Rggb;
use tetera_node_api::node::run_once;
use tetera_node_api::{Channels, Context, Gpu, Image, Node, Value};
use tetera_nodes_stock::display::DisplayNode;
use tetera_nodes_stock::raw::{BinNode, DemosaicNode, SuperpixelNode};
use tetera_nodes_stock::resize::ResizeNode;

#[test]
fn on_a_cuda_device_a_bin_by_1_and_a_resize_to_its_size_give_their_input_itself() {
    let gpu = cuda_or_skip!();
    let context = Context::on_gpu(&gpu);
    let raw = Value::Raw(mosaic(16, 12, Rggb, 12));
    let raw = Value::Device(Gpu::upload(&gpu, &raw).unwrap());
    let out = run_once(&BinNode, &json!({"factor": 1}), &context, &[&raw]).unwrap();
    assert_eq!(
        out,
        std::slice::from_ref(&raw),
        "the same buffer, not a copy"
    );
    let rgb: Value = words(9, 7, Channels::Three, 12).into();
    let rgb = Value::Device(Gpu::upload(&gpu, &rgb).unwrap());
    let same = json!({"width": 9, "height": 7});
    let out = run_once(&ResizeNode, &same, &context, &[&rgb]).unwrap();
    assert_eq!(out, std::slice::from_ref(&rgb));
    let other = json!({"width": 9, "height": 8});
    let out = run_once(&ResizeNode, &other, &context, &[&rgb]).unwrap();
    assert_ne!(out, [rgb], "a new buffer for another size");
}

#[test]
fn on_a_cuda_device_a_node_refuses_what_it_refuses_on_the_cpu() {
    let gpu = cuda_or_skip!();
    let context = Context::on_gpu(&gpu);
    let two_levels = json!({"levels": [{"black": 0, "white": 9}, {"black": 0, "white": 9}]});
    let floats: Value = Image::filled(4, 4, Channels::One, 0.5f32).unwrap().into();
    let cases: [(&dyn Node, serde_json::Value, Value, &str); 6] = [
        (
            &BinNode,
            json!({"factor": 2, "mode": "sum"}),
            Value::Raw(mosaic8(16, 16, Rggb)),
            "bin by the mean",
        ),
        (
            &BinNode,
            json!({"factor": 4}),
            Value::Raw(mosaic(6, 6, Rggb, 12)),
            "no block of 4 × 4 tiles",
        ),
        (
            &DemosaicNode,
            json!({}),
            Value::Raw(mosaic(2, 2, Rggb, 12)),
            "MalvarHeCutler needs a mosaic of at least 3 × 3, not 2 × 2",
        ),
        (
            &SuperpixelNode,
            json!({}),
            Value::Raw(mosaic(1, 4, Rggb, 12)),
            "a 1 × 4 mosaic has no whole tile",
        ),
        (
            &DisplayNode,
            two_levels,
            words(4, 4, Channels::Three, 4).into(),
            "levels for 2 channels, and the image has 3",
        ),
        (
            &ResizeNode,
            json!({"width": 2, "height": 2}),
            floats,
            "takes images of u8 or u16, not f32",
        ),
    ];
    for (node, params, input, said) in cases {
        let id = &node.descriptor().id;
        let on_cpu = run_once(node, &params, &Context::cpu(), &[&input]).unwrap_err();
        assert!(on_cpu.message().contains(said), "{id} on the CPU: {on_cpu}");
        let on_gpu = Value::Device(Gpu::upload(&gpu, &input).unwrap());
        let e = run_once(node, &params, &context, &[&on_gpu]).unwrap_err();
        assert!(e.message().contains(said), "{id} on the GPU: {e}");
    }
}
