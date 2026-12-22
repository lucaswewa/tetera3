//! A dataset reads back through `zarrs` as it was written: an OME-Zarr v3 image with OME-NGFF
//! 0.5's metadata, each frame a chunk compressed with zstd, a raw mosaic with its pattern;
//! and the store holds everything across a restart.

mod common;

use common::OnDisk;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::frame::BayerPattern;
use tetera_core::{ManualClock, PixelFormat, Um};
use tetera_data_api::contract::{ORIGIN, frame, record, shape};
use tetera_data_api::{
    ArtifactKind, DatasetKind, DatasetSpec, DatasetState, FrameShape, NewArtifact, Place, Query,
    Store,
};
use zarrs::array::Array;
use zarrs::filesystem::FilesystemStore;

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Checks `attrs` against OME-NGFF 0.5's rules for an image's multiscales (Tetera's): its
/// version; two to five axes, named once each, time first, then channel, then two or three
/// space axes last, with units the spec knows, if any; and each dataset's single scale, one
/// positive factor an axis.
fn check_ngff_05(attrs: &Value) {
    let ome = &attrs["ome"];
    assert_eq!(ome["version"], "0.5", "{attrs}");
    let ms = ome["multiscales"].as_array().expect("multiscales");
    assert!(!ms.is_empty());
    for m in ms {
        let axes = m["axes"].as_array().expect("axes");
        assert!((2..=5).contains(&axes.len()));
        let names: Vec<&str> = axes.iter().map(|a| a["name"].as_str().unwrap()).collect();
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "axes named once each");
        let types: Vec<&str> = axes
            .iter()
            .map(|a| a["type"].as_str().unwrap_or(""))
            .collect();
        let rank = |t: &str| match t {
            "time" => 0,
            "channel" => 1,
            "space" => 2,
            other => panic!("an axis of type {other:?}"),
        };
        assert!(
            types.windows(2).all(|w| rank(w[0]) <= rank(w[1])),
            "{types:?}"
        );
        let space = types.iter().filter(|t| **t == "space").count();
        assert!((2..=3).contains(&space));
        for a in axes {
            match (a["type"].as_str(), a["unit"].as_str()) {
                (Some("space"), Some(u)) => {
                    assert!(["micrometer", "millimeter", "nanometer"].contains(&u));
                }
                (Some("time"), Some(u)) => assert!(["second", "millisecond"].contains(&u)),
                // A length or a time that isn't known has no unit.
                (Some("channel" | "space" | "time"), None) => {}
                other => panic!("an axis {a}: {other:?}"),
            }
        }
        let datasets = m["datasets"].as_array().expect("datasets");
        assert!(!datasets.is_empty());
        for d in datasets {
            assert!(d["path"].is_string());
            let t = d["coordinateTransformations"].as_array().unwrap();
            assert_eq!(t.len(), 1);
            assert_eq!(t[0]["type"], "scale");
            let scale = t[0]["scale"].as_array().unwrap();
            assert_eq!(scale.len(), axes.len());
            assert!(scale.iter().all(|s| s.as_f64().is_some_and(|s| s > 0.0)));
        }
    }
}

#[test]
fn a_dataset_reads_back_through_zarrs_as_written() {
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let project = store.ensure_project("Slides").unwrap();
    let mut spec = DatasetSpec::new("Kidney, H&E (20×)", DatasetKind::Burst).with_shape(shape());
    spec.pixel_size = Some(Um(0.125));
    spec.planned = Some(10);
    let mut writer = store.begin(project.id, spec).unwrap();
    let frames: Vec<_> = (0..4).map(|n| frame(shape(), n)).collect();
    for (n, f) in (0..).zip(&frames) {
        writer.write(f, record(Place::burst(n))).unwrap();
    }
    // Fewer frames than planned: the image is cut to those written.
    let done = writer.finish().unwrap();
    let image = store.folder("Slides", done.id).join("image.ome.zarr");
    let group = read_json(&image.join("zarr.json"));
    assert_eq!(
        (group["zarr_format"].as_u64(), group["node_type"].as_str()),
        (Some(3), Some("group"))
    );
    let attributes = &group["attributes"];
    check_ngff_05(attributes);
    let multiscale = &attributes["ome"]["multiscales"][0];
    assert_eq!(multiscale["name"], "Kidney, H&E (20×)");
    let scale = &multiscale["datasets"][0]["coordinateTransformations"][0]["scale"];
    assert_eq!(*scale, json!([1.0, 1.0, 0.125, 0.125]));
    let raw = json!({"kind": "bayer16", "pattern": "RGGB", "significant_bits": 12});
    assert_eq!(
        attributes["tetera"]["shape"]["format"], raw,
        "the mosaic's pattern is kept"
    );
    let array = read_json(&image.join("0").join("zarr.json"));
    assert_eq!(array["node_type"], "array");
    assert_eq!(array["shape"], json!([4, 1, 4, 6]));
    assert_eq!(
        array["chunk_grid"]["configuration"]["chunk_shape"],
        json!([1, 1, 4, 6])
    );
    assert_eq!(array["dimension_names"], json!(["t", "c", "y", "x"]));
    assert_eq!(array["data_type"], "uint16");
    assert!(
        array["codecs"].to_string().contains("zstd"),
        "{}",
        array["codecs"]
    );
    assert_eq!(array["attributes"]["tetera"]["shape"]["format"], raw);

    // zarrs, on its own, reads each frame back, the camera's samples as they were.
    let zarr = Arc::new(FilesystemStore::new(&image).unwrap());
    let opened = Array::open(zarr, "/0").unwrap();
    assert_eq!(opened.shape(), [4, 1, 4, 6]);
    for (t, f) in (0..).zip(&frames) {
        let samples = opened.retrieve_chunk::<Vec<u16>>(&[t, 0, 0, 0]).unwrap();
        let packed = shape().pack(f).unwrap();
        let (words, _) = packed.as_chunks::<2>();
        let want: Vec<u16> = words.iter().map(|w| u16::from_le_bytes(*w)).collect();
        assert_eq!(samples, want, "frame {t}");
    }
}

#[test]
fn each_kind_of_frame_reads_back_as_it_was_given() {
    let formats = [
        PixelFormat::Bayer8 {
            pattern: BayerPattern::Bggr,
        },
        PixelFormat::bayer16(BayerPattern::Grbg, 10).unwrap(),
        PixelFormat::Mono8,
        PixelFormat::mono16(14).unwrap(),
        PixelFormat::Rgb8,
        PixelFormat::Rgb16,
    ];
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let project = store.ensure_project("Formats").unwrap();
    for format in formats {
        let shape = FrameShape::new(format, 7, 3).unwrap();
        let spec = DatasetSpec::new(format!("{format:?}"), DatasetKind::Capture).with_shape(shape);
        let mut writer = store.begin(project.id, spec).unwrap();
        let given = frame(shape, 3);
        writer.write(&given, record(Place::default())).unwrap();
        let done = writer.finish().unwrap();
        let reader = store.read(done.id).unwrap();
        assert_eq!(
            reader.pixels(0).unwrap(),
            shape.pack(&given).unwrap(),
            "{format:?}"
        );
        let image = store.folder("Formats", done.id).join("image.ome.zarr");
        let array = read_json(&image.join("0").join("zarr.json"));
        let channels = format.samples_per_pixel();
        assert_eq!(array["shape"], json!([1, channels, 3, 7]), "{format:?}");
    }
}

#[test]
fn everything_is_there_after_a_restart() {
    let clock = ManualClock::new(ORIGIN);
    let first = OnDisk::new(clock.clone());
    let slides = first.ensure_project("Slides").unwrap();
    let blood = first.ensure_project("Blood").unwrap();
    let spec = |kind: DatasetKind| DatasetSpec::new(kind.name(), kind).with_shape(shape());
    let complete = {
        let mut writer = first.begin(slides.id, spec(DatasetKind::Burst)).unwrap();
        for n in 0..3 {
            clock.advance(Duration::from_secs(1));
            writer
                .write(&frame(shape(), n), record(Place::burst(n)))
                .unwrap();
        }
        writer
            .attach(NewArtifact::thumbnail_jpeg(), b"jpeg")
            .unwrap();
        writer.finish().unwrap()
    };
    let abandoned = {
        let mut writer = first.begin(blood.id, spec(DatasetKind::Stack)).unwrap();
        let place = Place::plane(0, Um(0.5));
        writer.write(&frame(shape(), 9), record(place)).unwrap();
        writer.abandon("the stage stalled").unwrap()
    };
    let result = {
        let table = NewArtifact::new("cells.csv", ArtifactKind::Table, "text/csv");
        let mut result_spec = DatasetSpec::new("counted", DatasetKind::Result);
        result_spec.source = Some(complete.id);
        let mut writer = first.begin(slides.id, result_spec).unwrap();
        writer.attach(table, b"n\n12\n").unwrap();
        writer.finish().unwrap()
    };
    let projects = first.projects().unwrap();
    let all = first.list(&Query::default()).unwrap();
    let frames = first.read(complete.id).unwrap().frames(0, 9).unwrap();
    // The store stops, and starts again, on the same folder.
    let again = first.restart(clock);
    assert_eq!(again.projects().unwrap(), projects);
    assert_eq!(again.list(&Query::default()).unwrap(), all);
    for (id, state) in [
        (complete.id, DatasetState::Complete),
        (abandoned.id, DatasetState::Incomplete),
        (result.id, DatasetState::Complete),
    ] {
        assert_eq!(again.get(id).unwrap().state, state);
    }
    let reader = again.read(complete.id).unwrap();
    assert_eq!(reader.frames(0, 9).unwrap(), frames);
    let thumbnail = reader.dataset().thumbnail.unwrap();
    assert_eq!(reader.artifact_bytes(thumbnail).unwrap(), b"jpeg");
    assert_eq!(again.get(abandoned.id).unwrap(), abandoned);
    // Deleting the source after the restart takes its result too.
    again.delete(complete.id).unwrap();
    assert!(again.get(result.id).is_err());
    assert_eq!(again.list(&Query::default()).unwrap().total, 1);
}

#[test]
fn a_records_numbers_read_back_exactly() {
    // Awkward ones: the first is what P0.11 found serde_json's quick parser reads a unit off.
    let awkward = [
        9.847734256070459e26,
        0.1 + 0.2,
        -1234.5678901234567,
        f64::MIN_POSITIVE,
    ];
    let store = OnDisk::new(ManualClock::new(ORIGIN));
    let project = store.ensure_project("Slides").unwrap();
    let spec = DatasetSpec::new("burst", DatasetKind::Burst).with_shape(shape());
    let mut writer = store.begin(project.id, spec).unwrap();
    let mut written = Vec::new();
    for (n, x) in (0..).zip(awkward) {
        let mut kept = record(Place::burst(n));
        kept.stage = Some(tetera_core::StagePos {
            x: Um(x),
            y: Um(-x),
            z: Um(x / 3.0),
        });
        writer.write(&frame(shape(), n), kept.clone()).unwrap();
        written.push(kept);
    }
    let done = writer.finish().unwrap();
    drop(writer);
    let again = store.restart(ManualClock::new(ORIGIN));
    let read = again.read(done.id).unwrap().frames(0, 9).unwrap();
    for (entry, kept) in read.iter().zip(&written) {
        assert_eq!(&entry.record, kept);
        let (got, want) = (entry.record.stage.unwrap(), kept.stage.unwrap());
        assert_eq!(got.x.0.to_bits(), want.x.0.to_bits());
    }
    assert_eq!(read.len(), awkward.len());
}
