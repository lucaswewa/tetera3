//! What a worker describes when asked: each node checked as the host takes a node from an
//! extension, and the limit it names; and each workflow, panel and card type checked as the
//! host's registries check their own.

use crate::worker::described;
use serde_json::{Value, json};
use std::time::Duration;
use tetera_ext_api::ui::SettingsSchema;
use tetera_ext_api::workflow::{Category, WorkflowDescriptor};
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
    let nodes = described(json!({ "nodes": [node("fixture.add"), slow] }))
        .unwrap()
        .nodes;
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].descriptor.id, "fixture.add");
    assert_eq!(nodes[0].timeout, None);
    assert_eq!(nodes[1].timeout, Some(Duration::from_millis(2500)));
    let none = described(json!({ "nodes": [] })).unwrap();
    assert!(none.nodes.is_empty() && none.workflows.is_empty());
    assert!(none.panels.is_empty() && none.card_types.is_empty());
}

/// A sound description of a workflow, `id`, with a setting, `frames`, which its panel binds.
fn workflow(id: &str) -> Value {
    let schema = json!({
        "type": "object",
        "properties": { "frames": { "type": "integer", "minimum": 1 } },
    });
    let settings = SettingsSchema::new(1, schema, json!({ "frames": 3 })).unwrap();
    let descriptor = WorkflowDescriptor::new(id, "A stack", Category::Capture, settings)
        .blurb("Takes a stack of frames.");
    let mut told = json!({ "descriptor": descriptor });
    told["descriptor"]["panel"]["elements"] = json!([
        { "kind": "integer", "property": "frames", "label": "Frames" },
        { "kind": "button", "action": "run", "label": "Run" },
    ]);
    told
}

/// A sound panel, `id`.
fn panel(id: &str) -> Value {
    json!({
        "id": id,
        "title": "Stack",
        "place": "tab",
        "thing": "stack",
        "panel": { "elements": [{ "kind": "integer", "property": "frames", "label": "Frames" }] },
    })
}

/// A sound card type, `name`.
fn card(name: &str) -> Value {
    json!({
        "name": name,
        "title": "Stack",
        "icon": "layers",
        "kinds": ["stack"],
        "workflow": "stack",
        "fields": [{ "label": "Frames", "value": { "from": "frames" } }],
        "viewer": { "type": "frames" },
    })
}

/// What is wrong with a description of `what`, beside no nodes.
fn refused(what: &str, told: Value) -> String {
    let mut description = json!({ "nodes": [] });
    description[what] = told;
    described(description).unwrap_err()
}

#[test]
fn a_workers_workflows_panels_and_card_types_are_taken_as_they_are_described() {
    let told = json!({
        "nodes": [node("fixture.add")],
        "workflows": [workflow("stack"), workflow("scan")],
        "panels": [panel("fixture.stack")],
        "card_types": [card("fixture.stack")],
    });
    let described = described(told.clone()).unwrap();
    let ids: Vec<&str> = described.workflows.iter().map(|w| w.id.as_str()).collect();
    assert_eq!(ids, ["stack", "scan"]);
    let back = serde_json::to_value(&described.workflows[0]).unwrap();
    assert_eq!(back, told["workflows"][0]["descriptor"]);
    assert_eq!(described.panels[0].id, "fixture.stack");
    assert_eq!(described.panels[0].thing, "stack");
    assert_eq!(described.card_types[0].name, "fixture.stack");
    assert_eq!(described.card_types[0].workflow.as_deref(), Some("stack"));
}

#[test]
fn a_workflow_the_host_wont_take_is_refused_saying_why() {
    let wrong = |told: Value| refused("workflows", json!([told]));
    let mut bad = workflow("Stack");
    assert_eq!(
        wrong(bad),
        "a workflow the host won't take: workflow `Stack`: id: `Stack` isn't a workflow's ID: it \
         starts with a lower-case letter"
    );
    bad = workflow("stack");
    bad["descriptor"]["blurb"] = json!(" ");
    assert_eq!(
        wrong(bad),
        "a workflow the host won't take: workflow `stack`: blurb: it is empty: say what the \
         workflow does"
    );
    bad = workflow("stack");
    bad["descriptor"]["panel"]["elements"][0]["property"] = json!("planes");
    assert!(
        wrong(bad).ends_with("panel: it binds `planes`, which isn't one of the settings (frames)"),
        "a panel that binds what isn't a setting"
    );
    // Its settings, as their constructor takes them, and as the registry checks them.
    bad = workflow("stack");
    bad["descriptor"]["settings"]["version"] = json!(0);
    assert_eq!(
        wrong(bad),
        "a workflow the host won't take: workflow `stack`: settings' versions start at 1"
    );
    bad = workflow("stack");
    bad["descriptor"]["settings"]["schema"] = json!(true);
    assert_eq!(
        wrong(bad),
        "a workflow the host won't take: workflow `stack`: settings' schema should be an object"
    );
    bad = workflow("stack");
    bad["descriptor"]["settings"]["version"] = json!(2);
    assert_eq!(
        wrong(bad),
        "a workflow the host won't take: workflow `stack`: settings at version 2 have \
         migrations wrong: none from version 1"
    );
    bad = workflow("stack");
    bad["descriptor"]["settings"]["defaults"]["frames"] = json!(0);
    let why = wrong(bad);
    assert!(
        why.starts_with(
            "a workflow the host won't take: workflow `stack`: the settings' defaults fail \
             their own schema: "
        ),
        "{why}"
    );
    assert_eq!(
        refused("workflows", json!([workflow("stack"), workflow("stack")])),
        "workflow `stack` twice"
    );
    for told in [
        json!({}),
        json!([{ "descriptor": { "id": "stack" } }]),
        json!(null),
    ] {
        let why = refused("workflows", told.clone());
        assert!(
            why.starts_with("its workflows in a way the host can't read: "),
            "{told}: {why}"
        );
    }
}

#[test]
fn a_panel_or_a_card_type_the_host_wont_take_is_refused_saying_why() {
    let mut bad = panel("Fixture Stack");
    bad["title"] = json!("");
    assert_eq!(
        refused("panels", json!([bad])),
        "a panel the host won't take: panel `Fixture Stack`: id: `Fixture Stack` isn't a \
         panel's ID: a lower-case letter, then lower-case letters, digits, `_`, `-` and `.`, at \
         most 64 of them; title: it is empty"
    );
    let mut bad = panel("fixture.stack");
    bad["panel"]["elements"][0]["kind"] = json!("dial");
    assert!(
        refused("panels", json!([bad])).starts_with("its panels in a way the host can't read: ")
    );
    assert_eq!(
        refused(
            "panels",
            json!([panel("fixture.stack"), panel("fixture.stack")])
        ),
        "panel `fixture.stack` twice"
    );
    let mut bad = card("fixture.stack");
    bad["kinds"] = json!([]);
    assert_eq!(
        refused("card_types", json!([bad])),
        "a card type the host won't take: card type \"fixture.stack\": it shows no kind of \
         dataset"
    );
    assert_eq!(
        refused("card_types", json!([card("stack")])),
        "a card type the host won't take: card type \"stack\": `stack` is a standard card \
         type's name, which no registered type may have: name it for its extension, as \
         `example.stack`"
    );
    let mut bad = card("fixture.stack");
    bad["viewer"] = json!({ "type": "hologram" });
    assert!(
        refused("card_types", json!([bad]))
            .starts_with("its card types in a way the host can't read: ")
    );
    assert_eq!(
        refused(
            "card_types",
            json!([card("fixture.stack"), card("fixture.stack")])
        ),
        "card type `fixture.stack` twice"
    );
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
