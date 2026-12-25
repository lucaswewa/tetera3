//! A real library through a package, as the server loads one (P2.10's fixture
//! `ext-fixture-numbers`): one whose manifest provides what it registers is loaded, its nodes
//! in the registry; one whose manifest provides other than it registers is refused, with
//! `Library::check`'s words, and the server goes on.
//!
//! **The library is built by the gates** before the tests, as a test never calls cargo:
//! [`library`] finds it in the test's own target folder, as P2.10's
//! `crates/tetera-ext-abi/tests/libraries.rs` does, and fails its test, naming the command
//! that builds it, if it isn't there.

use super::installed::{install, names};
use crate::{Extensions, Outcome, Settings, Writer, load};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Clock, ManualClock};
use tetera_ext_python::Python;

/// The numbers fixture's extension, at 0.1.0.
const NUMBERS: &str = "org.example.numbers";

/// The nodes its library registers.
const NODES: [&str; 6] = [
    "numbers.add",
    "numbers.fail",
    "numbers.panic",
    "numbers.scale",
    "numbers.sum",
    "numbers.tally",
];

/// How many folders above the running test's are looked in for a library.
const ABOVE: usize = 5;

/// Fixture `name`'s library, as the gates build it before the tests, in the target folder
/// this test runs from: in the running binary's folder or one of the few above it, as cargo
/// lays them out. Its test fails, naming the command that builds it, if it isn't built.
/// Ported from P2.10's `crates/tetera-ext-abi/tests/libraries.rs`.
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

/// The packages' folder of the test `test`, in the target folder beside the fixture's
/// library. A library loaded is never unloaded, and Windows won't delete a DLL a process has
/// loaded, so the folder outlives its test, and the test's next run clears it first.
fn root(test: &str) -> PathBuf {
    let built = library("ext-fixture-numbers");
    let folder = (built.parent().expect("a library is in a folder"))
        .join("tetera-ext-host-tests")
        .join(test);
    if folder.exists() {
        fs::remove_dir_all(&folder).unwrap_or_else(|e| {
            panic!(
                "{}, left by an earlier run, can't be cleared: {e}",
                folder.display()
            );
        });
    }
    folder.join("extensions")
}

/// The numbers fixture's package, its manifest providing the nodes `nodes`.
fn package(nodes: &[&str]) -> Vec<u8> {
    let manifest = format!(
        r#"[extension]
id = "{NUMBERS}"
name = "Numbers"
publisher = "Example"
version = "0.1.0"
license = "MIT OR Apache-2.0"
description = "Nodes on numbers and tables, run across ABI 1."
extension_api = "^1.0.0-alpha.2"

[extension.provides]
nodes = {nodes:?}

[rust]
library = "lib/ext_fixture_numbers.dll"
"#
    );
    let library = fs::read(library("ext-fixture-numbers")).unwrap();
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", manifest.as_bytes())
        .unwrap()
        .file("lib/ext_fixture_numbers.dll", &library)
        .unwrap();
    writer.finish().unwrap()
}

/// A start of the server's on the packages in `root`, installed at an earlier one: the
/// packages loaded through the kickoff's loaders, and the registrar they were installed by.
fn start(root: &Path, packages: impl IntoIterator<Item = Vec<u8>>) -> (Arc<Extensions>, Registrar) {
    let earlier = Extensions::open(root).unwrap();
    for bytes in packages {
        install(&earlier, bytes);
    }
    drop(earlier);
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let environments = root.with_file_name("python");
    let python = Python::new(
        &tetera_ext_python::Settings::default(),
        &environments,
        clock,
    );
    let mut registrar = Registrar::new();
    let extensions = load(&Settings::default(), root, &python, &mut registrar).unwrap();
    (extensions, registrar)
}

#[test]
fn a_library_that_registers_what_its_manifest_provides_is_loaded_its_nodes_in_the_registry() {
    let root = root("a-library-that-registers-what-its-manifest-provides");
    let (extensions, registrar) = start(&root, [package(&NODES)]);
    let planned = extensions.plan().get(NUMBERS).unwrap();
    assert_eq!(
        planned.outcome,
        Outcome::Load,
        "{}",
        planned.outcome.words()
    );
    assert_eq!(extensions.loaded(), 1);
    let ids: Vec<_> = registrar
        .extensions()
        .iter()
        .map(|a| a.id.as_str())
        .collect();
    assert_eq!(ids, [NUMBERS]);
    // Each of its nodes, `numbers.scale` at two versions, registered by its extension.
    let mut nodes: Vec<(&str, String, &str)> = (registrar.nodes().iter())
        .map(|(id, version, registered)| (id, version.to_string(), registered.by.as_str()))
        .collect();
    nodes.sort();
    let scale = |version: &str| ("numbers.scale", version.to_owned(), NUMBERS);
    assert_eq!(nodes.len(), 7, "{nodes:?}");
    assert!(
        nodes.contains(&scale("1.0.0")) && nodes.contains(&scale("2.0.0")),
        "{nodes:?}"
    );
    let mut named: Vec<&str> = nodes.iter().map(|(id, _, _)| *id).collect();
    named.dedup();
    assert_eq!(named, NODES);
    assert!(nodes.iter().all(|(_, _, by)| *by == NUMBERS), "{nodes:?}");
    // Unpacked in its version's folder, which its library is loaded from.
    let installed = root.join(NUMBERS).join("0.1.0");
    assert_eq!(names(&installed), ["lib", "manifest.toml"]);
    assert!(extensions.pending().unwrap().is_empty());
}

#[test]
fn a_library_that_registers_other_than_its_manifest_provides_is_refused_with_why() {
    let root = root("a-library-that-registers-other-than-its-manifest-provides");
    // Its manifest leaves out a node its library registers, and names one it doesn't.
    let mut nodes = NODES[1..].to_vec();
    nodes.push("numbers.divide");
    let (extensions, registrar) = start(&root, [package(&nodes)]);
    match &extensions.plan().get(NUMBERS).unwrap().outcome {
        Outcome::Refused { by: None, why } => {
            // `Library::check`'s words, each list in order.
            nodes.sort_unstable();
            let differs = format!(
                "doesn't register what its manifest provides: it registers nodes {NODES:?}, and \
                 its manifest provides {nodes:?}"
            );
            assert!(why.contains(&differs), "{why}");
            assert!(
                why.contains(&format!("extension `{NUMBERS}`'s library")),
                "{why}"
            );
        }
        other => panic!("{other:?}"),
    }
    // Nothing of it is installed, and the server goes on; it stays, for the next start.
    assert!(registrar.extensions().is_empty());
    assert!(registrar.nodes().is_empty());
    assert_eq!(extensions.loaded(), 0);
    assert_eq!(extensions.installed(), 1);
    assert!(extensions.pending().unwrap().is_empty());
}
