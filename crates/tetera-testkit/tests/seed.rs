//! The kit's `tetera-testkit-seed` (P1.27): a seed's datasets written into a data root, as
//! the server's store reads them back, at the seed's times; a seed it can't use refused,
//! with nothing written; and a server started on a seeded data root showing them. Its
//! packages (P2.17): made with P2.09's writer, the same files the same bytes, and installed as
//! an upload is; one it can't make or install refused, with nothing written; and a server
//! started with a package installed loading it. Its settings (P3.00): kept in the settings
//! store as the server keeps them, and read back through the server's `settings` Thing; one
//! it can't keep refused, with nothing written. Its stitched images (P4.04): each one's
//! pyramid written in parts as `stitch` writes one, every tile by its name, with its overview
//! and thumbnail; a pyramid it can't write refused, with nothing written; and a server started
//! on scans, sequences and stitched images, as m4.md's server of that name is seeded, showing
//! the stitched image in deep zoom, its tiles beside its viewer's link.
//!
//! The servers' tests run the workspace's server, which must have been built: `cargo test
//! --workspace` builds it, as the gates run it. The packages hold the numbers fixture's
//! library, which the gates build before the tests, as `cargo build -p ext-fixture-numbers`
//! does: the bin finds it beside itself, and says so if it isn't there.

use serde_json::{Value, json};
use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{ManualClock, StagePos, Um, UtcTime};
use tetera_data_api::{ArtifactKind, DatasetKind, DatasetState, Query, Store};
use tetera_ext_host::{Extensions, Outcome, Package, State, Writer};
use tetera_stitch::dzi::{self, Geometry};
use tetera_testkit::{DataRoot, Server};

/// The seeding bin, which the kit's own build makes.
const SEED: &str = env!("CARGO_BIN_EXE_tetera-testkit-seed");

/// The numbers fixture's extension (P2.10), as the seeds here package it.
const NUMBERS: &str = "org.example.numbers";

/// The nodes its library registers, as its manifest must provide them.
const NODES: [&str; 6] = [
    "numbers.add",
    "numbers.fail",
    "numbers.panic",
    "numbers.scale",
    "numbers.sum",
    "numbers.tally",
];

/// A folder of the test's own, `name`, empty, in the temporary folder.
///
/// Each test gives a name of its own. The tests run at once in one process, and this empties
/// the folder first, so two tests given one name could empty it under each other. `seeded`
/// gives its server's name, so those are named `seeded-…`.
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("tetera-seed-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// The bin run on the data root `root`, with `seed` written in it.
fn seed(root: &Path, seed: &Value) -> Output {
    let file = root.join("seed.json");
    std::fs::write(&file, seed.to_string()).unwrap();
    Command::new(SEED).arg(root).arg(&file).output().unwrap()
}

/// The store in the data root `root`, as the server opens it.
fn store(root: &Path) -> Arc<dyn Store> {
    let datasets = DataRoot::new(root).datasets();
    tetera_store::open(&datasets, Arc::new(ManualClock::default())).unwrap()
}

/// The moment `text` names.
fn at(text: &str) -> UtcTime {
    text.parse().unwrap()
}

/// What a BMP says its size is.
fn bmp_size(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..2], b"BM", "a BMP");
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    assert_eq!(word(2) as usize, bytes.len(), "its size as its header says");
    (word(18), word(22))
}

/// A seed of four: a capture, a burst stopped part of the way, a stack without a thumbnail,
/// and a result from the capture.
fn four() -> Value {
    json!({"datasets": [
        {
            "at": "2026-12-22T10:00:00Z",
            "spec": {"name": "Kidney", "kind": "capture",
                     "shape": {"format": {"kind": "mono8"}, "width": 64, "height": 48}},
            "record": {"camera": {"name": "camera", "model": "Simulated"},
                       "stage": {"x": 120.0, "y": -40.5, "z": 3.0},
                       "objective": {"name": "20× Plan", "magnification": 20.0,
                                     "numerical_aperture": 0.4}},
            "exposure_ms": 20.0
        },
        {
            "at": "2026-12-22T10:05:00Z",
            "spec": {"name": "Blood smear", "kind": "burst", "planned": 5,
                     "shape": {"format": {"kind": "rgb8"}, "width": 400, "height": 300}},
            "frames": 3,
            "seconds": 2.5,
            "previews": true,
            "incomplete": "the camera stopped"
        },
        {
            "at": "2026-12-22T10:10:00Z",
            "project": "Stacks",
            "spec": {"name": "Tissue", "kind": "stack",
                     "shape": {"format": {"kind": "bayer16", "pattern": "RGGB",
                                          "significant_bits": 12},
                               "width": 32, "height": 24}},
            "frames": 4,
            "seconds": 8,
            "thumbnail": false
        },
        {
            "at": "2026-12-22T10:20:00Z",
            "spec": {"name": "Counts", "kind": "result"},
            "from": 0,
            "artifacts": [{"artifact": {"name": "counts.csv", "kind": "table",
                                        "media_type": "text/csv"},
                           "text": "cells\n12\n"}]
        }
    ]})
}

#[test]
fn writes_each_dataset_as_the_store_reads_it_back_at_the_seeds_times() {
    let root = folder("four");
    let output = seed(&root, &four());
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(said.lines().count(), 4, "a line for each: {said}");
    let store = store(&root);
    let page = store.list(&Query::default()).unwrap();
    let names: Vec<&str> = page.datasets.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(
        names,
        ["Counts", "Tissue", "Blood smear", "Kidney"],
        "the newest first"
    );
    let [counts, tissue, smear, kidney] = &page.datasets[..] else {
        unreachable!()
    };

    // A capture: one frame of its shape, its record, its exposure and its thumbnail.
    assert_eq!(
        (kidney.kind, kidney.state, kidney.frames),
        (DatasetKind::Capture, DatasetState::Complete, 1)
    );
    assert_eq!(kidney.created, at("2026-12-22T10:00:00Z"));
    assert_eq!(
        kidney.finished,
        Some(at("2026-12-22T10:00:01Z")),
        "a second on, unless told"
    );
    let reader = store.read(kidney.id).unwrap();
    let frame = &reader.frames(0, 1).unwrap()[0];
    assert_eq!(
        frame.record.stage,
        Some(StagePos::new(Um(120.0), Um(-40.5), Um(3.0)))
    );
    assert_eq!(frame.record.objective.as_ref().unwrap().name, "20× Plan");
    assert_eq!(frame.meta.exposure, Duration::from_millis(20));
    let pixels = reader.pixels(0).unwrap();
    assert_eq!(pixels.len(), 64 * 48);
    assert!(
        pixels.iter().min() < pixels.iter().max(),
        "a picture, not a blank"
    );
    let artifacts = reader.artifacts().unwrap();
    assert_eq!(artifacts.len(), 1);
    let thumbnail = &artifacts[0];
    assert_eq!(
        (thumbnail.kind, thumbnail.media_type.as_str()),
        (ArtifactKind::Thumbnail, "image/bmp")
    );
    let bytes = reader.artifact_bytes(thumbnail.id).unwrap();
    assert_eq!(bmp_size(&bytes), (64, 48), "no larger than its frame");

    // A burst stopped part of the way: its frames, each its own, its previews, and why.
    assert_eq!(
        (smear.state, smear.frames, smear.planned),
        (DatasetState::Incomplete, 3, Some(5))
    );
    assert_eq!(smear.reason.as_deref(), Some("the camera stopped"));
    assert_eq!(
        smear.created,
        at("2026-12-22T10:05:00Z"),
        "begun at its own time"
    );
    assert_eq!(smear.finished, Some(at("2026-12-22T10:05:02.5Z")));
    let reader = store.read(smear.id).unwrap();
    let places: Vec<Option<u32>> = (reader.frames(0, 3).unwrap())
        .iter()
        .map(|f| f.record.place.burst)
        .collect();
    assert_eq!(places, [Some(0), Some(1), Some(2)]);
    assert_ne!(
        reader.pixels(0).unwrap(),
        reader.pixels(1).unwrap(),
        "each frame its own"
    );
    let artifacts = reader.artifacts().unwrap();
    let previews: Vec<Option<u64>> = (artifacts.iter())
        .filter(|a| a.kind == ArtifactKind::Preview)
        .map(|a| a.frame)
        .collect();
    assert_eq!(previews, [Some(0), Some(1), Some(2)]);
    let preview = artifacts.iter().find(|a| a.frame == Some(1)).unwrap();
    assert_eq!(
        bmp_size(&reader.artifact_bytes(preview.id).unwrap()),
        (400, 300)
    );
    let thumbnail = artifacts
        .iter()
        .find(|a| a.kind == ArtifactKind::Thumbnail)
        .unwrap();
    assert_eq!(
        bmp_size(&reader.artifact_bytes(thumbnail.id).unwrap()),
        (160, 120)
    );

    // A stack in a project of its own: its planes about its centre, 16-bit words, no thumbnail.
    assert_eq!(tissue.created, at("2026-12-22T10:10:00Z"));
    assert_eq!(tissue.finished, Some(at("2026-12-22T10:10:08Z")));
    let reader = store.read(tissue.id).unwrap();
    let offsets: Vec<f64> = (reader.frames(0, 4).unwrap())
        .iter()
        .map(|f| f.record.place.plane.unwrap().offset.0)
        .collect();
    assert_eq!(offsets, [-1.5, -0.5, 0.5, 1.5]);
    let words = reader.pixels(0).unwrap();
    assert_eq!(words.len(), 32 * 24 * 2);
    let most = (words.chunks(2))
        .map(|w| u16::from_le_bytes([w[0], w[1]]))
        .max();
    assert!(
        most.is_some_and(|m| m > 255 && m < 4096),
        "12 bits of 16: {most:?}"
    );
    assert!(
        reader.artifacts().unwrap().is_empty(),
        "no thumbnail when told"
    );
    let projects: Vec<String> = (store.projects().unwrap())
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert!(projects.contains(&"Stacks".to_string()) && projects.contains(&"Slides".to_string()));

    // A result from the capture, with its table.
    assert_eq!((counts.kind, counts.frames), (DatasetKind::Result, 0));
    assert_eq!(counts.source, Some(kidney.id));
    let reader = store.read(counts.id).unwrap();
    let table = &reader.artifacts().unwrap()[0];
    assert_eq!(reader.artifact_bytes(table.id).unwrap(), b"cells\n12\n");
    drop((reader, store));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn refuses_a_seed_it_cant_use_and_writes_nothing() {
    let refused = |name: &str, seed_json: Value, why: &str| {
        let root = folder(name);
        let output = seed(&root, &seed_json);
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {said}");
        assert!(said.contains(why), "{name}: {said}");
        assert!(
            !DataRoot::new(&root).datasets().exists(),
            "{name}: nothing written"
        );
        std::fs::remove_dir_all(&root).ok();
    };
    let capture = |at: &str| {
        json!({"at": at, "spec": {"name": "A", "kind": "capture",
               "shape": {"format": {"kind": "mono8"}, "width": 8, "height": 8}}})
    };
    let back =
        json!({"datasets": [capture("2026-12-22T10:00:00Z"), capture("2026-12-22T09:00:00Z")]});
    refused("back", back, "a seed's times never go back");
    let overlapping = json!({"datasets": [
        {"at": "2026-12-22T10:00:00Z", "seconds": 60,
         "spec": {"name": "A", "kind": "sequence"}, "frames": 0},
        capture("2026-12-22T10:00:30Z"),
    ]});
    refused(
        "overlapping",
        overlapping,
        "before the dataset before it ended",
    );
    let shapeless = json!({"datasets": [{"at": "2026-12-22T10:00:00Z", "frames": 2,
                                         "spec": {"name": "A", "kind": "burst"}}]});
    refused("shapeless", shapeless, "need a shape");
    let unknown = json!({"datasets": [{"at": "2026-12-22T10:00:00Z", "colour": "red",
                                       "spec": {"name": "A", "kind": "burst"}}]});
    refused("unknown", unknown, "colour");
    let forward = json!({"datasets": [{"at": "2026-12-22T10:00:00Z", "from": 0,
                                       "spec": {"name": "A", "kind": "result"}}]});
    refused("forward", forward, "isn't one before it");

    let usage = Command::new(SEED).output().unwrap();
    assert_eq!(usage.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&usage.stderr).contains("<data root> <seed.json>"));
}

/// A server named `name`, started on a data root the bin seeded with `seed`, and the folder
/// the seed is in.
async fn seeded(name: &str, seed: &Value) -> (Server, PathBuf) {
    let seeds = folder(name);
    let file = seeds.join("seed.json");
    std::fs::write(&file, seed.to_string()).unwrap();
    let server = Server::builder()
        .named(name)
        .seed(move |root| {
            let output = Command::new(SEED).arg(root.path()).arg(&file).output()?;
            match output.status.success() {
                true => Ok(()),
                false => Err(String::from_utf8_lossy(&output.stderr).into_owned().into()),
            }
        })
        .start_async()
        .await
        .unwrap();
    (server, seeds)
}

/// Settings for two owners: a calibration's record, and the app's own.
fn settings() -> Value {
    json!({"settings": [
        {"owner": "calibration.example", "version": 3,
         "values": {"made": "2026-12-28T09:00:00Z", "steps_per_px": [1.5, -0.25]}},
        {"owner": "app.calibration-wizard", "version": 1, "values": {"skipped": true}},
    ]})
}

#[test]
fn keeps_each_setting_as_the_server_keeps_it() {
    let root = folder("settings");
    let output = seed(&root, &settings());
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        said.contains("kept the settings of calibration.example"),
        "{said}"
    );
    let store = tetera_api_system::settings(&DataRoot::new(&root).settings()).unwrap();
    let owner = tetera_ui_api::OwnerId::new("calibration.example").unwrap();
    let kept = store.load(&owner).unwrap().expect("kept");
    assert_eq!(kept.version, 3);
    assert_eq!(kept.values["steps_per_px"], json!([1.5, -0.25]));
    assert_eq!(store.owners().unwrap().len(), 2);
    assert!(
        !DataRoot::new(&root).datasets().exists(),
        "no store for no datasets"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn refuses_settings_it_cant_keep_and_writes_nothing() {
    let refused = |name: &str, seed_json: Value, why: &str| {
        let root = folder(name);
        let output = seed(&root, &seed_json);
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {said}");
        assert!(said.contains(why), "{name}: {said}");
        let root = DataRoot::new(&root);
        assert!(!root.settings().exists(), "{name}: nothing kept");
        assert!(!root.datasets().exists(), "{name}: nothing written");
        std::fs::remove_dir_all(root.path()).ok();
    };
    let capture = json!({"at": "2026-12-22T10:00:00Z", "spec": {"name": "A", "kind": "capture",
                         "shape": {"format": {"kind": "mono8"}, "width": 8, "height": 8}}});
    let one = |owner: &str, values: Value| json!({"owner": owner, "version": 1, "values": values});
    let twice = json!({"datasets": [capture], "settings": [
        one("calibration.stage", json!({})), one("calibration.stage", json!({})),
    ]});
    refused("twice", twice, "named twice");
    let bare = json!({"settings": [one("calibration.stage", json!([1, 2]))]});
    refused("bare", bare, "should be an object");
    let unnamed = json!({"settings": [one("Calibration", json!({}))]});
    refused("unnamed", unnamed, "isn't an owner id");
    let versionless = json!({"settings": [{"owner": "app", "values": {}}]});
    refused("versionless", versionless, "version");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_started_on_a_seeded_data_root_reads_its_settings() {
    let (server, seeds) = seeded("seeded-settings", &settings()).await;
    let thing = server.client().thing("settings").await.unwrap();
    let read: Value = (thing
        .run("read", json!({"owner": "calibration.example"}))
        .await)
        .unwrap();
    assert_eq!(read["version"], 3, "{read}");
    assert_eq!(read["values"]["made"], "2026-12-28T09:00:00Z", "{read}");
    drop(server);
    std::fs::remove_dir_all(&seeds).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_started_on_a_seeded_data_root_shows_its_datasets() {
    let (server, seeds) = seeded("seeded", &four()).await;
    let gallery = server.client().thing("gallery").await.unwrap();
    let listed: Value = gallery
        .run(
            "list_data",
            json!({"card_types": [], "offset": 0, "limit": 18}),
        )
        .await
        .unwrap();
    let names: Vec<&str> = (listed["entries"].as_array().unwrap())
        .iter()
        .map(|e| e["card"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["Counts", "Tissue", "Blood smear", "Kidney"],
        "{listed}"
    );
    assert_eq!(listed["total"], 4);
    drop(server);
    std::fs::remove_dir_all(&seeds).ok();
}

/// The numbers fixture's library's name in its package.
fn library() -> String {
    format!("lib/{DLL_PREFIX}ext_fixture_numbers{DLL_SUFFIX}")
}

/// The numbers fixture's manifest, as P2.14's tests package it.
fn manifest() -> String {
    format!(
        r#"[extension]
id = "{NUMBERS}"
name = "Numbers"
publisher = "Example"
version = "0.1.0"
license = "MIT OR Apache-2.0"
description = "Nodes on numbers and tables, run across ABI 1."
extension_api = "^1.0"

[extension.provides]
nodes = {NODES:?}

[rust]
library = "{}"
"#,
        library()
    )
}

/// The numbers fixture's package, as a seed gives it: its manifest and its library, written to
/// `to` if given, and installed if `install`.
fn numbers(to: Option<&Path>, install: bool) -> Value {
    let mut package = json!({"files": [
        {"name": "manifest.toml", "text": manifest()},
        {"name": library(), "library": "ext-fixture-numbers"},
    ]});
    if let Some(to) = to {
        package["to"] = json!(to);
    }
    if install {
        package["install"] = json!(true);
    }
    package
}

#[test]
fn makes_each_package_with_the_writer_and_installs_it_as_an_upload_is() {
    let root = folder("packages");
    let (made, bare) = (root.join("numbers.tetx"), root.join("bare.tetx"));
    let packages = json!({"packages": [
        numbers(Some(&made), true),
        {"files": [{"name": "readme.txt", "text": "no manifest"}], "to": bare},
    ]});
    let output = seed(&root, &packages);
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&output.stderr)
    );

    // The same files make the same bytes: the writer's, its library the one built beside it.
    let built =
        Path::new(SEED).with_file_name(format!("{DLL_PREFIX}ext_fixture_numbers{DLL_SUFFIX}"));
    let mut writer = Writer::new();
    (writer.file("manifest.toml", manifest().as_bytes()))
        .unwrap()
        .file(&library(), &std::fs::read(built).unwrap())
        .unwrap();
    let written = std::fs::read(&made).unwrap();
    assert!(written == writer.finish().unwrap(), "the writer's bytes");
    let sha = Package::read(Cursor::new(&written)).unwrap().sha256_hex();

    // Installed for the next start, as an upload is: enabled, and loaded by it.
    let extensions = Extensions::open(&root.join("extensions")).unwrap();
    let planned = extensions.plan().get(NUMBERS).expect("installed");
    let state = State {
        version: "0.1.0".into(),
        sha256: sha.clone(),
        enabled: true,
        remove: false,
    };
    assert_eq!(
        (planned.state.as_ref(), &planned.outcome),
        (Some(&state), &Outcome::Load)
    );
    drop(extensions);

    // One only written is the test's to give a server, which refuses this one.
    let refusal = Package::read(Cursor::new(std::fs::read(&bare).unwrap())).unwrap_err();
    assert_eq!(refusal.guard.name(), "manifest", "{refusal}");

    // A line for each place a package went.
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 3, "{said}");
    let size = written.len();
    assert_eq!(
        lines[0],
        format!(
            "tetera-testkit-seed: wrote package 0, {size} bytes, to {}",
            made.display()
        )
    );
    assert_eq!(
        lines[1],
        format!("tetera-testkit-seed: installed {NUMBERS} 0.1.0, {sha}")
    );
    assert!(
        lines[2].starts_with("tetera-testkit-seed: wrote package 1, "),
        "{said}"
    );

    // The same package again changes nothing, and says so.
    let again = seed(&root, &json!({"packages": [numbers(None, true)]}));
    assert!(again.status.success(), "{again:?}");
    assert_eq!(
        String::from_utf8_lossy(&again.stdout).trim_end(),
        format!("tetera-testkit-seed: installed {NUMBERS} 0.1.0, {sha}, as it was already")
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn refuses_a_package_it_cant_make_and_writes_nothing() {
    // Each after a dataset and a package it could make: neither is written.
    let refused = |name: &str, package: &dyn Fn(&Path) -> Value, why: &str| {
        let root = folder(name);
        let first = root.join("first.tetx");
        let seed_json = json!({
            "datasets": [{"at": "2026-12-22T10:00:00Z",
                          "spec": {"name": "A", "kind": "capture",
                                   "shape": {"format": {"kind": "mono8"},
                                             "width": 8, "height": 8}}}],
            "packages": [
                {"files": [{"name": "readme.txt", "text": "first"}], "to": first},
                package(&root),
            ],
        });
        let output = seed(&root, &seed_json);
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {said}");
        assert!(said.contains(why), "{name}: {said}");
        assert!(
            !DataRoot::new(&root).datasets().exists(),
            "{name}: no dataset written"
        );
        assert!(!first.exists(), "{name}: no package written");
        assert!(
            !root.join("extensions").exists(),
            "{name}: nothing installed"
        );
        std::fs::remove_dir_all(&root).ok();
    };
    let to = |root: &Path| root.join("refused.tetx");
    refused(
        "nowhere",
        &|_| json!({"files": [{"name": "readme.txt", "text": "a"}]}),
        "package 1: it goes nowhere",
    );
    refused(
        "empty",
        &|root| json!({"files": [], "to": to(root)}),
        "package 1: it has no files",
    );
    let one_of = "is given by `text` or by `library`: one of them";
    refused(
        "both",
        &|root| {
            json!({"files": [{"name": "a.txt", "text": "a", "library": "ext-fixture-numbers"}],
                   "to": to(root)})
        },
        one_of,
    );
    refused(
        "neither",
        &|root| json!({"files": [{"name": "a.txt"}], "to": to(root)}),
        one_of,
    );
    refused(
        "unbuilt",
        &|root| {
            json!({"files": [{"name": "lib/a.dll", "library": "ext-fixture-unbuilt"}],
                   "to": to(root)})
        },
        "ext-fixture-unbuilt's library isn't built",
    );
    refused(
        "unbuilt-command",
        &|root| {
            json!({"files": [{"name": "lib/a.dll", "library": "ext-fixture-unbuilt"}],
                   "to": to(root)})
        },
        "build it with `cargo build -p ext-fixture-unbuilt",
    );
    refused(
        "unnamed",
        &|root| json!({"files": [{"name": "lib/a.dll", "library": "../a"}], "to": to(root)}),
        "isn't a crate's name",
    );
    refused(
        "escaping",
        &|root| json!({"files": [{"name": "../a.txt", "text": "a"}], "to": to(root)}),
        "package 1: \"../a.txt\": ",
    );
    refused(
        "uninstallable",
        &|_| json!({"files": [{"name": "readme.txt", "text": "a"}], "install": true}),
        "package 1: it can't be installed: its manifest guard refuses it",
    );
    refused(
        "unknown",
        &|root| json!({"files": [{"name": "a.txt", "text": "a"}], "to": to(root), "colour": 1}),
        "colour",
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_started_with_a_package_installed_loads_it() {
    let seed_json = json!({"packages": [numbers(None, true)]});
    let (server, seeds) = seeded("seeded-package", &seed_json).await;
    let extensions = server.client().thing("extensions").await.unwrap();
    let plan: Value = extensions.read("plan").await.unwrap();
    assert_eq!(
        plan,
        json!([{"id": NUMBERS, "version": "0.1.0", "does": "load", "guard": null, "why": null}])
    );
    let registered: Value = extensions.read("registered").await.unwrap();
    let mut nodes: Vec<&str> = (registered.as_array().unwrap().iter())
        .filter(|r| r["what"] == "node" && r["by"] == NUMBERS)
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    nodes.dedup();
    assert_eq!(nodes, NODES, "{registered}");
    drop(server);
    std::fs::remove_dir_all(&seeds).ok();
}

/// A seed of m4.md's server "With scans, sequences and stitched images": a scan's frames at
/// their sites, a sequence's at their points, and the scan's stitched image, its pyramid in
/// parts, as `stitch` writes one.
fn stitched() -> Value {
    json!({"datasets": [
        {
            "at": "2026-12-22T11:00:00Z",
            "spec": {"name": "Kidney scan", "kind": "scan", "planned": 6,
                     "shape": {"format": {"kind": "rgb8"}, "width": 160, "height": 120}},
            "seconds": 30
        },
        {
            "at": "2026-12-22T11:05:00Z",
            "spec": {"name": "Dividing cells", "kind": "sequence", "planned": 4,
                     "shape": {"format": {"kind": "mono8"}, "width": 96, "height": 72}},
            "seconds": 12
        },
        {
            "at": "2026-12-22T11:10:00Z",
            "spec": {"name": "Kidney scan, stitched", "kind": "result", "workflow": "stitch"},
            "from": 0,
            "pyramid": {"width": 700, "height": 500},
            "seconds": 4
        }
    ]})
}

#[test]
fn writes_a_stitched_images_pyramid_in_parts_as_stitch_writes_one() {
    let root = folder("stitched");
    let output = seed(&root, &stitched());
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let store = store(&root);
    let page = store.list(&Query::default()).unwrap();
    let [image, sequence, scan] = &page.datasets[..] else {
        panic!("three, not {:?}", page.datasets)
    };

    // The scan's frames at their sites, the sequence's at their points.
    let frames = |id| store.read(id).unwrap().frames(0, 10).unwrap();
    let sites: Vec<u32> = (frames(scan.id).iter())
        .map(|f| f.record.place.site.as_ref().expect("a site").index)
        .collect();
    assert_eq!(sites, [0, 1, 2, 3, 4, 5]);
    let points: Vec<u32> = (frames(sequence.id).iter())
        .map(|f| f.record.place.point.as_ref().expect("a point").index)
        .collect();
    assert_eq!(points, [0, 1, 2, 3]);

    // The stitched image: a result of the scan, made by `stitch`, its pyramid in parts.
    assert_eq!(
        (image.kind, image.state, image.frames),
        (DatasetKind::Result, DatasetState::Complete, 0)
    );
    assert_eq!(
        (image.source, image.workflow.as_deref()),
        (Some(scan.id), Some("stitch"))
    );
    let reader = store.read(image.id).unwrap();
    let geometry = Geometry::of((700, 500)).unwrap();
    let parts = reader.parts().unwrap();
    let [pyramid] = &parts[..] else {
        panic!("one artifact in parts, not {parts:?}")
    };
    let artifact = &pyramid.artifact;
    assert_eq!(
        (artifact.name.as_str(), artifact.kind),
        (dzi::ARTIFACT, ArtifactKind::Pyramid)
    );
    assert_eq!(artifact.media_type, dzi::MEDIA_TYPE);
    assert_eq!(
        (pyramid.folder.as_str(), pyramid.count),
        ("mosaic_files", geometry.count())
    );
    let descriptor = reader.artifact_bytes(artifact.id).unwrap();
    assert_eq!(descriptor, geometry.descriptor().into_bytes());
    // Every tile of every level, by its name, of its size, and no other: each named and
    // reckoned as a deep-zoom viewer names and reckons it from the descriptor, its own pixels
    // and as many more of its neighbours' as the overlap, on each side it has one.
    let span = |n: u32, side: u32| {
        let start = (n * dzi::TILE_SIZE).saturating_sub(dzi::OVERLAP);
        ((n + 1) * dzi::TILE_SIZE + dzi::OVERLAP).min(side) - start
    };
    let mut names = Vec::new();
    for level in 0..geometry.levels() {
        let (columns, rows) = geometry.tiles_at(level);
        let (w, h) = geometry.size_at(level);
        assert_eq!(
            (columns, rows),
            (w.div_ceil(dzi::TILE_SIZE), h.div_ceil(dzi::TILE_SIZE))
        );
        for row in 0..rows {
            for column in 0..columns {
                let name = format!("mosaic_files/{level}/{column}_{row}.jpeg");
                let jpeg = reader.artifact_part(artifact.id, &name).unwrap();
                let tile = tetera_jpeg::decode(&jpeg, 1 << 24).unwrap();
                let size = (span(column, w), span(row, h));
                assert_eq!((tile.width(), tile.height()), size, "{name}");
                names.push(name);
            }
        }
    }
    let listed = reader.artifact_parts(artifact.id, 0, usize::MAX).unwrap();
    let mut listed: Vec<String> = listed.into_iter().map(|p| p.name).collect();
    listed.sort_unstable();
    names.sort_unstable();
    assert_eq!(listed, names);

    // Its overview, the whole picture, as no side passes 2,048 pixels; its thumbnail.
    let artifacts = reader.artifacts().unwrap();
    let find = |name: &str| {
        let found = artifacts.iter().find(|a| a.name == name);
        found.unwrap_or_else(|| panic!("{name} in {artifacts:?}"))
    };
    let overview = reader.artifact_bytes(find("overview.jpg").id).unwrap();
    let overview = tetera_jpeg::decode(&overview, 1 << 24).unwrap();
    assert_eq!((overview.width(), overview.height()), (700, 500));
    let thumbnail = find("thumbnail.jpg");
    assert_eq!(thumbnail.kind, ArtifactKind::Thumbnail);
    assert_eq!(image.thumbnail, Some(thumbnail.id));
    let small = reader.artifact_bytes(thumbnail.id).unwrap();
    let small = tetera_jpeg::decode(&small, 1 << 24).unwrap();
    assert_eq!((small.width(), small.height()), (320, 229));
    // A slide of cells, as a frame's picture: pale glass, and the purple of nuclei.
    let pixels: &[[u8; 3]] = overview.samples().as_chunks::<3>().0;
    let pale = pixels.iter().filter(|p| p.iter().all(|&v| v > 200)).count();
    let purple = (pixels.iter())
        .filter(|p| p[1] < 100 && p[2] > p[1] + 40)
        .count();
    assert!(
        pale > pixels.len() / 3 && purple > 100,
        "{pale} pale and {purple} purple of {} pixels",
        pixels.len()
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn refuses_a_pyramid_it_cant_write_and_writes_nothing() {
    let capture = json!({"at": "2026-12-22T10:00:00Z", "spec": {"name": "A", "kind": "capture",
                         "shape": {"format": {"kind": "mono8"}, "width": 8, "height": 8}}});
    for (name, pyramid, why) in [
        (
            "flat",
            json!({"width": 0, "height": 500}),
            "1 to 16384 pixels each way, not 0 × 500",
        ),
        (
            "huge",
            json!({"width": 700, "height": 20_000}),
            "not 700 × 20000",
        ),
        (
            "unknown",
            json!({"width": 7, "height": 5, "levels": 3}),
            "levels",
        ),
    ] {
        let image = json!({"at": "2026-12-22T10:05:00Z", "from": 0, "pyramid": pyramid,
                           "spec": {"name": "B", "kind": "result", "workflow": "stitch"}});
        let root = folder(&format!("pyramid-{name}"));
        let output = seed(&root, &json!({"datasets": [capture, image]}));
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{name}: {said}");
        assert!(said.contains(why), "{name}: {said}");
        assert!(
            !DataRoot::new(&root).datasets().exists(),
            "{name}: nothing written"
        );
        std::fs::remove_dir_all(&root).ok();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_started_on_a_seeded_stitched_image_shows_it_in_deep_zoom() {
    let (server, seeds) = seeded("seeded-stitched", &stitched()).await;
    let client = server.client();
    let gallery = client.thing("gallery").await.unwrap();
    let listed: Value = gallery
        .run("list_data", json!({"card_types": ["tetera.stitched"]}))
        .await
        .unwrap();
    let entries = listed["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{listed}");
    let entry = &entries[0];
    assert_eq!(entry["card"]["name"], "Kidney scan, stitched");
    assert_eq!(
        entry["card"]["viewer"],
        json!({"type": "deep_zoom", "artifact": "mosaic.dzi"})
    );
    let link = entry["links"]["viewer"].as_str().unwrap();
    let descriptor = client.get(link).await.unwrap();
    assert_eq!(descriptor.header("content-type"), Some("application/xml"));
    let size = r#"<Size Width="700" Height="500"/>"#;
    assert!(descriptor.text().contains(size), "{}", descriptor.text());
    // Beside it, its tiles, as a deep-zoom viewer finds them: the last level's one pixel; the
    // top's first tile, 700 × 500 cut in 254s, its overlap right and below; and its last,
    // columns 507 to 700 and rows 253 to 500, its overlap left and above.
    let files = link.replace(".dzi", "_files");
    for (level, column, row, size) in [
        (0, 0, 0, (1, 1)),
        (10, 0, 0, (255, 255)),
        (10, 2, 1, (193, 247)),
    ] {
        let name = format!("{files}/{level}/{column}_{row}.jpeg");
        let tile = client.get(&name).await.unwrap();
        assert_eq!(tile.header("content-type"), Some("image/jpeg"), "{name}");
        let decoded = tetera_jpeg::decode(tile.bytes(), 1 << 24).unwrap();
        assert_eq!((decoded.width(), decoded.height()), size, "{name}");
    }
    let everything: Value = gallery
        .run("list_data", json!({"card_types": []}))
        .await
        .unwrap();
    assert_eq!(everything["total"], 3, "{everything}");
    drop(server);
    std::fs::remove_dir_all(&seeds).ok();
}
