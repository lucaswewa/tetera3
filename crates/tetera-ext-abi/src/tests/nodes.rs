//! A library's nodes as the host's registry holds them, prepared and run across ABI 1 in the
//! process: the test extension's through the glue `export!` uses, as a server's own nodes
//! run; and crafted steps that break ABI 1's rules, each caught as the step's error.
//!
//! Ported from Tetera's `tetera-ext/src/tests/nodes.rs`.

use super::crafted::{self, Describe, describing, description, released, scalar_node};
use super::{CALC, Calc, about, dropped};
use crate::abi::ExtensionTable;
use serde_json::json;
use std::sync::Arc;
use tetera_core::{Error, ErrorKind, Result};
use tetera_ext_api::semver::Version;
use tetera_ext_api::{Extension, Registrar};
use tetera_node_api::node::pointer_of;
use tetera_node_api::{Channels, Context, Image, Node, Step, Table, Value};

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

#[test]
fn an_input_abi_1_doesnt_carry_is_refused_before_the_library_sees_it() {
    let mut add = node("calc.add").prepare(&json!({})).unwrap();
    let image = Value::from(Image::filled(2, 2, Channels::One, 0_u8).unwrap());
    let e = run(add.as_mut(), &[Value::Scalar(1.0), image]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.to_string(),
        "input 1: it is an image of 1 channel of u8, and ABI 1 carries scalars and tables alone"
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
        "output 0: its kind is 2, and ABI 1 carries scalars and tables alone"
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
