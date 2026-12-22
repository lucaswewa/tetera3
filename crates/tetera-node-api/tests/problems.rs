//! A recipe with each kind of problem, each said with its JSON path, once.

mod common;

use common::*;
use std::collections::BTreeSet;
use tetera_node_api::{Problem, ProblemKind, Problems, Target, check};

use ProblemKind as K;

/// Every problem `text` has on `target`, as its path, its kind and its message.
fn problems(text: &str, target: Target) -> Vec<(String, ProblemKind, String)> {
    let (nodes, _) = catalog();
    let found = check(&recipe(text), &nodes, target).unwrap_err().problems;
    found
        .into_iter()
        .map(|p| (p.path, p.kind, p.message))
        .collect()
}

/// A recipe of one input, `x`, a scalar; `nodes`; and `outputs`.
fn with(nodes: &str, outputs: &str) -> String {
    format!(
        r#"{{"name": "r", "inputs": {{"x": {{"kind": "scalar"}}}}, "nodes": [{nodes}], "outputs": {{{outputs}}}}}"#
    )
}

const ADD: &str = r#"{"id": "a", "node": "toy.add", "inputs": {"a": "x", "b": "x"}}"#;

type Case<'a> = (String, Target, &'a [(&'a str, ProblemKind, &'a str)]);

fn cases() -> Vec<Case<'static>> {
    let batch = Target::batch();
    vec![
        (
            with(r#"{"id": "a", "node": "toy.ad"}"#, r#""o": "a.sum""#),
            batch,
            &[("/nodes/0/node", K::UnknownNode, "node `a`: no node `toy.ad` is registered")],
        ),
        (
            with(r#"{"id": "a", "node": "toy.add", "version": "^3"}"#, r#""o": "a.sum""#),
            batch,
            &[(
                "/nodes/0/version",
                K::NoVersion,
                "node `a`: `toy.add` has no version `^3`; it has `1.0.0`, `1.2.0` and `2.0.0`",
            )],
        ),
        (
            with(r#"{"id": "d", "node": "toy.deconvolve", "inputs": {"image": "x"}}"#, r#""o": "d.image""#),
            batch,
            &[
                ("/nodes/0/node", K::NeedsGpu, "node `d`: `toy.deconvolve` runs on a GPU alone, and there is none"),
                ("/nodes/0/inputs/image", K::WrongType, "node `d`, input `image`: it takes an image, but `x` gives a scalar"),
            ],
        ),
        (
            with(r#"{"id": "d", "node": "toy.deconvolve", "inputs": {"image": "x"}}"#, r#""o": "d.image""#),
            Target::live().with_gpu(),
            &[
                ("/nodes/0/node", K::NotLive, "node `d`: `toy.deconvolve` may not run live"),
                ("/nodes/0/inputs/image", K::WrongType, "node `d`, input `image`: it takes an image, but `x` gives a scalar"),
            ],
        ),
        (
            with(r#"{"id": "a", "node": "toy.add", "inputs": {"a": "x"}}"#, r#""o": "a.sum""#),
            batch,
            &[("/nodes/0/inputs/b", K::Unfed, "node `a`, input `b`: nothing feeds it")],
        ),
        (
            with(r#"{"id": "a", "node": "toy.add", "inputs": {"a": "x", "b": "x", "c": "x"}}"#, r#""o": "a.sum""#),
            batch,
            &[(
                "/nodes/0/inputs/c",
                K::UnknownPort,
                "node `a`, input `c`: `toy.add` has no such input; its inputs are `a` and `b`",
            )],
        ),
        (
            with(r#"{"id": "a", "node": "toy.add", "inputs": {"a": "x", "b": "z"}}"#, r#""o": "a.sum""#),
            batch,
            &[(
                "/nodes/0/inputs/b",
                K::BadReference,
                "node `a`, input `b`: `z` is no input of the recipe; its inputs are `x`",
            )],
        ),
        (
            with(r#"{"id": "a", "node": "toy.add", "inputs": {"a": "x", "b": "q.sum"}}"#, r#""o": "a.sum""#),
            batch,
            &[("/nodes/0/inputs/b", K::BadReference, "node `a`, input `b`: `q.sum` names no node of the recipe")],
        ),
        (
            with(&format!(r#"{ADD}, {{"id": "b", "node": "toy.add", "inputs": {{"a": "a.total", "b": "x"}}}}"#), r#""o": "b.sum""#),
            batch,
            &[(
                "/nodes/1/inputs/a",
                K::BadReference,
                "node `b`, input `a`: `a` has no output `total`; its outputs are `sum`",
            )],
        ),
        (
            with(r#"{"id": "a", "node": "toy.add", "parameters": {"offset": "big"}, "inputs": {"a": "x", "b": "x"}}"#, r#""o": "a.sum""#),
            batch,
            &[("/nodes/0/parameters/offset", K::Parameters, "node `a`, parameters at `/offset`: it is a string, not a number")],
        ),
        (
            r#"{"name": "r", "inputs": {"f": {"kind": "image", "channels": 1, "sample": "u8"}},
                "nodes": [{"id": "l", "node": "toy.levels", "parameters": {"black": 0, "white": 0, "curve": "log", "depth": 3}, "inputs": {"image": "f"}},
                          {"id": "m", "node": "toy.levels", "parameters": {"black": 9, "white": 5}, "inputs": {"image": "f"}},
                          {"id": "n", "node": "toy.levels", "parameters": {"black": -1}, "inputs": {"image": "f"}}],
                "outputs": {"l": "l.image", "m": "m.image", "n": "n.image"}}"#
                .to_string(),
            batch,
            &[
                ("/nodes/0/parameters/white", K::Parameters, "node `l`, parameters at `/white`: it is 0, less than its least, 1"),
                ("/nodes/0/parameters/curve", K::Parameters, r#"node `l`, parameters at `/curve`: it is "log", not `"linear"` or `"srgb"`"#),
                ("/nodes/0/parameters/depth", K::Parameters, "node `l`, parameters at `/depth`: `depth` isn't one it takes: `black`, `curve` or `white`"),
                ("/nodes/1/parameters/white", K::Parameters, "node `m`, parameters at `/white`: the white level must be above the black"),
                ("/nodes/2/parameters/white", K::Parameters, "node `n`, parameters at `/white`: it is missing"),
                ("/nodes/2/parameters/black", K::Parameters, "node `n`, parameters at `/black`: it is -1, less than its least, 0"),
            ],
        ),
        (
            r#"{"name": "r", "inputs": {"x": {"kind": "scalar"}, "f": {"kind": "image", "channels": 1, "sample": "u8"}},
                "nodes": [{"id": "s", "node": "toy.mean", "inputs": {"image": "f"}},
                          {"id": "a", "node": "toy.add", "inputs": {"a": "s.size", "b": "f"}}],
                "outputs": {"o": "a.sum"}}"#
                .to_string(),
            batch,
            &[
                ("/nodes/1/inputs/a", K::WrongType, "node `a`, input `a`: it takes a scalar, but `s.size` gives a table"),
                ("/nodes/1/inputs/b", K::WrongType, "node `a`, input `b`: it takes a scalar, but `f` gives an image of 1 channel of u8"),
            ],
        ),
        (
            with(
                r#"{"id": "a", "node": "toy.add", "inputs": {"a": "c.sum", "b": "x"}},
                   {"id": "b", "node": "toy.add", "inputs": {"a": "a.sum", "b": "x"}},
                   {"id": "c", "node": "toy.add", "inputs": {"a": "b.sum", "b": "x"}},
                   {"id": "d", "node": "toy.add", "inputs": {"a": "c.sum", "b": "x"}}"#,
                r#""o": "d.sum""#,
            ),
            batch,
            &[("/nodes/0", K::Cycle, "the recipe: its nodes `a` → `b` → `c` → `a` form a cycle")],
        ),
        (
            with(r#"{"id": "d", "node": "toy.add", "inputs": {"a": "x", "b": "x"}}, {"id": "a", "node": "toy.add", "inputs": {"a": "a.sum", "b": "x"}}"#, r#""o": "a.sum""#),
            batch,
            &[("/nodes/1", K::Cycle, "the recipe: its nodes `a` → `a` form a cycle")],
        ),
        (
            with(&format!("{ADD}, {ADD}"), r#""o": "a.sum""#),
            batch,
            &[("/nodes/1/id", K::DuplicateName, "node `a`: another node has this id")],
        ),
        (
            with(
                r#"{"id": "x", "node": "toy.add", "inputs": {"a": "x", "b": "x"}},
                   {"id": "a.b", "node": "toy.add", "inputs": {"a": "x", "b": "x"}},
                   {"id": "", "node": "toy.add", "inputs": {"a": "x", "b": "x"}}"#,
                r#""o": "x.sum""#,
            ),
            batch,
            &[
                ("/nodes/0/id", K::DuplicateName, "node `x`: the recipe has an input of this name"),
                ("/nodes/1/id", K::BadName, "node `a.b`: an id can't be empty or hold a `.`"),
                ("/nodes/2/id", K::BadName, "node ``: an id can't be empty or hold a `.`"),
            ],
        ),
        (
            r#"{"name": "r", "inputs": {"x.y": {"kind": "scalar"}, "f": {"kind": "image", "sample": "u8"}, "a/b~c": {"kind": "image"}},
                "nodes": [], "outputs": {}}"#
                .to_string(),
            batch,
            &[
                ("/inputs/a~1b~0c", K::OpenType, "input `a/b~c`: an image leaves its channels or sample type open"),
                ("/inputs/f", K::OpenType, "input `f`: an image of u8 leaves its channels or sample type open"),
                ("/inputs/x.y", K::BadName, "input `x.y`: a name can't be empty or hold a `.`"),
                ("/outputs", K::NoOutputs, "the recipe: it gives no outputs"),
            ],
        ),
        (
            with(ADD, r#""o": "x", "p": "a.total", "q": "b.sum""#),
            batch,
            &[
                ("/outputs/o", K::BadReference, "output `o`: `x` is an input; an output comes from a node, `node.port`"),
                ("/outputs/p", K::BadReference, "output `p`: `a` has no output `total`; its outputs are `sum`"),
                ("/outputs/q", K::BadReference, "output `q`: `b.sum` names no node of the recipe"),
            ],
        ),
    ]
}

#[test]
fn each_kind_of_problem_is_said_with_its_path() {
    for (text, target, expected) in cases() {
        let expected: Vec<(String, ProblemKind, String)> = expected
            .iter()
            .map(|(p, k, m)| (p.to_string(), *k, m.to_string()))
            .collect();
        assert_eq!(problems(&text, target), expected, "{text}");
    }
}

#[test]
fn every_kind_of_problem_has_a_case() {
    let seen: BTreeSet<String> = cases()
        .iter()
        .flat_map(|(_, _, expected)| expected.iter().map(|(_, k, _)| format!("{k:?}")))
        .collect();
    let all: BTreeSet<String> = ProblemKind::ALL.iter().map(|k| format!("{k:?}")).collect();
    assert_eq!(seen, all);
}

#[test]
fn a_problem_is_said_once_not_again_downstream() {
    // `a`'s node is unknown, so `b`, fed by it, isn't reported; `c`'s input is the wrong
    // type, so `d`, fed by `c`, isn't checked against an unknown type either. `e`'s
    // parameters are wrong, yet what it gives is known, so `g` is checked and passes.
    let text = r#"{"name": "r", "inputs": {"x": {"kind": "scalar"}, "f": {"kind": "image", "channels": 1, "sample": "u8"}},
        "nodes": [{"id": "a", "node": "toy.nothing"},
                  {"id": "b", "node": "toy.add", "inputs": {"a": "a.sum", "b": "x"}},
                  {"id": "c", "node": "toy.add", "inputs": {"a": "f", "b": "x"}},
                  {"id": "d", "node": "toy.mean", "inputs": {"image": "c.sum"}},
                  {"id": "e", "node": "toy.add", "parameters": {"offset": []}, "inputs": {"a": "x", "b": "x"}},
                  {"id": "g", "node": "toy.add", "inputs": {"a": "e.sum", "b": "x"}}],
        "outputs": {"o": "b.sum", "p": "a.sum", "q": "g.sum", "r": "d.mean"}}"#;
    let messages: Vec<String> = problems(text, Target::batch())
        .into_iter()
        .map(|p| p.2)
        .collect();
    assert_eq!(
        messages,
        [
            "node `a`: no node `toy.nothing` is registered",
            "node `e`, parameters at `/offset`: it is an array, not a number",
            "node `c`, input `a`: it takes a scalar, but `f` gives an image of 1 channel of u8",
        ]
    );
}

#[test]
fn every_problem_is_found_at_once() {
    // One recipe with a problem in each place, every one of them told.
    let text = r#"{"name": "r",
        "inputs": {"x": {"kind": "scalar"}, "f": {"kind": "image", "sample": "u8"}},
        "nodes": [{"id": "a", "node": "toy.ad"},
                  {"id": "b", "node": "toy.add", "inputs": {"a": "x", "c": "x"}},
                  {"id": "c", "node": "toy.add", "parameters": {"offset": "big"}, "inputs": {"a": "x", "b": "x"}},
                  {"id": "g", "node": "toy.add", "inputs": {"a": "g.sum", "b": "x"}}],
        "outputs": {"o": "x"}}"#;
    let paths: Vec<String> = problems(text, Target::batch())
        .into_iter()
        .map(|p| p.0)
        .collect();
    assert_eq!(
        paths,
        [
            "/inputs/f",
            "/nodes/0/node",
            "/nodes/1/inputs/c",
            "/nodes/2/parameters/offset",
            "/nodes/1/inputs/b",
            "/nodes/3",
            "/outputs/o",
        ]
    );
}

#[test]
fn all_the_problems_make_one_error() {
    let (nodes, _) = catalog();
    let one = r#"{"name": "single", "nodes": [{"id": "a", "node": "toy.ad"}], "outputs": {"o": "a.sum"}}"#;
    let err: tetera_core::Error = check(&recipe(one), &nodes, Target::batch())
        .unwrap_err()
        .into();
    assert_eq!(err.kind(), tetera_core::ErrorKind::InvalidArgument);
    assert_eq!(
        err.to_string(),
        "recipe `single` has 1 problem: node `a`: no node `toy.ad` is registered"
    );
    let source = std::error::Error::source(&err).unwrap();
    let problems = source
        .downcast_ref::<Problems>()
        .expect("the problems, by structure");
    assert_eq!(problems.problems.len(), 1);
    let two = r#"{"name": "double", "nodes": [{"id": "a", "node": "toy.ad"}], "outputs": {}}"#;
    let err = check(&recipe(two), &nodes, Target::batch()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "recipe `double` has 2 problems: the recipe: it gives no outputs; node `a`: no node `toy.ad` is registered"
    );
}

#[test]
fn a_problem_reads_as_json_for_the_app() {
    let problem = Problem {
        path: "/nodes/0/inputs/b".into(),
        kind: ProblemKind::Unfed,
        message: "node `a`, input `b`: nothing feeds it".into(),
    };
    let json = serde_json::to_value(&problem).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"path": "/nodes/0/inputs/b", "kind": "unfed", "message": "node `a`, input `b`: nothing feeds it"})
    );
    assert_eq!(serde_json::from_value::<Problem>(json).unwrap(), problem);
    assert_eq!(problem.to_string(), problem.message);
}

#[test]
fn a_problem_s_path_points_into_the_recipe_s_json() {
    // Each path, followed in the recipe's own JSON, finds what it names, or the object a
    // missing member would be in.
    for (text, target, expected) in cases() {
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        for (path, _, _) in expected {
            let found = json.pointer(path).is_some();
            let parent = &path[..path.rfind('/').unwrap_or(0)];
            assert!(found || json.pointer(parent).is_some(), "{path} in {text}");
        }
        let _ = target;
    }
}
