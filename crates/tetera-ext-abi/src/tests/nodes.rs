//! A library's nodes as the host's registry holds them, prepared and run across ABI 1 in the
//! process: the test extension's through the glue `export!` uses, as a server's own nodes
//! run, on every value the pipeline has on the host; and crafted steps that break ABI 1's
//! rules, each caught as the step's error.
//!
//! Ported from Tetera's `tetera-ext/src/tests/nodes.rs`, and its calls' tests,
//! `tetera-ext/src/tests/calls.rs`.

use super::crafted::{
    self, Describe, describing, description, image_node, lent, released, scalar_node,
};
use super::{CALC, Calc, about, dropped};
use crate::abi::ExtensionTable;
use crate::host::MADE;
use serde_json::json;
use std::sync::Arc;
use tetera_core::frame::BayerPattern;
use tetera_core::{Error, ErrorKind, Result};
use tetera_ext_api::semver::Version;
use tetera_ext_api::{Extension, Registrar};
use tetera_node_api::node::pointer_of;
use tetera_node_api::{
    AnyImage, Channels, Context, DeviceBuffer, DeviceValue, Encoded, Encoding, Image, Mask, Mosaic,
    Node, Sites, Step, Table, Value,
};

/// The test extension's table, through the glue, in a slot of its own.
fn calc() -> *const ExtensionTable {
    crate::__table!(|| -> Box<dyn Extension> { Box::new(Calc) })
}

/// The registry's node `id` 1.0.0, from the test extension's library.
fn node(id: &str) -> Arc<dyn Node> {
    let library = crafted::from(about(CALC), calc()).unwrap();
    let mut registrar = Registrar::new();
    registrar.install(&library).unwrap();
    let registered = registrar.nodes().get(id, &Version::new(1, 0, 0));
    registered.unwrap().item.clone()
}

/// `step` run on `inputs`.
fn run(step: &mut dyn Step, inputs: &[Value]) -> Result<Vec<Value>> {
    let inputs: Vec<&Value> = inputs.iter().collect();
    step.run(&Context::cpu(), &inputs)
}

#[test]
fn a_librarys_node_is_prepared_and_run_as_a_servers_own_is() {
    let mut add = node("calc.add").prepare(&json!({})).unwrap();
    let sum = run(add.as_mut(), &[Value::Scalar(2.0), Value::Scalar(0.5)]).unwrap();
    assert_eq!(sum, [Value::Scalar(2.5)]);
    let mut scale = node("calc.scale")
        .prepare(&json!({ "factor": -2 }))
        .unwrap();
    assert_eq!(
        run(scale.as_mut(), &[Value::Scalar(1.5)]).unwrap(),
        [Value::Scalar(-3.0)]
    );
    // A table, with text in it, both ways.
    let table: Table = serde_json::from_value(json!({ "name": "Größe", "list": [1, 2] })).unwrap();
    let mut counted = node("calc.table").prepare(&json!({})).unwrap();
    let out = run(counted.as_mut(), &[Value::Table(table)]).unwrap();
    let expected: Table =
        serde_json::from_value(json!({ "name": "Größe", "list": [1, 2], "count": 2 })).unwrap();
    assert_eq!(out, [Value::Table(expected)]);
    // A step's state, kept from one run to the next.
    let mut tally = node("calc.tally").prepare(&json!({})).unwrap();
    for count in 1..=3 {
        let out = run(tally.as_mut(), &[Value::Scalar(0.0)]).unwrap();
        assert_eq!(out, [Value::Scalar(f64::from(count))]);
    }
}

#[test]
fn a_librarys_error_keeps_its_kind_its_context_and_its_pointer() {
    let zero = node("calc.scale").prepare(&json!({ "factor": 0 }));
    let e = zero.err().unwrap();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(e.message(), "a factor of 0 loses the number");
    assert_eq!(
        pointer_of(&e),
        Some("/factor"),
        "placed as a stock node's would be"
    );
    let unknown = node("calc.scale").prepare(&json!({ "factor": 1, "by": 2 }));
    let e = unknown.err().unwrap();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);

    let mut fail = node("calc.fail").prepare(&json!({})).unwrap();
    let e = run(fail.as_mut(), &[Value::Scalar(1.0)]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Busy);
    assert_eq!(e.to_string(), "failing: it fails on purpose");
    assert_eq!(e.contexts().collect::<Vec<_>>(), ["failing"]);
}

#[test]
fn a_panic_in_a_librarys_node_is_its_error_and_the_host_goes_on() {
    let panics = node("calc.panic");
    let e = panics.prepare(&json!({ "in": "prepare" })).err().unwrap();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(e.to_string(), "it panicked: a test's prepare panics");

    let before = dropped();
    let mut step = panics.prepare(&json!({})).unwrap();
    for _ in 0..2 {
        let e = run(step.as_mut(), &[Value::Scalar(1.0)]).unwrap_err();
        assert_eq!(e.to_string(), "it panicked: a test's step panics");
    }
    drop(step);
    assert_eq!(dropped(), before + 1, "released once, though it panicked");

    // One that panics as it drops: its runs are fine, and its drop caught.
    let mut step = panics.prepare(&json!({ "in": "drop" })).unwrap();
    assert_eq!(
        run(step.as_mut(), &[Value::Scalar(4.0)]).unwrap(),
        [Value::Scalar(4.0)]
    );
    drop(step);
    assert_eq!(dropped(), before + 2);

    // And the library goes on.
    let mut add = node("calc.add").prepare(&json!({})).unwrap();
    let sum = run(add.as_mut(), &[Value::Scalar(1.0), Value::Scalar(1.0)]).unwrap();
    assert_eq!(sum, [Value::Scalar(2.0)]);
}

/// A GPU's buffer, as a test has one.
#[derive(Debug)]
struct OnGpu;

impl DeviceBuffer for OnGpu {
    fn device(&self) -> &str {
        "test:0"
    }

    fn bytes(&self) -> usize {
        4
    }
}

#[test]
fn an_input_abi_1_doesnt_carry_is_refused_before_the_library_sees_it() {
    let mut add = node("calc.add").prepare(&json!({})).unwrap();
    let image = Image::filled(2, 2, Channels::One, 0_u8).unwrap();
    let on_gpu = Value::from(DeviceValue::new(image.raster(), 2, Arc::new(OnGpu)).unwrap());
    let e = run(add.as_mut(), &[Value::Scalar(1.0), on_gpu]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.to_string(),
        "input 1: it is on a GPU, and ABI 1 carries values on the host"
    );
}

/// Where `value`'s samples or bytes are, if it has any.
fn samples_of(value: &Value) -> Option<usize> {
    let at = match value {
        Value::Raw(mosaic) => match mosaic.sites() {
            Sites::U8(sites) => sites.samples().as_ptr(),
            Sites::U16(sites) => sites.samples().as_ptr().cast(),
        },
        Value::Image(AnyImage::U8(image)) => image.samples().as_ptr(),
        Value::Image(AnyImage::U16(image)) => image.samples().as_ptr().cast(),
        Value::Image(AnyImage::F32(image)) => image.samples().as_ptr().cast(),
        Value::Mask(mask) => mask.image().samples().as_ptr(),
        Value::Encoded(encoded) => encoded.bytes().as_ptr(),
        _ => return None,
    };
    Some(at as usize)
}

/// One of each value the pipeline has on the host.
fn each_value() -> Vec<Value> {
    let sites = Image::new(4, 2, Channels::One, (0..8_u16).map(|i| i * 100).collect()).unwrap();
    let raw16 = Value::Raw(Mosaic::new(BayerPattern::Bggr, 10, sites).unwrap());
    let sites = Image::new(2, 2, Channels::One, vec![1_u8, 2, 3, 4]).unwrap();
    let raw8 = Value::Raw(Mosaic::new(BayerPattern::Grbg, 8, sites).unwrap());
    let table: Table = serde_json::from_value(json!({ "mean": 1.5 })).unwrap();
    vec![
        raw16,
        raw8,
        Image::new(2, 1, Channels::Three, vec![1_u8, 2, 3, 4, 5, 6])
            .unwrap()
            .into(),
        Image::with_stride(1, 2, Channels::One, 2, vec![7_u16, 0, 9])
            .unwrap()
            .into(),
        Image::new(1, 1, Channels::Four, vec![0.25_f32, 0.5, 0.75, 1.0])
            .unwrap()
            .into(),
        Value::Mask(Mask::from_fn(3, 2, |x, y| x > y).unwrap()),
        Value::Scalar(4.5),
        Value::Table(table),
        Encoded::new(Encoding::Jpeg, vec![0xff, 0xd8, 0xff, 0xd9]).into(),
    ]
}

#[test]
fn a_librarys_node_runs_on_every_value_on_the_host_and_its_outputs_are_the_hosts() {
    let mut copy = node("calc.copy").prepare(&json!({})).unwrap();
    let inputs = each_value();
    MADE.with_borrow_mut(Vec::clear);
    let outputs = run(copy.as_mut(), &inputs).unwrap();
    assert_eq!(outputs, inputs, "each given back as it was");
    let made = MADE.with_borrow(Clone::clone);
    for (input, output) in inputs.iter().zip(&outputs) {
        let (Some(input_at), Some(output_at)) = (samples_of(input), samples_of(output)) else {
            continue;
        };
        assert_ne!(input_at, output_at, "the output is no input's: {output:?}");
        if !matches!(output, Value::Encoded(_)) {
            assert!(made.contains(&output_at), "the host's buffer: {output:?}");
        }
    }
    // One output buffer for each input with samples, the JPEG image's too.
    assert_eq!(made.len(), 7);
    // And again, the step's buffers new each run.
    let again = run(copy.as_mut(), &inputs).unwrap();
    assert_eq!(again, inputs);
}

#[test]
fn a_step_of_a_library_that_keeps_its_input_fails_its_run_and_runs_again() {
    let mut keep = node("calc.keep").prepare(&json!({})).unwrap();
    let image: Value = Image::filled(3, 3, Channels::One, 5_u8).unwrap().into();
    for _ in 0..2 {
        let e = run(keep.as_mut(), std::slice::from_ref(&image)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Internal);
        assert_eq!(
            e.to_string(),
            "it kept input 0 past its call: a step keeps a copy of what it is lent, never the \
             value"
        );
    }
    // Its copy is its own: the host's buffers were each given back, so it runs on.
    assert_eq!(
        run(keep.as_mut(), &[Value::Scalar(2.0)]).unwrap(),
        [Value::Scalar(2.0)]
    );
}

/// The crafted library's node `id`, as the registry holds it.
fn crafted_node(id: &str) -> Arc<dyn Node> {
    let crafted = about("org.example.crafted");
    describing(Describe::Gives(
        description(&crafted, json!([scalar_node(id)])).to_string(),
    ));
    let library = crafted::from(crafted, &crafted::TABLE).unwrap();
    let mut registrar = Registrar::new();
    registrar.install(&library).unwrap();
    let registered = registrar.nodes().get(id, &Version::new(1, 0, 0));
    registered.unwrap().item.clone()
}

/// What the crafted step `id` gave, or why not, as it was prepared and run once.
fn crafted_run(id: &str) -> Result<Vec<Value>> {
    let mut step = crafted_node(id).prepare(&json!({}))?;
    run(step.as_mut(), &[Value::Scalar(1.0)])
}

/// `e`, which must be internal: in words.
fn internal(e: Error) -> String {
    assert_eq!(e.kind(), ErrorKind::Internal, "{e}");
    e.to_string()
}

#[test]
fn a_step_that_breaks_abi_1s_rules_is_caught_as_its_error() {
    let before = released();
    assert_eq!(
        internal(crafted_run("crafted.gap").unwrap_err()),
        "it made no output 0, though it made output 1"
    );
    assert_eq!(
        internal(crafted_run("crafted.twice").unwrap_err()),
        "output 0: made twice"
    );
    assert_eq!(
        internal(crafted_run("crafted.ignores").unwrap_err()),
        "output 0: made twice",
        "answered OK, though the host refused an output"
    );
    assert_eq!(
        internal(crafted_run("crafted.status").unwrap_err()),
        "its `run` answered 7, which ABI 1 has no status for"
    );
    assert_eq!(
        internal(crafted_run("crafted.image").unwrap_err()),
        "output 0: it is 0 × 0"
    );
    // Nothing made: the pipeline, which knows the node's outputs, refuses it.
    assert_eq!(crafted_run("crafted.nothing").unwrap(), []);
    assert_eq!(released(), before + 6, "each step released once");
}

#[test]
fn a_prepare_that_breaks_abi_1s_rules_is_caught_and_a_step_given_with_a_failure_released() {
    let before = released();
    let failed = crafted_node("crafted.given_and_failed").prepare(&json!({}));
    assert_eq!(
        internal(failed.err().unwrap()),
        "it gave a step, and failed"
    );
    assert_eq!(released(), before + 1);
    let ok = crafted_node("crafted.ok_and_failed").prepare(&json!({}));
    assert_eq!(
        internal(ok.err().unwrap()),
        "it gave a step, failed, and answered OK"
    );
    assert_eq!(released(), before + 2);
    let none = crafted_node("crafted.no_step").prepare(&json!({}));
    assert_eq!(internal(none.err().unwrap()), "its `prepare` gave no step");
    let status = crafted_node("crafted.prepare_status").prepare(&json!({}));
    assert_eq!(
        internal(status.err().unwrap()),
        "its `prepare` answered 9, which ABI 1 has no status for"
    );
    // A failure said in words, not JSON: internal, in its words.
    let words = crafted_node("crafted.unknown").prepare(&json!({}));
    assert_eq!(internal(words.err().unwrap()), "no such node");
    assert_eq!(released(), before + 2);
}

/// The crafted library's node `id`, of an image in and out, prepared.
fn crafted_image_step(id: &str) -> Box<dyn Step> {
    let crafted = about("org.example.crafted");
    describing(Describe::Gives(
        description(&crafted, json!([image_node(id)])).to_string(),
    ));
    let library = crafted::from(crafted, &crafted::TABLE).unwrap();
    let mut registrar = Registrar::new();
    registrar.install(&library).unwrap();
    let registered = registrar.nodes().get(id, &Version::new(1, 0, 0));
    registered.unwrap().item.prepare(&json!({})).unwrap()
}

/// A 2 × 2 image of `u8`s, the crafted steps' input.
fn small() -> Value {
    Image::new(2, 2, Channels::One, vec![1_u8, 2, 3, 4])
        .unwrap()
        .into()
}

/// Whether `value`'s samples are held out of sight: those it gives up are then a copy.
fn held(value: Value) -> bool {
    let Value::Image(AnyImage::U8(image)) = value else {
        panic!("an image of u8s");
    };
    let at = image.samples().as_ptr();
    let given = image.into_samples();
    given.as_ptr() != at
}

#[test]
fn an_input_is_lent_where_the_host_keeps_it_and_an_output_made_is_the_hosts() {
    let mut notes = crafted_image_step("crafted.notes");
    let input = small();
    MADE.with_borrow_mut(Vec::clear);
    let outputs = run(notes.as_mut(), std::slice::from_ref(&input)).unwrap();
    assert_eq!(lent(), samples_of(&input).unwrap(), "lent without a copy");
    let expected: Value = Image::filled(2, 2, Channels::One, 7_u8).unwrap().into();
    assert_eq!(outputs, [expected]);
    let made = MADE.with_borrow(Clone::clone);
    assert_eq!(
        made,
        [samples_of(&outputs[0]).unwrap()],
        "its samples the host's buffer"
    );
    drop(outputs);
    assert!(!held(input), "given back, and held by no one");
}

#[test]
fn a_step_that_writes_past_its_output_is_caught_and_runs_no_more() {
    let mut past = crafted_image_step("crafted.writes_past");
    let e = run(past.as_mut(), &[small()]).unwrap_err();
    assert_eq!(internal(e), "it wrote past output 0");
    let e = run(past.as_mut(), &[small()]).unwrap_err();
    assert_eq!(
        internal(e),
        "it wrote past output 0 in an earlier call, and runs no more"
    );
}

#[test]
fn a_step_that_keeps_what_it_is_lent_is_caught_its_buffer_held_for_good_and_runs_no_more() {
    let before = released();
    let mut keeps = crafted_image_step("crafted.keeps_input");
    let input = small();
    let e = run(keeps.as_mut(), std::slice::from_ref(&input)).unwrap_err();
    assert_eq!(internal(e), "it kept input 0 past its call");
    assert!(
        held(input),
        "its samples held for good, as the library may still read them"
    );
    let e = run(keeps.as_mut(), &[small()]).unwrap_err();
    assert_eq!(
        internal(e),
        "it kept input 0 past an earlier call, and runs no more"
    );
    drop(keeps);
    assert_eq!(released(), before + 1, "released once all the same");

    let mut keeps = crafted_image_step("crafted.keeps_output");
    let input = small();
    let e = run(keeps.as_mut(), std::slice::from_ref(&input)).unwrap_err();
    assert_eq!(internal(e), "it kept output 0 past its call");
    assert!(!held(input), "the input given back");
    let e = run(keeps.as_mut(), &[small()]).unwrap_err();
    assert_eq!(
        internal(e),
        "it kept output 0 past an earlier call, and runs no more"
    );
}

#[test]
fn a_step_that_gives_back_what_it_wasnt_lent_or_twice_is_caught() {
    let mut twice = crafted_image_step("crafted.releases_twice");
    for _ in 0..2 {
        let e = run(twice.as_mut(), &[small()]).unwrap_err();
        assert_eq!(
            internal(e),
            "it released input 0 twice",
            "and it runs again"
        );
    }
    let mut stranger = crafted_image_step("crafted.releases_stranger");
    let e = run(stranger.as_mut(), &[small()]).unwrap_err();
    assert_eq!(internal(e), "it released a value the host didn't lend it");
    // Two inputs of one buffer are two loans: one given back leaves the other kept.
    let mut notes = crafted_image_step("crafted.notes");
    let input = small();
    let e = run(notes.as_mut(), &[input.clone(), input.clone()]).unwrap_err();
    assert_eq!(internal(e), "it kept input 1 past its call");
}
