//! Deleting a dataset moves its folder, and its results', to the store's trash, and empties it
//! after: a folder that can't be moved, as a file in it is open, changes nothing. A reader of a
//! dataset deleted since says it is gone, and one whose files were changed by hand says they are
//! damaged, rather than read what isn't the dataset.

mod common;

use common::OnDisk;
use tetera_core::{ErrorKind, Id, ManualClock};
use tetera_data_api::contract::{ORIGIN, frame, record, shape};
use tetera_data_api::{
    ArtifactKind, Dataset, DatasetKind, DatasetSpec, NewArtifact, Place, Project, Store,
};

/// A burst of two frames with a thumbnail, finished.
fn burst(store: &OnDisk, project: Id<Project>) -> Dataset {
    let spec = DatasetSpec::new("burst", DatasetKind::Burst).with_shape(shape());
    let mut writer = store.begin(project, spec).unwrap();
    for n in 0..2 {
        writer
            .write(&frame(shape(), n), record(Place::burst(n)))
            .unwrap();
    }
    writer
        .attach(NewArtifact::thumbnail_jpeg(), b"jpeg")
        .unwrap();
    writer.finish().unwrap()
}

/// A result of `source`: a table, finished.
fn result_of(store: &OnDisk, project: Id<Project>, source: Id<Dataset>) -> Dataset {
    let mut spec = DatasetSpec::new("counted", DatasetKind::Result);
    spec.source = Some(source);
    let mut writer = store.begin(project, spec).unwrap();
    let table = NewArtifact::new("cells.csv", ArtifactKind::Table, "text/csv");
    writer.attach(table, b"n\n12\n").unwrap();
    writer.finish().unwrap()
}

#[test]
fn a_delete_whose_folder_cant_be_moved_changes_nothing() {
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let project = store.ensure_project("Slides").unwrap();
    let source = burst(&store, project.id);
    let result = result_of(&store, project.id, source.id);
    // Windows moves no folder with a file open in it: a viewer's, say.
    let held = store.folder("Slides", source.id).join("metadata.json");
    let held = std::fs::File::open(held).unwrap();
    let changes = store.subscribe();
    let refused = store.delete(source.id).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Busy, "{refused}");
    // The result's folder, moved first, is put back.
    for id in [source.id, result.id] {
        assert!(store.get(id).is_ok());
        assert!(store.folder("Slides", id).is_dir());
    }
    let reader = store.read(result.id).unwrap();
    let artifacts = reader.artifacts().unwrap();
    assert_eq!(reader.artifact_bytes(artifacts[0].id).unwrap(), b"n\n12\n");
    assert!(changes.try_recv().is_err(), "nothing is told");
    drop(held);
    store.delete(source.id).unwrap();
    for id in [source.id, result.id] {
        assert_eq!(store.get(id).unwrap_err().kind(), ErrorKind::NotFound);
        assert!(!store.folder("Slides", id).exists());
    }
    let trash = store.root.join(".tetera").join("trash");
    assert_eq!(
        std::fs::read_dir(trash).unwrap().count(),
        0,
        "the trash is emptied"
    );
}

#[test]
fn a_dataset_whose_folder_is_gone_is_deleted_still() {
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let project = store.ensure_project("Slides").unwrap();
    let source = burst(&store, project.id);
    std::fs::remove_dir_all(store.folder("Slides", source.id)).unwrap();
    store.delete(source.id).unwrap();
    assert_eq!(
        store.get(source.id).unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn a_reader_of_a_dataset_deleted_since_says_it_is_gone() {
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let project = store.ensure_project("Slides").unwrap();
    let source = burst(&store, project.id);
    let early = store.read(source.id).unwrap();
    // One read before, so that what it opens once is open.
    assert_eq!(early.frames(0, 1).unwrap().len(), 1);
    assert!(early.pixels(0).is_ok());
    let late = store.read(source.id).unwrap();
    store.delete(source.id).unwrap();
    for reader in [&early, &late] {
        assert_eq!(reader.dataset(), &source, "its record is as it was");
        let thumbnail = source.thumbnail.unwrap();
        for gone in [
            reader.frames(1, 1).map(|_| ()).unwrap_err(),
            reader.pixels(1).map(|_| ()).unwrap_err(),
            reader.artifacts().map(|_| ()).unwrap_err(),
            reader.artifact_bytes(thumbnail).map(|_| ()).unwrap_err(),
        ] {
            assert_eq!(gone.kind(), ErrorKind::NotFound, "{gone}");
            assert!(gone.message().contains("deleted"), "{gone}");
        }
    }
}

#[test]
fn a_dataset_whose_files_were_changed_by_hand_is_said_to_be_damaged() {
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let project = store.ensure_project("Slides").unwrap();
    let source = burst(&store, project.id);
    let folder = store.folder("Slides", source.id);
    let entries = std::fs::read_to_string(folder.join("frames.jsonl")).unwrap();
    let first = entries.lines().next().unwrap();
    std::fs::write(folder.join("frames.jsonl"), format!("{first}\n")).unwrap();
    std::fs::write(folder.join("artifacts").join("thumbnail.jpg"), b"jpe").unwrap();
    let chunk = ["image.ome.zarr", "0", "c", "1", "0", "0", "0"];
    std::fs::remove_file(chunk.iter().fold(folder.clone(), |p, c| p.join(c))).unwrap();
    let reader = store.read(source.id).unwrap();
    for damaged in [
        reader.frames(0, 9).map(|_| ()).unwrap_err(),
        reader.pixels(1).map(|_| ()).unwrap_err(),
        reader
            .artifact_bytes(source.thumbnail.unwrap())
            .map(|_| ())
            .unwrap_err(),
    ] {
        assert_eq!(damaged.kind(), ErrorKind::Internal, "{damaged}");
    }
    // What is whole reads.
    assert_eq!(reader.frames(0, 1).unwrap().len(), 1);
    assert!(reader.pixels(0).is_ok());
    // An artifact's record cut by hand, too.
    std::fs::write(folder.join("artifacts.jsonl"), b"").unwrap();
    let reader = store.read(source.id).unwrap();
    let cut = reader.artifacts().unwrap_err();
    assert_eq!(cut.kind(), ErrorKind::Internal, "{cut}");
}
