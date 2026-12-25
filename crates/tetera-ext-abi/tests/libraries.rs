//! The fixtures' libraries, loaded as the server loads them (P2.10): a library's nodes run in
//! a pipeline beside the stock nodes; and one that panics, one built for another ABI, one
//! without the symbol, one that isn't a library, and one that registers what its manifest
//! doesn't name, each refused with why, as the server goes on.
//!
//! **The libraries are built by the gates** before the tests, as a test never calls cargo:
//! [`library`] finds one in the test's own target folder, and fails its test, naming the
//! command that builds it, if it isn't there.
//!
//! Ported from Tetera's `tetera-ext/src/tests/libraries.rs`.

use serde_json::json;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tetera_compute::Compute;
use tetera_core::{ErrorKind, ManualClock};
use tetera_ext_abi::{Library, load};
use tetera_ext_api::{About, Provides, Registrar, extension};
use tetera_node_api::{Channels, Image, ProblemKind, Problems, Recipe, Table, Value, Version};
use tetera_pipeline::{Engine, Options, Plan};

/// The numbers fixture's extension.
const NUMBERS: &str = "org.example.numbers";

/// Its nodes, as its manifest would provide them.
const NODES: [&str; 6] = [
    "numbers.add",
    "numbers.fail",
    "numbers.panic",
    "numbers.scale",
    "numbers.sum",
    "numbers.tally",
];

/// The extension `id`, at 0.1.0, as its manifest says it.
fn about(id: &str) -> About {
    About::new(id, id, Version::new(0, 1, 0))
}

/// How many folders above the running test's are looked in for a library.
const ABOVE: usize = 5;

/// Fixture `name`'s library, as the gates build it before the tests, in the target folder
/// this test runs from. Its test fails, naming the command that builds it, if it isn't
/// built.
///
/// The workspace's libraries are in `target\<profile>`, and a test's binary below it: in
/// `build\<crate>\<hash>\out` as cargo lays the folder out now, in `deps` as it did before.
/// So a library is looked for in the running binary's folder and in each of the few above
/// it, as `tetera-testkit` looks for the server.
fn library(name: &str) -> PathBuf {
    let file = format!(
        "{}{}{}",
        std::env::consts::DLL_PREFIX,
        name.replace('-', "_"),
        std::env::consts::DLL_SUFFIX
    );
    let running = std::env::current_exe().expect("a test knows its own path");
    let folders = || running.ancestors().skip(1).take(ABOVE + 1);
    if let Some(found) = folders().map(|f| f.join(&file)).find(|path| path.is_file()) {
        return found;
    }
    // Where the build puts it: above the nearest `build` or `deps` folder.
    let profile = (folders())
        .find_map(|folder| match folder.file_name().and_then(OsStr::to_str) {
            Some("build" | "deps") => folder.parent(),
            _ => None,
        })
        .unwrap_or_else(|| running.parent().unwrap_or(Path::new(".")));
    let release = if profile.ends_with("release") {
        " --release"
    } else {
        ""
    };
    panic!(
        "{name}'s library isn't built, at {}: build it with `cargo build -p {name}{release}`, as \
         `cargo xtask gate quick` does before the tests",
        profile.join(file).display()
    );
}

#[test]
#[should_panic(expected = "build it with `cargo build -p ext-fixture-none`")]
fn a_test_whose_library_isnt_built_fails_naming_the_command_that_builds_it() {
    library("ext-fixture-none");
}

/// The numbers fixture's library, loaded.
fn numbers() -> Library {
    load(about(NUMBERS), &library("ext-fixture-numbers")).unwrap()
}

/// What a manifest provides: these nodes.
fn provides(nodes: &[&str]) -> Provides {
    Provides {
        nodes: nodes.iter().map(|&n| n.to_owned()).collect(),
        ..Provides::default()
    }
}

/// A registrar with the pipeline's stock nodes, and `library`, checked against its manifest
/// first, as the server installs it.
fn installed(library: &Library) -> Registrar {
    let mut registrar = Registrar::new();
    let stock = About::new(
        "tetera.pipeline",
        "The pipeline's glue",
        Version::new(0, 1, 0),
    );
    (registrar.install(&extension::from_fn(stock, tetera_pipeline::register))).unwrap();
    library.check(&provides(&NODES)).unwrap();
    registrar.install(library).unwrap();
    registrar
}

/// `recipe`, planned to run in a batch on the CPU with `registrar`'s nodes.
fn plan(registrar: &Registrar, recipe: serde_json::Value) -> Result<Plan, Problems> {
    let compute = Arc::new(Compute::cpu_only().expect("the CPU computes"));
    let engine = Engine::new(registrar.nodes().clone(), compute);
    let recipe = Recipe::from_json(&recipe.to_string()).expect("a recipe");
    engine.plan(&recipe, Options::batch(Arc::new(ManualClock::default())))
}

/// A recipe of one node, `node`, of `parameters`, fed the input `x`, its output `y`.
fn one(node: &str, parameters: serde_json::Value) -> serde_json::Value {
    json!({
        "name": "one node",
        "inputs": { "x": { "kind": "scalar" } },
        "nodes": [{ "id": "n", "node": node, "parameters": parameters, "inputs": { "x": "x" } }],
        "outputs": { "y": "n.y" }
    })
}

/// The inputs of a recipe of `one`.
fn x(x: f64) -> BTreeMap<String, Value> {
    BTreeMap::from([("x".to_owned(), Value::Scalar(x))])
}

#[test]
fn a_fixtures_nodes_run_in_a_pipeline_beside_the_stock_nodes() {
    let library = numbers();
    assert!(library.path().is_absolute());
    let ids: Vec<String> = (library.nodes().iter())
        .map(|d| format!("{} {}", d.id, d.version))
        .collect();
    assert_eq!(
        ids,
        [
            "numbers.add 1.0.0",
            "numbers.fail 1.0.0",
            "numbers.panic 1.0.0",
            "numbers.scale 1.0.0",
            "numbers.scale 2.0.0",
            "numbers.sum 1.0.0",
            "numbers.tally 1.0.0"
        ]
    );
    let registrar = installed(&library);
    // The stock node measures an image; the library's sum its table, then add, scale and
    // tally.
    let mut plan = plan(
        &registrar,
        json!({
            "name": "numbers beside the stock nodes",
            "inputs": {
                "frame": { "kind": "image", "channels": 1, "sample": "u8" },
                "x": { "kind": "scalar" }
            },
            "nodes": [
                { "id": "stats", "node": "tetera.statistics", "inputs": { "image": "frame" } },
                { "id": "sum", "node": "numbers.sum", "inputs": { "table": "stats.table" } },
                { "id": "add", "node": "numbers.add", "inputs": { "a": "sum.total", "b": "x" } },
                { "id": "scale", "node": "numbers.scale", "version": "^2",
                  "parameters": { "factor": 2, "offset": 1 }, "inputs": { "x": "add.sum" } },
                { "id": "tally", "node": "numbers.tally", "inputs": { "x": "scale.y" } }
            ],
            "outputs": {
                "summary": "sum.summary",
                "y": "scale.y",
                "count": "tally.count",
                "total": "tally.total"
            }
        }),
    )
    .unwrap();
    let frame = Value::from(Image::filled(4, 3, Channels::One, 7_u8).unwrap());
    let inputs = BTreeMap::from([
        ("frame".to_owned(), frame),
        ("x".to_owned(), Value::Scalar(0.5)),
    ]);
    let run = plan.run(inputs.clone()).unwrap();
    // 12 pixels; and 12 + 0.5, scaled by 2, moved by 1.
    let summary: Table = serde_json::from_value(json!({
        "count": 1,
        "names": "pixels",
        "skipped": "mean, std, min, max"
    }))
    .unwrap();
    assert_eq!(run.outputs["summary"], Value::Table(summary));
    assert_eq!(run.outputs["y"], Value::Scalar(26.0));
    assert_eq!(run.outputs["count"], Value::Scalar(1.0));
    // The step's state, kept across the runs of its plan.
    let again = plan.run(inputs).unwrap();
    assert_eq!(again.outputs["count"], Value::Scalar(2.0));
    assert_eq!(again.outputs["total"], Value::Scalar(52.0));
}

#[test]
fn a_parameter_a_library_refuses_is_placed_in_the_recipe_as_a_stock_nodes_is() {
    let registrar = installed(&numbers());
    for (parameters, why) in [
        (json!({ "factor": 0 }), "a factor of 0 loses the number"),
        (json!({ "factor": "two" }), ""),
    ] {
        let problems = plan(&registrar, one("numbers.scale", parameters))
            .err()
            .unwrap();
        let [problem] = problems.problems.as_slice() else {
            panic!("{problems}")
        };
        assert_eq!(problem.path, "/nodes/0/parameters/factor", "{problem}");
        assert_eq!(problem.kind, ProblemKind::Parameters);
        assert!(problem.message.contains(why), "{problem}");
    }
    // One the library's schema refuses, without asking it.
    let problems = plan(&registrar, one("numbers.scale", json!({ "by": 2 })))
        .err()
        .unwrap();
    assert!(
        problems
            .problems
            .iter()
            .all(|p| p.kind == ProblemKind::Parameters)
    );
}

#[test]
fn a_librarys_failure_or_panic_fails_its_run_and_the_server_goes_on() {
    let registrar = installed(&numbers());
    let mut fails = plan(&registrar, one("numbers.fail", json!({}))).unwrap();
    let e = fails.run(x(1.0)).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Busy);
    assert!(
        e.to_string()
            .ends_with("failing: the fixture fails on purpose"),
        "{e}"
    );

    let mut panics = plan(&registrar, one("numbers.panic", json!({}))).unwrap();
    for _ in 0..2 {
        let e = panics.run(x(1.0)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Internal);
        assert!(
            e.to_string()
                .ends_with("it panicked: a fixture's step panics"),
            "{e}"
        );
    }
    let problems = plan(&registrar, one("numbers.panic", json!({ "in": "prepare" })));
    let problems = problems.err().unwrap();
    assert_eq!(problems.problems[0].path, "/nodes/0/parameters");
    assert!(
        (problems.problems[0].message).contains("it panicked: a fixture's prepare panics"),
        "{problems}"
    );
    // One whose step panics as it drops: run, then dropped with its plan, the panic caught.
    let mut drops = plan(&registrar, one("numbers.panic", json!({ "in": "drop" }))).unwrap();
    assert_eq!(drops.run(x(3.0)).unwrap().outputs["y"], Value::Scalar(3.0));
    drop(drops);
    drop(panics);

    // And the server goes on: the same library's nodes, and the stock nodes, run.
    let mut add = plan(
        &registrar,
        json!({
            "name": "after",
            "inputs": { "x": { "kind": "scalar" } },
            "nodes": [{ "id": "add", "node": "numbers.add", "inputs": { "a": "x", "b": "x" } }],
            "outputs": { "y": "add.sum" }
        }),
    )
    .unwrap();
    assert_eq!(add.run(x(2.0)).unwrap().outputs["y"], Value::Scalar(4.0));
}

#[test]
fn a_library_loaded_again_is_the_one_loaded_already() {
    let (first, second) = (numbers(), numbers());
    assert_eq!(first.nodes(), second.nodes());
    for library in [&first, &second] {
        let registrar = installed(library);
        let mut scale = plan(&registrar, one("numbers.scale", json!({ "factor": 3 }))).unwrap();
        assert_eq!(scale.run(x(2.0)).unwrap().outputs["y"], Value::Scalar(6.0));
    }
}

#[test]
fn a_library_that_registers_what_its_manifest_doesnt_name_is_refused_naming_both() {
    let library = numbers();
    let short = library.check(&provides(&NODES[1..])).unwrap_err();
    assert_eq!(short.kind(), ErrorKind::InvalidArgument);
    let said = short.to_string();
    assert!(
        said.starts_with("extension `org.example.numbers`'s library `"),
        "{said}"
    );
    assert!(
        said.ends_with(
            r#"ext_fixture_numbers.dll` doesn't register what its manifest provides: it registers nodes ["numbers.add", "numbers.fail", "numbers.panic", "numbers.scale", "numbers.sum", "numbers.tally"], and its manifest provides ["numbers.fail", "numbers.panic", "numbers.scale", "numbers.sum", "numbers.tally"]"#
        ),
        "{said}"
    );
    let more = Provides {
        panels: vec!["numbers.panel".into()],
        ..provides(&NODES)
    };
    let e = library.check(&more).unwrap_err().to_string();
    assert!(
        e.ends_with(r#"it registers panels [], and its manifest provides ["numbers.panel"]"#),
        "{e}"
    );
    // Not installed, and the server goes on: the next library is.
    let mut registrar = Registrar::new();
    assert!(
        registrar
            .nodes()
            .get("numbers.add", &Version::new(1, 0, 0))
            .is_none()
    );
    registrar.install(&numbers()).unwrap();
    assert!(
        registrar
            .nodes()
            .get("numbers.add", &Version::new(1, 0, 0))
            .is_some()
    );
}

#[test]
fn a_library_that_says_it_is_another_extension_is_refused() {
    let path = library("ext-fixture-numbers");
    let other = load(about("org.example.other"), &path).unwrap_err();
    assert_eq!(other.kind(), ErrorKind::InvalidArgument);
    assert!(
        other.to_string().ends_with(
            "says it is `org.example.numbers` 0.1.0, and its manifest says `org.example.other` \
             0.1.0"
        ),
        "{other}"
    );
    let later = About::new(NUMBERS, "Numbers", Version::new(0, 2, 0));
    let later = load(later, &path).unwrap_err().to_string();
    assert!(
        later.ends_with("and its manifest says `org.example.numbers` 0.2.0"),
        "{later}"
    );
}

#[test]
fn a_library_built_for_another_abi_is_refused_before_anything_else_of_it_is_read() {
    let path = library("ext-fixture-abi2");
    let e = load(about("org.example.abi2"), &path).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.to_string(),
        format!(
            "extension `org.example.abi2`'s library `{}` is built for ABI 2, and this Tetera \
             loads ABI 1",
            path.display()
        )
    );
}

#[test]
fn a_library_whose_register_panics_is_refused_saying_so_and_the_server_goes_on() {
    let path = library("ext-fixture-panics");
    for _ in 0..2 {
        let e = load(about("org.example.panics"), &path).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Internal);
        let said = e.to_string();
        assert!(
            said.ends_with(
                "can't describe itself: extension `org.example.panics` is refused: it panicked \
                 as it registered: a fixture's register panics"
            ),
            "{said}"
        );
    }
    let registrar = installed(&numbers());
    let mut add = plan(&registrar, one("numbers.scale", json!({ "factor": 1 }))).unwrap();
    assert_eq!(add.run(x(5.0)).unwrap().outputs["y"], Value::Scalar(5.0));
}

#[test]
fn a_library_without_the_symbol_or_that_isnt_one_is_refused() {
    let bare = load(about("org.example.bare"), &library("ext-fixture-bare")).unwrap_err();
    assert_eq!(bare.kind(), ErrorKind::InvalidArgument);
    assert!(
        bare.to_string().ends_with("has no `tetera_extension`"),
        "{bare}"
    );

    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tetera-ext-abi");
    std::fs::create_dir_all(&folder).unwrap();
    let text = folder.join("text.dll");
    std::fs::write(&text, "a library this isn't").unwrap();
    let e = load(about("org.example.text"), &text).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert!(e.to_string().contains("can't be loaded: "), "{e}");

    let missing = folder.join("missing.dll");
    let e = load(about("org.example.missing"), &missing).unwrap_err();
    assert!(e.to_string().contains("can't be loaded: "), "{e}");
}

#[test]
fn a_library_alone_in_its_folder_finds_the_systems_dlls() {
    // A package's folder holds its library alone; what it needs beyond it, Windows' own and
    // the C runtime, is in the system's folder, where the search looks.
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tetera-ext-abi-alone");
    std::fs::create_dir_all(&folder).unwrap();
    let alone = folder.join("ext_fixture_numbers.dll");
    std::fs::copy(library("ext-fixture-numbers"), &alone).unwrap();
    let library = load(about(NUMBERS), &alone).unwrap();
    assert_eq!(library.path(), alone);
    let registrar = installed(&library);
    let mut scale = plan(&registrar, one("numbers.scale", json!({ "factor": 2 }))).unwrap();
    assert_eq!(scale.run(x(4.0)).unwrap().outputs["y"], Value::Scalar(8.0));
}
