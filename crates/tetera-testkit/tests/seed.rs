//! The kit's `tetera-testkit-seed` (P1.27): a seed's datasets written into a data root, as
//! the server's store reads them back, at the seed's times; a seed it can't use refused,
//! with nothing written; and a server started on a seeded data root showing them.
//!
//! The last test runs the workspace's server, which must have been built: `cargo test
//! --workspace` builds it, as the gates run it.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{ManualClock, StagePos, Um, UtcTime};
use tetera_data_api::{ArtifactKind, DatasetKind, DatasetState, Query, Store};
use tetera_testkit::{DataRoot, Server};

/// The seeding bin, which the kit's own build makes.
const SEED: &str = env!("CARGO_BIN_EXE_tetera-testkit-seed");

/// A folder of the test's own, `name`, empty, in the temporary folder.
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

#[tokio::test(flavor = "multi_thread")]
async fn a_server_started_on_a_seeded_data_root_shows_its_datasets() {
    let seeds = folder("server");
    let file = seeds.join("seed.json");
    std::fs::write(&file, four().to_string()).unwrap();
    let seeding = file.clone();
    let server = Server::builder()
        .named("seeded")
        .seed(move |root| {
            let output = Command::new(SEED).arg(root.path()).arg(&seeding).output()?;
            match output.status.success() {
                true => Ok(()),
                false => Err(String::from_utf8_lossy(&output.stderr).into_owned().into()),
            }
        })
        .start_async()
        .await
        .unwrap();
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
