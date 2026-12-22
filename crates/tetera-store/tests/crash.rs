//! A dataset whose writer is cut off as the service stops, its process ended mid-dataset with
//! no writer ended and nothing closed, is kept when the store next opens: incomplete, with
//! every frame and artifact written.

mod common;

use common::Scratch;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Id, ManualClock};
use tetera_data_api::contract::{ORIGIN, frame, record, shape};
use tetera_data_api::{
    ArtifactKind, Dataset, DatasetKind, DatasetSpec, DatasetState, NewArtifact, Place,
};

/// The variable that makes [`the_service_stops_mid_dataset`] run, naming the store's folder.
const CHILD: &str = "TETERA_STORE_CRASH_CHILD";
/// What the child's process ends with, once it has written what it writes.
const STOPPED: i32 = 42;
/// What the child says before its dataset's ID.
const SAYS: &str = "the dataset's ID: ";

/// Run alone, in a process of its own, by the test below, which names the store's folder in
/// [`CHILD`]; else it does nothing. It writes three frames of a burst and a table, says the
/// dataset's ID, and ends its process there, as the service stopping would.
#[test]
fn the_service_stops_mid_dataset() {
    let Some(folder) = std::env::var_os(CHILD) else {
        return;
    };
    let clock = ManualClock::new(ORIGIN);
    let store = tetera_store::open(Path::new(&folder), Arc::new(clock.clone())).unwrap();
    let project = store.ensure_project("Slides").unwrap();
    let spec = DatasetSpec::new("burst", DatasetKind::Burst).with_shape(shape());
    let mut writer = store.begin(project.id, spec).unwrap();
    for n in 0..3 {
        clock.advance(Duration::from_secs(1));
        writer
            .write(&frame(shape(), n), record(Place::burst(n)))
            .unwrap();
    }
    let table = NewArtifact::new("focus.csv", ArtifactKind::Table, "text/csv");
    writer.attach(table, b"plane,focus\n").unwrap();
    // On a line of its own: the harness has begun one, naming the test.
    println!("\n{SAYS}{}", writer.id());
    // Ends the process: no writer ends, no destructor runs, nothing is closed.
    std::process::exit(STOPPED);
}

#[test]
fn a_dataset_cut_off_as_the_service_stops_is_kept_incomplete() {
    let scratch = Scratch::new("crash");
    let root = scratch.path().join("datasets");
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["the_service_stops_mid_dataset", "--exact", "--nocapture"])
        .args(["--test-threads", "1"])
        .env(CHILD, &root)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&child.stdout);
    let why = String::from_utf8_lossy(&child.stderr);
    assert_eq!(child.status.code(), Some(STOPPED), "{said}\n{why}");
    let id: Id<Dataset> = said
        .lines()
        .find_map(|l| l.strip_prefix(SAYS)?.trim().parse().ok())
        .expect("the child says its dataset's ID");
    let store = tetera_store::open(&root, Arc::new(ManualClock::new(ORIGIN))).unwrap();
    let got = store.get(id).unwrap();
    assert_eq!(got.state, DatasetState::Incomplete);
    let reason = got.reason.clone().unwrap_or_default();
    assert!(reason.contains("service stopped"), "{reason}");
    assert_eq!((got.frames, got.artifacts), (3, 1));
    let reader = store.read(id).unwrap();
    assert_eq!(reader.frames(0, 9).unwrap().len(), 3);
    for n in 0..3 {
        let packed = shape().pack(&frame(shape(), n)).unwrap();
        assert_eq!(reader.pixels(u64::from(n)).unwrap(), packed, "frame {n}");
    }
    let artifacts = reader.artifacts().unwrap();
    assert_eq!(
        reader.artifact_bytes(artifacts[0].id).unwrap(),
        b"plane,focus\n"
    );
    store.delete(id).unwrap();
}
