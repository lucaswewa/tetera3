//! Paths past 260 characters, whether or not Windows' long paths are on (on the instrument's
//! laptop they are off): a dataset is written and read back, its index is kept there too, and
//! both are there after a restart.

mod common;

use common::{OnDisk, Scratch};
use std::sync::Arc;
use tetera_core::ManualClock;
use tetera_data_api::contract::{ORIGIN, frame, record, shape};
use tetera_data_api::{DatasetKind, DatasetSpec, NewArtifact, Place, Query, Store};
use zarrs::array::Array;
use zarrs::filesystem::FilesystemStore;

#[test]
fn a_dataset_past_260_characters_is_written_and_read_back_with_its_index() {
    let (scratch, root) = Scratch::long("long");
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
    writer
        .attach(NewArtifact::thumbnail_jpeg(), b"jpeg")
        .unwrap();
    let done = writer.finish().unwrap();
    drop(writer);

    let index = root.join(".tetera").join("index.db");
    let folder = store.folder(name, done.id);
    let image = folder.join("image.ome.zarr");
    let chunk = image
        .join("0")
        .join("c")
        .join("1")
        .join("0")
        .join("0")
        .join("0");
    for path in [&index, &chunk, &folder.join("frames.jsonl")] {
        assert!(path.as_os_str().len() > 260, "{}", path.display());
        assert!(path.is_file(), "{}", path.display());
    }
    assert!(chunk.as_os_str().len() > 400, "{}", chunk.as_os_str().len());
    let check = |store: &dyn Store| {
        let reader = store.read(done.id).unwrap();
        assert_eq!(reader.dataset(), &done);
        assert_eq!(reader.frames(0, 9).unwrap().len(), 2);
        for (n, f) in (0..).zip(&frames) {
            assert_eq!(reader.pixels(n).unwrap(), shape().pack(f).unwrap());
        }
        assert_eq!(
            reader.artifact_bytes(done.thumbnail.unwrap()).unwrap(),
            b"jpeg"
        );
        assert_eq!(
            store.list(&Query::default()).unwrap().datasets,
            vec![done.clone()]
        );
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
