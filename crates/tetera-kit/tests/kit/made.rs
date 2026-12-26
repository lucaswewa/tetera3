//! New extensions, from each template: in a group folder of a workspace's `extensions`, their
//! names filled in from the ID; and what can't be made, which leaves nothing.

use super::{Scratch, files};
use std::fs;
use tetera_ext_host::Manifest;
use tetera_kit::create::{Names, PLACEHOLDERS, workspace_of};
use tetera_kit::{Template, create};

/// Every template.
const TEMPLATES: [Template; 3] = [Template::Rust, Template::Python, Template::PythonWorkflow];

#[test]
fn an_extensions_names_come_from_its_id() {
    let names = Names::of(Template::Rust, "org.example.my-scan", "mine");
    assert_eq!(names.folder, "ext-my-scan");
    assert_eq!(names.module, "ext_my_scan");
    assert_eq!(names.node, "example.my_scan");
    assert_eq!(names.workflow, "example_my_scan");
    assert_eq!(names.name, "My scan");
    assert_eq!(names.publisher, "Example");
    assert_eq!(names.group, "mine");
    assert_eq!(names.api, tetera_ext_api::version::compatible().to_string());
    // A Python one's folder is a Python package's; the organisation is the second label.
    let names = Names::of(Template::Python, "com.my-lab.cells.count", "lab");
    assert_eq!(names.folder, "py-count");
    assert_eq!(names.node, "cells.count");
    assert_eq!(names.publisher, "My lab");
    assert_eq!(
        Names::of(Template::Python, "example.mine", "").publisher,
        "Example"
    );
}

#[test]
fn a_new_extension_is_filled_in_and_its_manifest_is_one_the_server_takes() {
    let scratch = Scratch::new();
    for (template, id) in TEMPLATES
        .into_iter()
        .zip(["org.example.a", "org.example.b-c", "d.e"])
    {
        let folder = create(template, id, &scratch.group("mine")).unwrap();
        let made = files(&folder);
        assert!(!made.is_empty());
        for (path, bytes) in &made {
            let text = String::from_utf8(bytes.clone()).unwrap();
            for name in PLACEHOLDERS {
                assert!(
                    !text.contains(name),
                    "{name} in {}",
                    folder.join(path).display()
                );
                assert!(!path.contains(name), "{name} in {path}");
            }
            assert!(!text.contains('\r'), "{path} is LF");
        }
        let manifest = fs::read_to_string(folder.join("manifest.toml")).unwrap();
        let manifest = Manifest::parse(&manifest).unwrap();
        assert_eq!(manifest.id(), id);
        let names = Names::of(template, id, "mine");
        let provides = &manifest.extension.provides;
        match template {
            Template::Rust => {
                assert_eq!(provides.nodes, [names.node.as_str()]);
                assert_eq!(provides.workflows, [names.workflow.as_str()]);
                assert!(folder.join("src").join("lib.rs").is_file());
            }
            Template::Python => {
                assert_eq!(provides.nodes, [names.node.as_str()]);
                assert!(folder.join(format!("{}.py", names.module)).is_file());
            }
            Template::PythonWorkflow => {
                assert_eq!(provides.workflows, [names.workflow.as_str()]);
                let test = format!("test_{}.py", names.module);
                assert!(folder.join("tests").join(test).is_file());
            }
        }
        assert_eq!(folder, scratch.group("mine").join(&names.folder));
    }
}

#[test]
fn a_group_folder_that_isnt_there_is_made() {
    let scratch = Scratch::new();
    let into = scratch.group("new");
    let folder = create(Template::Python, "org.example.mine", &into).unwrap();
    assert_eq!(folder, into.join("py-mine"));
    assert!(folder.join("uv.lock").is_file());
}

#[test]
fn what_cant_be_made_leaves_nothing() {
    let scratch = Scratch::new();
    let into = scratch.group("mine");
    for id in [
        "mine",
        "org.example.Mine",
        "org.example.",
        "org..mine",
        "",
        "org.example.a/b",
        "org.example.-a",
    ] {
        for template in TEMPLATES {
            let why = create(template, id, &into).unwrap_err();
            assert!(
                why.starts_with(&format!("`{id}` won't do: ")),
                "{id}: {why}"
            );
        }
    }
    // A name the server would refuse, though the ID is one: a workflow's ID starts with a
    // letter.
    let why = create(Template::PythonWorkflow, "org.9.lives", &into).unwrap_err();
    assert!(why.contains("9_lives"), "{why}");
    assert_eq!(fs::read_dir(&into).unwrap().count(), 0, "nothing made");

    // A folder that is there.
    let there = into.join("ext-mine");
    fs::create_dir(&there).unwrap();
    fs::write(there.join("kept.txt"), "kept").unwrap();
    let why = create(Template::Rust, "org.example.mine", &into).unwrap_err();
    assert!(why.starts_with("making the folder "), "{why}");
    assert_eq!(fs::read(there.join("kept.txt")).unwrap(), b"kept");

    // Outside a group folder of a workspace's `extensions`: in its folders, or in one whose
    // folder holds no workspace, or a crate alone.
    let elsewhere = scratch.0.join("elsewhere");
    fs::create_dir_all(elsewhere.join("extensions")).unwrap();
    let a_crate = scratch.0.join("a-crate");
    fs::create_dir_all(a_crate.join("extensions")).unwrap();
    fs::write(
        a_crate.join("Cargo.toml"),
        "[package]\nname = \"a-crate\"\n",
    )
    .unwrap();
    for outside in [
        scratch.0.clone(),
        scratch.0.join("extensions"),
        scratch.0.join("crates").join("mine"),
        elsewhere.join("extensions").join("mine"),
        a_crate.join("extensions").join("mine"),
        std::env::temp_dir(),
    ] {
        let why = create(Template::Rust, "org.example.other", &outside).unwrap_err();
        assert!(
            why.contains("isn't a group folder of a Tetera workspace's extensions"),
            "{}: {why}",
            outside.display()
        );
    }
    let ours = workspace_of(&into).unwrap();
    assert_eq!(ours, std::path::absolute(&scratch.0).unwrap());
}
