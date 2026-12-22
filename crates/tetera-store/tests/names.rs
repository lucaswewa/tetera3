//! Names Windows can't hold are refused, and nothing is made for them. A project's name is a
//! folder's and an artifact's a file's; a dataset's name is only shown, its folder named by its
//! ID, so it may hold what a file's name can't.

mod common;

use common::OnDisk;
use tetera_core::{ErrorKind, ManualClock};
use tetera_data_api::contract::{ORIGIN, frame, record, shape};
use tetera_data_api::{ArtifactKind, DatasetKind, DatasetSpec, NewArtifact, Place, Store};

/// What a folder holds, by name.
fn names_in(folder: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Names Windows can't hold: kept for its devices, the newer ones too, with or without an
/// extension; holding what a file's name can't; or too long, empty, or beginning or ending as
/// none may.
const REFUSED: [&str; 17] = [
    "CON",
    "nul.txt",
    "AUX .tar.gz",
    "COM0",
    "lpt0.csv",
    "COM¹",
    "lpt².jpg",
    "Com³",
    "a:b",
    "a\\b",
    "a/b",
    "what?",
    "star*",
    "trailing.",
    ".hidden",
    " leading",
    "",
];

#[test]
fn a_project_named_as_windows_cant_hold_is_refused() {
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let long = "x".repeat(65);
    for name in REFUSED.into_iter().chain([long.as_str()]) {
        let refused = store.create_project(name).unwrap_err();
        assert_eq!(
            refused.kind(),
            ErrorKind::InvalidArgument,
            "{name:?}: {refused}"
        );
        assert!(store.ensure_project(name).is_err(), "{name:?}");
    }
    assert!(store.projects().unwrap().is_empty());
    assert_eq!(names_in(&store.root), [".tetera"], "no folder is made");
}

#[test]
fn an_artifact_named_as_windows_cant_hold_is_refused() {
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let project = store.ensure_project("Slides").unwrap();
    let spec = DatasetSpec::new("tables", DatasetKind::Burst);
    let mut writer = store.begin(project.id, spec).unwrap();
    let table = |name: &str| NewArtifact::new(name, ArtifactKind::Table, "text/csv");
    for name in REFUSED {
        let refused = writer.attach(table(name), b"x").unwrap_err();
        assert_eq!(
            refused.kind(),
            ErrorKind::InvalidArgument,
            "{name:?}: {refused}"
        );
    }
    // Names Windows takes for one another's.
    writer.attach(table("Ärzte.csv"), b"x").unwrap();
    for same in ["ärzte.csv", "ÄRZTE.CSV"] {
        assert!(writer.attach(table(same), b"y").is_err(), "{same:?}");
    }
    let id = writer.id();
    let done = writer.finish().unwrap();
    assert_eq!(done.artifacts, 1);
    let folder = store.folder("Slides", id);
    assert_eq!(names_in(&folder.join("artifacts")), ["Ärzte.csv"]);
    let reader = store.read(id).unwrap();
    let artifacts = reader.artifacts().unwrap();
    assert_eq!(reader.artifact_bytes(artifacts[0].id).unwrap(), b"x");
}

#[test]
fn projects_whose_names_windows_takes_for_one_another_are_one() {
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let made = store.create_project("Ärzte").unwrap();
    for same in ["ärzte", "ÄRZTE"] {
        assert_eq!(
            store.create_project(same).unwrap_err().kind(),
            ErrorKind::InvalidArgument
        );
        assert_eq!(store.ensure_project(same).unwrap(), made);
    }
    assert_eq!(names_in(&store.root), [".tetera", "Ärzte"]);
}

#[test]
fn a_datasets_name_may_hold_what_a_files_cant() {
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let project = store.ensure_project("Slides").unwrap();
    for name in [
        "Kidney, H&E (20×)",
        "a/b\\c:d*e?f\"g<h>i|j",
        "CON",
        "COM¹",
        "trailing.",
    ] {
        let spec = DatasetSpec::new(name, DatasetKind::Capture).with_shape(shape());
        let mut writer = store.begin(project.id, spec).unwrap();
        writer
            .write(&frame(shape(), 1), record(Place::default()))
            .unwrap();
        let done = writer.finish().unwrap();
        let read = store.read(done.id).unwrap();
        assert_eq!(read.dataset().name, name);
        assert_eq!(read.spec().name, name);
        assert!(store.folder("Slides", done.id).is_dir(), "named by its ID");
    }
}
