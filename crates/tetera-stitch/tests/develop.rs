//! A scan's tiles developed (P4.03): through the calibration set the scan names, its dark and
//! its flat taken out, and without one, as a capture's preview is, said; a version the sets no
//! longer keep, through the set's current one, said; a set they no longer keep, as a preview,
//! said; a site that is a stack, its middle plane; and a scan that can't be placed, refused.
//! On the simulator in the tests' own process, on a `ManualClock`.

mod bench;

use bench::{Bench, Grid, scan};
use serde_json::json;
use std::sync::Arc;
use tetera_ext_api::core::{Frame, Id, StagePos, Um};
use tetera_ext_api::data::record::{Plane, Site};
use tetera_ext_api::data::{
    Dataset, DatasetKind, DatasetSpec, FrameRecord, MemoryStore, Place, Store,
};
use tetera_imaging::Image;
use tetera_sim_camera::SimCameraSettings;
use tetera_sim_sample::{GlassConfig, SpecimenConfig};
use tetera_stitch::develop::Development;
use tetera_stitch::scan::{Named, Scan};

/// A small sensor, for speed, at the simulator's defaults otherwise: its vignetting and its
/// light's unevenness on.
fn small(specimen: SpecimenConfig) -> SimCameraSettings {
    SimCameraSettings {
        width: 320,
        height: 240,
        specimen,
        ..SimCameraSettings::default()
    }
}

/// The light of `tile`'s middle, and of its corners, each a square of a tenth of its width:
/// sRGB's curve undone, red, green and blue alike.
fn middle_and_corners(tile: &Image<u8>) -> (f64, f64) {
    let (w, h) = (tile.width(), tile.height());
    let side = w / 10;
    let linear = |v: u8| {
        let c = f64::from(v) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let mean = |x0: u32, y0: u32| {
        let mut sum = 0.0;
        for y in y0..y0 + side {
            let row = tile.row(y);
            sum += (row[x0 as usize * 3..(x0 + side) as usize * 3].iter())
                .map(|&v| linear(v))
                .sum::<f64>();
        }
        sum / f64::from(side * side * 3)
    };
    let middle = mean((w - side) / 2, (h - side) / 2);
    let corners = [(0, 0), (w - side, 0), (0, h - side), (w - side, h - side)]
        .map(|(x, y)| mean(x, y))
        .iter()
        .sum::<f64>()
        / 4.0;
    (middle, corners)
}

#[test]
fn a_tile_is_developed_through_its_scans_set_and_without_one_as_a_preview_is() {
    let bench = Bench::new(&small(SpecimenConfig::Glass(GlassConfig::default())));
    bench.expose(5);
    let (sets, named) = bench.calibrated("develop", 8);
    let taken = scan(&bench, &Grid::default(), Some(named));
    let reader = taken.reader();
    let scan = Scan::read(&*reader).unwrap();
    let through = Development::of(scan.calibration, &sets);
    assert_eq!(through.version(), Some((named.set, named.version)));
    // Through the set: the glass even, its vignetting and the light's unevenness divided out.
    let tile = scan.develop(&*reader, &through, 0).unwrap();
    assert_eq!(
        (tile.width(), tile.height(), tile.channels()),
        (320, 240, 3)
    );
    let (middle, corners) = middle_and_corners(&tile);
    assert!(
        (corners / middle - 1.0).abs() < 0.02,
        "{corners} at the corners, {middle} in the middle"
    );
    assert!(through.said().is_empty(), "{:?}", through.said());
    // Without one, as a capture's preview is: the corners darker, and said.
    let preview = Development::of(None, &sets);
    assert_eq!(preview.version(), None);
    let tile = scan.develop(&*reader, &preview, 0).unwrap();
    let (middle, corners) = middle_and_corners(&tile);
    assert!(corners < 0.92 * middle, "{corners} against {middle}");
    let said = preview.said().join(" ");
    assert!(said.contains("names no calibration set"), "{said}");

    // In the dark, through the set: its dark taken out, black; as a preview, its offset left.
    bench.lit(false);
    let dark = scan_of_one(&bench, Some(named));
    let reader = dark.store.read(dark.dataset).unwrap();
    let scan = Scan::read(&*reader).unwrap();
    let mean = |tile: &Image<u8>| {
        tile.samples().iter().map(|&v| f64::from(v)).sum::<f64>() / tile.samples().len() as f64
    };
    let through = mean(
        &scan
            .develop(&*reader, &through_of(&sets, named), 0)
            .unwrap(),
    );
    let left = mean(&scan.develop(&*reader, &Development::preview(), 0).unwrap());
    assert!(
        through < 4.0 && left > through + 4.0,
        "{through} through the set, {left} without"
    );
}

/// A development through `named`, of `sets`.
fn through_of(sets: &Arc<tetera_store::calibration::Calibrations>, named: Named) -> Development {
    Development::of(Some(named), sets)
}

/// A scan of one site, taken by `bench`, naming `calibration`.
fn scan_of_one(bench: &Bench, calibration: Option<Named>) -> bench::Taken {
    let one = Grid {
        columns: 1,
        rows: 1,
        ..Grid::default()
    };
    scan(bench, &one, calibration)
}

#[test]
fn a_version_or_a_set_the_sets_no_longer_keep_is_said() {
    let bench = Bench::new(&small(SpecimenConfig::Glass(GlassConfig::default())));
    let (sets, named) = bench.calibrated("versions", 2);
    // A version gone: the set's current one, said.
    let gone = Named {
        version: named.version + 7,
        ..named
    };
    let current = Development::of(Some(gone), &sets);
    assert_eq!(current.version(), Some((named.set, named.version)));
    let said = current.said().join(" ");
    assert!(
        said.contains("no longer keeps") && said.contains("current one"),
        "{said}"
    );
    // A set gone: as a preview is, said.
    let other = Named {
        set: named.set + 1,
        ..named
    };
    let preview = Development::of(Some(other), &sets);
    assert_eq!(preview.version(), None);
    let said = preview.said().join(" ");
    assert!(said.contains("no longer keep"), "{said}");
    // Either develops a tile.
    let taken = scan_of_one(&bench, Some(gone));
    let reader = taken.reader();
    let scan = Scan::read(&*reader).unwrap();
    for development in [&current, &preview] {
        let tile = scan.develop(&*reader, development, 0).unwrap();
        assert_eq!((tile.width(), tile.height()), (320, 240));
    }
}

/// A scan of `sites` sites, each a stack whose planes are at `offsets` µm, in that order,
/// all `frame`; and its spec as `spec` makes it.
fn stacks(
    frame: &Frame,
    sites: u32,
    offsets: &[f64],
    spec: impl FnOnce(DatasetSpec) -> DatasetSpec,
) -> (MemoryStore, Id<Dataset>) {
    let clock = Arc::new(tetera_ext_api::core::ManualClock::default());
    let store = MemoryStore::new(clock);
    let project = store.ensure_project("stitching").unwrap();
    let shape = tetera_ext_api::data::FrameShape::of(frame.layout());
    let mut base = DatasetSpec::new("stacks", DatasetKind::Scan).with_shape(shape);
    base.camera_to_stage = Some(tetera_ext_api::core::Affine2::new(
        -0.24, 0.0, 0.0, 0.0, -0.24, 0.0,
    ));
    let mut writer = store.begin(project.id, spec(base)).unwrap();
    for site in 0..sites {
        for (index, &offset) in offsets.iter().enumerate() {
            let record = FrameRecord {
                stage: Some(StagePos::new(
                    Um(f64::from(site) * 50.0),
                    Um(0.0),
                    Um(offset),
                )),
                place: Place {
                    site: Some(Site {
                        index: site,
                        column: Some(site),
                        row: Some(0),
                    }),
                    plane: Some(Plane {
                        index: index as u32,
                        offset: Um(offset),
                    }),
                    ..Place::default()
                },
                ..FrameRecord::default()
            };
            writer.write(frame, record).unwrap();
        }
    }
    let id = writer.finish().unwrap().id;
    (store, id)
}

#[test]
fn a_site_that_is_a_stack_gives_its_middle_plane() {
    let bench = Bench::new(&small(SpecimenConfig::default()));
    let frame = bench.snap();
    // Three planes, written from the top, the bottom, then the middle: the middle's.
    let (store, id) = stacks(&frame, 2, &[2.0, -2.0, 0.0], |s| s);
    let scan = Scan::read(&*store.read(id).unwrap()).unwrap();
    assert_eq!(scan.tiles.len(), 2);
    for (site, tile) in scan.tiles.iter().enumerate() {
        assert_eq!(tile.planes, 3);
        assert_eq!(tile.frame, site as u64 * 3 + 2);
        assert_eq!(tile.site.index, site as u32);
        assert_eq!(tile.stage.x, site as f64 * 50.0);
    }
    // Two planes: the upper of the two middles.
    let (store, id) = stacks(&frame, 1, &[1.0, -1.0], |s| s);
    let scan = Scan::read(&*store.read(id).unwrap()).unwrap();
    assert_eq!(scan.tiles[0].frame, 0);
    // A site of one frame: that one.
    let (store, id) = stacks(&frame, 3, &[0.0], |s| s);
    let scan = Scan::read(&*store.read(id).unwrap()).unwrap();
    let frames: Vec<u64> = scan.tiles.iter().map(|t| t.frame).collect();
    assert_eq!(frames, [0, 1, 2]);
    assert_eq!(scan.calibration, None);
    assert_eq!(scan.frames().unwrap().len(), 3);
}

#[test]
fn a_scan_that_cant_be_placed_or_names_its_set_wrongly_is_refused() {
    let bench = Bench::new(&small(SpecimenConfig::default()));
    let frame = bench.snap();
    let refused = |spec: fn(DatasetSpec) -> DatasetSpec| {
        let (store, id) = stacks(&frame, 2, &[0.0], spec);
        Scan::read(&*store.read(id).unwrap())
            .unwrap_err()
            .to_string()
    };
    let said = refused(|mut s| {
        s.camera_to_stage = None;
        s
    });
    assert!(said.contains("map the camera to the stage first"), "{said}");
    let said = refused(|mut s| {
        s.metadata = json!({"calibration": {"set": "the first"}});
        s
    });
    assert!(said.contains("not a set and a version"), "{said}");
    // A mapping that can't be undone places nothing.
    let (store, id) = stacks(&frame, 2, &[0.0], |mut s| {
        s.camera_to_stage = Some(tetera_ext_api::core::Affine2::new(
            0.24, 0.48, 0.0, 0.12, 0.24, 0.0,
        ));
        s
    });
    let scan = Scan::read(&*store.read(id).unwrap()).unwrap();
    let said = scan.frames().unwrap_err().to_string();
    assert!(said.contains("can't be undone"), "{said}");
    // Named rightly, it is read.
    let (store, id) = stacks(&frame, 1, &[0.0], |mut s| {
        s.metadata = json!({"calibration": {"set": 3, "version": 5}, "other": true});
        s
    });
    let scan = Scan::read(&*store.read(id).unwrap()).unwrap();
    assert_eq!(scan.calibration, Some(Named { set: 3, version: 5 }));
}
