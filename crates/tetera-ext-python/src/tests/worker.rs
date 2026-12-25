//! What a worker describes when asked: each node checked as the host takes a node from an
//! extension, and the limit it names.

use crate::worker::described;
use serde_json::{Value, json};
use std::time::Duration;
use tetera_node_api::{Descriptor, PortSpec, PortType, Version};

/// A sound description of a node, `id`.
fn node(id: &str) -> Value {
    let descriptor = Descriptor::new(id.to_owned(), Version::new(1, 0, 0), "Adds two numbers.")
        .input(PortSpec::new("a", PortType::Scalar, "A number."))
        .input(PortSpec::new("b", PortType::Scalar, "Another."))
        .output(PortSpec::new("number", PortType::Scalar, "Their sum."));
    json!({ "descriptor": descriptor })
}

/// What is wrong with a description of `nodes`.
fn wrong(nodes: Value) -> String {
    described(json!({ "nodes": nodes })).unwrap_err()
}

#[test]
fn a_workers_nodes_are_taken_with_their_limits() {
    let mut slow = node("fixture.slow");
    slow["timeout_s"] = json!(2.5);
    let nodes = described(json!({ "nodes": [node("fixture.add"), slow] })).unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].descriptor.id, "fixture.add");
    assert_eq!(nodes[0].timeout, None);
    assert_eq!(nodes[1].timeout, Some(Duration::from_millis(2500)));
    assert!(described(json!({ "nodes": [] })).unwrap().is_empty());
}

#[test]
fn a_node_the_host_wont_take_is_refused_saying_why() {
    for told in [
        json!(null),
        json!({ "nodes": {} }),
        json!({ "nodes": [{ "id": 1 }] }),
    ] {
        let why = described(told.clone()).unwrap_err();
        assert!(
            why.starts_with("its nodes in a way the host can't read: "),
            "{told}: {why}"
        );
    }
    let mut bad = node("Fixture Add");
    let why = wrong(json!([bad.clone()]));
    assert!(why.starts_with("a node the host won't take: "), "{why}");
    bad = node("fixture.gpu");
    bad["descriptor"]["backends"] = json!("gpu");
    assert_eq!(
        wrong(json!([bad.clone()])),
        "node `fixture.gpu` as running other than on the CPU alone"
    );
    bad["descriptor"]["backends"] = json!("both");
    assert_eq!(
        wrong(json!([bad])),
        "node `fixture.gpu` as running other than on the CPU alone"
    );
    let mut stateful = node("fixture.count");
    stateful["descriptor"]["stateful"] = json!(true);
    assert_eq!(
        wrong(json!([stateful])),
        "node `fixture.count` as stateful, and a worker keeps nothing between runs"
    );
    assert_eq!(
        wrong(json!([node("fixture.add"), node("fixture.add")])),
        "node `fixture.add` twice"
    );
    for limit in [json!(0), json!(-1), json!(1e300)] {
        let mut limited = node("fixture.slow");
        limited["timeout_s"] = limit.clone();
        assert_eq!(
            wrong(json!([limited])),
            format!(
                "node `fixture.slow` with a time limit of {} s, and a limit is above 0",
                limit.as_f64().unwrap()
            )
        );
    }
    let mut limited = node("fixture.slow");
    limited["timeout_s"] = json!("soon");
    assert!(wrong(json!([limited])).starts_with("its nodes in a way the host can't read: "));
}
