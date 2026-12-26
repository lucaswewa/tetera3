//! A module's check against what its manifest provides, in the words of a library's.

use crate::module::{Registers, checked};
use std::collections::BTreeSet;
use tetera_core::ErrorKind;
use tetera_ext_api::Provides;

/// What a module registers: these nodes, and nothing else.
fn nodes<'a>(nodes: &[&'a str]) -> Registers<'a> {
    Registers {
        nodes: nodes.iter().copied().collect(),
        ..Registers::default()
    }
}

/// What a manifest provides: these nodes, and nothing else.
fn provides(nodes: &[&str]) -> Provides {
    Provides {
        nodes: nodes.iter().map(|&n| n.to_owned()).collect(),
        ..Provides::default()
    }
}

#[test]
fn a_module_that_registers_what_its_manifest_provides_passes_whatever_the_order() {
    let registered = nodes(&["fixture.add", "fixture.invert"]);
    let check = |p: &Provides| checked("fixture.nodes", "kinds", &registered, p);
    assert!(check(&provides(&["fixture.invert", "fixture.add"])).is_ok());
    assert!(check(&provides(&["fixture.add", "fixture.invert", "fixture.add"])).is_ok());
    let none = Registers::default();
    assert!(checked("fixture.nodes", "kinds", &none, &Provides::default()).is_ok());
    // Its workflows, panels and card types, as its nodes.
    let every = Registers {
        workflows: BTreeSet::from(["stack"]),
        panels: BTreeSet::from(["fixture.stack"]),
        card_types: BTreeSet::from(["fixture.stack"]),
        ..nodes(&["fixture.add"])
    };
    let provided = Provides {
        nodes: vec!["fixture.add".into()],
        workflows: vec!["stack".into()],
        panels: vec!["fixture.stack".into()],
        card_types: vec!["fixture.stack".into()],
        ..Provides::default()
    };
    assert!(checked("fixture.nodes", "flows", &every, &provided).is_ok());
}

#[test]
fn what_differs_is_said_kind_by_kind_naming_the_module() {
    let registered = nodes(&["fixture.add", "fixture.invert"]);
    let e = checked(
        "fixture.nodes",
        "kinds",
        &registered,
        &provides(&["fixture.add"]),
    )
    .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.message(),
        "extension `fixture.nodes`'s module `kinds` doesn't register what its manifest \
         provides: it registers nodes [\"fixture.add\", \"fixture.invert\"], and its manifest \
         provides [\"fixture.add\"]"
    );
    let every = Provides {
        devices: vec!["fixture.camera".into()],
        nodes: vec!["fixture.add".into(), "fixture.invert".into()],
        workflows: vec!["fixture.scan".into()],
        panels: vec!["fixture.panel".into()],
        card_types: vec!["fixture.card".into()],
    };
    let e = checked("fixture.nodes", "kinds", &registered, &every).unwrap_err();
    assert_eq!(
        e.message(),
        "extension `fixture.nodes`'s module `kinds` doesn't register what its manifest \
         provides: it registers devices [], and its manifest provides [\"fixture.camera\"]; it \
         registers workflows [], and its manifest provides [\"fixture.scan\"]; it registers \
         panels [], and its manifest provides [\"fixture.panel\"]; it registers card types [], \
         and its manifest provides [\"fixture.card\"]"
    );
}
