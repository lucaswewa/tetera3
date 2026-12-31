//! Paths past 260 characters, whether or not Windows' long paths are on (on the instrument's
//! laptop they are off): a dataset is written and read back, its artifacts in parts among
//! what it holds, its index is kept there too, and both are there after a restart. SQLite's own VFS for Windows holds a path of up to 1,040
//! bytes, even through `\\?\`; the store's index is opened through its `win32-longpath` VFS,
//! which holds any, and the longest path here is past what the other holds.

mod common;

use common::{OnDisk, Scratch};
use std::path::PathBuf;
use std::sync::Arc;
use tetera_core::ManualClock;
use tetera_data_api::contract::{ORIGIN, frame, record, shape};
use tetera_data_api::{ArtifactKind, DatasetKind, DatasetSpec, NewArtifact, Place, Query, Store};
use zarrs::array::Array;
use zarrs::filesystem::FilesystemStore;

/// Writes a dataset in a store whose folder's path is past `past` characters, and reads it
/// back, before and after a restart; deleting it after.
fn written_and_read_back(past: usize) {
    let (scratch, root) = Scratch::long("long", past);
    let clock = ManualClock::new(ORIGIN);
    let store = OnDisk::at(scratch, root.clone(), clock.clone());
    let name = "A project named with the most characters a name may have - 64 of";
    assert_eq!(name.chars().count(), tetera_data_api::name::MAX_NAME);
    let project = store.ensure_project(name).unwrap();
    let spec = DatasetSpec::new("Long", DatasetKind::Burst).with_shape(shape());
    let mut writer = store.begin(project.id, spec).unwrap();
    let frames: Vec<_> = (0..2).map(|n| frame(shape(), n)).collect();
    for (n, f) in (0..).zip(&frames) {
        writer.write(f, record(Place::burst(n))).unwrap();
    }
    let thumbnail = NewArtifact::thumbnail_jpeg();
    writer.attach(thumbnail, b"jpeg").unwrap();
    // A part named with the most characters a part's name may have.
    let long = ["a", "b", "c"].map(|c| c.repeat(64)).join("/");
    let part = format!("{long}/{}.jpeg", "t".repeat(55));
    assert_eq!(part.chars().count(), tetera_data_api::name::MAX_PART_NAME);
    let pyramid = NewArtifact::new("p.dzi", ArtifactKind::Pyramid, "application/xml");
    let mut parts = writer.attach_parts(pyramid).unwrap();
    parts.part(&part, b"tile").unwrap();
    let parted = parts.finish(b"<Image/>").unwrap();
    drop(parts);
    let done = writer.finish().unwrap();
    drop(writer);

    let index = root.join(".tetera").join("index.db");
    let folder = store.folder(name, done.id);
    let image = folder.join("image.ome.zarr");
    let chunk = ["0", "c", "1", "0", "0", "0"];
    let chunk = chunk.iter().fold(image.clone(), |p, c| p.join(c));
    let tile = part
        .split('/')
        .fold(folder.join("artifacts"), |p, c| p.join(c));
    let paths: [PathBuf; 4] = [index, chunk, folder.join("frames.jsonl"), tile];
    for path in &paths {
        assert!(path.as_os_str().len() > past, "{}", path.display());
        assert!(path.is_file(), "{}", path.display());
    }
    let check = |store: &dyn Store| {
        let reader = store.read(done.id).unwrap();
        assert_eq!(reader.dataset(), &done);
        assert_eq!(reader.frames(0, 9).unwrap().len(), 2);
        for (n, f) in (0..).zip(&frames) {
            assert_eq!(reader.pixels(n).unwrap(), shape().pack(f).unwrap());
        }
        let thumbnail = done.thumbnail.unwrap();
        assert_eq!(reader.artifact_bytes(thumbnail).unwrap(), b"jpeg");
        let id = parted.artifact.id;
        assert_eq!(reader.artifact_part(id, &part).unwrap(), b"tile");
        assert_eq!(reader.parts().unwrap(), std::slice::from_ref(&parted));
        let listed = store.list(&Query::default()).unwrap().datasets;
        assert_eq!(listed, std::slice::from_ref(&done));
    };
    check(&store);
    // zarrs, on its own, at the long path.
    let zarr = Arc::new(FilesystemStore::new(&image).unwrap());
    let array = Array::open(zarr, "/0").unwrap();
    assert_eq!(array.shape(), [2, 1, 4, 6]);
    // The index, and everything else, after a restart.
    let again = store.restart(clock);
    check(&again);
    again.delete(done.id).unwrap();
    assert!(!folder.exists());
}

#[test]
fn a_dataset_past_260_characters_is_written_and_read_back_with_its_index() {
    written_and_read_back(260);
}

#[test]
fn and_past_what_sqlites_own_vfs_holds() {
    written_and_read_back(1_100);
}
