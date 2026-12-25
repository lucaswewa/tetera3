//! What crosses as JSON: a failure keeps what a caller acts on, and a description says
//! everything an extension registers.

use super::{CALC, Calc, about};
use crate::json::{Description, Failure, Named};
use serde_json::json;
use tetera_core::{Error, ErrorKind};
use tetera_ext_api::Registrar;
use tetera_node_api::node::{pointer_of, wrong_at};

#[test]
fn a_failure_keeps_its_kind_message_context_and_pointer_across() {
    let error = wrong_at("/factor", "a factor of 0 loses the number")
        .context("preparing")
        .context("the recipe");
    let failure = Failure::of(&error);
    assert_eq!(
        failure,
        Failure {
            kind: ErrorKind::InvalidArgument,
            message: "a factor of 0 loses the number".into(),
            context: vec!["the recipe".into(), "preparing".into()],
            at: Some("/factor".into()),
        }
    );
    let json = failure.to_json();
    assert_eq!(
        json,
        r#"{"kind":"invalid_argument","message":"a factor of 0 loses the number","context":["the recipe","preparing"],"at":"/factor"}"#
    );
    assert_eq!(failure.said(), error.to_string());
    let back = Failure::read(&json).into_error();
    assert_eq!(back.kind(), ErrorKind::InvalidArgument);
    assert_eq!(back.to_string(), error.to_string());
    assert_eq!(back.message(), error.message());
    assert_eq!(pointer_of(&back), Some("/factor"));

    // A failure without context or pointer says only its kind and message.
    let busy = Failure::of(&Error::busy("in use"));
    assert_eq!(busy.to_json(), r#"{"kind":"busy","message":"in use"}"#);
    assert_eq!(pointer_of(&busy.into_error()), None);
}

#[test]
fn text_that_isnt_a_failures_json_is_an_internal_failure_that_says_it() {
    let read = Failure::read("it went wrong");
    assert_eq!(read, Failure::internal("it went wrong"));
    // A kind this Tetera doesn't know refuses the JSON, which is then said as it is.
    let newer = r#"{"kind":"conflict","message":"x"}"#;
    assert_eq!(Failure::read(newer), Failure::internal(newer));
}

#[test]
fn failures_join_as_the_first_ones_kind_and_pointer_and_all_their_words() {
    assert_eq!(Failure::joined(&[]), None);
    let first = Failure::of(&wrong_at("/x", "x is wrong").context("preparing"));
    assert_eq!(
        Failure::joined(std::slice::from_ref(&first)),
        Some(first.clone())
    );
    let joined = Failure::joined(&[first, Failure::internal("and more")]).unwrap();
    assert_eq!(
        joined,
        Failure {
            kind: ErrorKind::InvalidArgument,
            message: "preparing: x is wrong; and more".into(),
            context: Vec::new(),
            at: Some("/x".into()),
        }
    );
}

#[test]
fn a_description_says_each_node_whole_and_every_other_thing_by_its_id() {
    let mut registrar = Registrar::new();
    registrar.install(&Calc).unwrap();
    let described = Description::of(about(CALC), &registrar).unwrap();
    assert_eq!(described.about, about(CALC));
    let ids: Vec<&str> = (described.nodes.iter())
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "calc.add",
            "calc.copy",
            "calc.fail",
            "calc.keep",
            "calc.panic",
            "calc.scale",
            "calc.table",
            "calc.tally"
        ]
    );
    let add = &described.nodes[0];
    assert_eq!(add["version"], "1.0.0");
    assert_eq!(add["inputs"][1]["name"], "b");
    assert_eq!(add["backends"], "cpu");
    assert!(described.others().is_empty());

    // Every other thing, by its ID, and what more a later ABI says of it kept.
    let read: Description = serde_json::from_value(json!({
        "about": about(CALC),
        "workflows": [{ "id": "calc.walk", "steps": 3 }],
        "card_types": [{ "id": "calc.card" }],
        "devices": [{ "id": "calc-meter" }],
    }))
    .unwrap();
    assert!(read.nodes.is_empty() && read.panels.is_empty());
    assert_eq!(read.workflows[0].more["steps"], 3);
    assert_eq!(
        read.card_types,
        [Named {
            id: "calc.card".into(),
            more: serde_json::Map::new()
        }]
    );
    assert_eq!(
        read.others(),
        [
            "the device `calc-meter`",
            "the workflow `calc.walk`",
            "the card type `calc.card`"
        ]
    );
    // A field it doesn't know refuses it: a later ABI's description isn't read in part.
    let later = json!({ "about": about(CALC), "frames": [] });
    let e = serde_json::from_value::<Description>(later).unwrap_err();
    assert!(e.to_string().contains("unknown field `frames`"), "{e}");
}
