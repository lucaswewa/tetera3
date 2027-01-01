//! The live stitching preview (P4.05) on the simulator's scans, in the test's own process:
//! P4.03's bench, the HAL's fake stage and light and the simulated camera imaging through them
//! on a `ManualClock`; each scan written to the in-memory store a site at a time, as a scan's
//! workflow writes one, and its live mosaic drawn by the follower as each frame comes.
//!
//! Against the simulator's truths: each tile drawn exactly where the stage put it, −M⁻¹ · s,
//! and so within the stage's error of where it truly is, on the defaults and with the camera
//! turned on its mount; and the tissue, calibrated, its tiles developed through the set the
//! scan names.

mod bench;

use bench::{Bench, Grid, NET, off};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tetera_ext_api::core::{Id, PointPx, StagePos, Um, VectorPx, VectorUm};
use tetera_ext_api::data::record::Site;
use tetera_ext_api::data::{
    Dataset, DatasetKind, DatasetSpec, FrameRecord, MemoryStore, Place, Store,
};
use tetera_sim_camera::SimCameraSettings;
use tetera_sim_sample::{SpecimenConfig, TissueConfig};
use tetera_stitch::live::{Drawing, LONGEST, Live, Said};
use tetera_stitch::scan::Named;
use tetera_store::calibration::Calibrations;
use tetera_testkit::wait::until_blocking;

/// A scan the simulator took a site at a time, followed by the live preview as it was written.
struct Followed {
    dataset: Id<Dataset>,
    /// Each site's drawing, as the follower drew it once the site's frame was written.
    drawings: Vec<Drawing>,
    /// Where the stage read at each site, µm.
    stages: Vec<VectorUm>,
    /// Where each site's frame truly lies ([`Bench::truly`]).
    truth: Vec<PointPx>,
    /// The drawing once the scan finished.
    last: Drawing,
    said: Vec<Said>,
}

/// `grid` scanned by `bench`, a site at a time, as P4.03's `bench::scan` scans it, into a store
/// the live preview follows, its tiles developed through `sets`: the scan naming
/// `calibration`.
fn followed(
    bench: &Bench,
    grid: &Grid,
    calibration: Option<Named>,
    sets: Option<Arc<Calibrations>>,
) -> Followed {
    let store = Arc::new(MemoryStore::new(bench.shared.clone()));
    let said = Arc::new(Mutex::new(Vec::new()));
    let told = said.clone();
    let live = Live::new(store.clone(), sets, move |s| told.lock().unwrap().push(s));
    live.follow().unwrap();
    let project = store.ensure_project("stitching").unwrap();
    let camera_to_stage = bench.camera_to_stage();
    let shape = bench.shape();
    let n = grid.columns * grid.rows;
    let mut spec = DatasetSpec::new("scan", DatasetKind::Scan).with_shape(shape);
    spec.planned = Some(u64::from(n));
    spec.camera_to_stage = Some(camera_to_stage);
    spec.pixel_size = Some(Um(camera_to_stage.determinant().abs().sqrt()));
    if let Some(named) = calibration {
        spec.metadata = json!({"calibration": named});
    }
    let mut writer = store.begin(project.id, spec).unwrap();
    let dataset = writer.id();
    let step = |n: u32, side: u32| (f64::from(side) * (1.0 - grid.overlap)).round() * f64::from(n);
    let (mut drawings, mut stages, mut truth) = (Vec::new(), Vec::new(), Vec::new());
    for k in 0..n {
        let row = k / grid.columns;
        let along = k % grid.columns;
        let column = if row.is_multiple_of(2) {
            along
        } else {
            grid.columns - 1 - along
        };
        let moved = camera_to_stage.apply_vector(VectorPx::new(
            -step(column, shape.width),
            -step(row, shape.height),
        ));
        let (x, y) = (grid.at.0 + moved.x, grid.at.1 + moved.y);
        let f = f64::from(k);
        let (ex, ey) = (
            grid.error * (1.7 * f + 0.3).sin(),
            grid.error * (2.3 * f + 0.7).cos(),
        );
        bench.to(x + ex, y + ey);
        let frame = bench.snap();
        truth.push(bench.truly());
        stages.push(VectorUm::new(x, y));
        let z = bench.camera.truth().expect("its truth").stage.z;
        let record = FrameRecord {
            stage: Some(StagePos::new(Um(x), Um(y), z)),
            place: Place {
                site: Some(Site {
                    index: k,
                    column: Some(column),
                    row: Some(row),
                }),
                ..Place::default()
            },
            ..FrameRecord::default()
        };
        let index = writer.write(&frame, record).unwrap();
        drop(frame);
        let what = format!("the live mosaic of frame {index}");
        let drawing = until_blocking(&what, NET, || {
            (live.latest(dataset)).filter(|d| d.outline.frames > index)
        })
        .unwrap();
        drawings.push(drawing);
    }
    writer.finish().unwrap();
    let last = until_blocking("the live mosaic, finished", NET, || {
        (live.latest(dataset)).filter(|d| d.outline.finished)
    })
    .unwrap();
    let said = said.lock().unwrap().clone();
    Followed {
        dataset,
        drawings,
        stages,
        truth,
        last,
        said,
    }
}

/// Where `drawing` draws each of its tiles, back in the frames' pixels, along the camera's
/// axes: its places over its scale.
fn drawn(drawing: &Drawing) -> Vec<PointPx> {
    let scale = drawing.outline.scale;
    (drawing.outline.tiles.iter())
        .map(|t| PointPx::new(t.x / scale, t.y / scale))
        .collect()
}

/// That each of `followed`'s drawings shows its frames so far, each exactly where its stage
/// position puts it back through `bench`'s camera–stage mapping, the longer side within
/// [`LONGEST`]; and within the stage's error, `grid.error`, of where it truly lies.
fn assert_each_where_its_stage_puts_it(followed: &Followed, bench: &Bench, grid: &Grid) {
    let m = bench.camera_to_stage();
    let det = m.xx * m.yy - m.xy * m.yx;
    // −M⁻¹ · s, worked out here rather than by the library.
    let back = |s: &VectorUm| {
        PointPx::new(
            -(m.yy * s.x - m.xy * s.y) / det,
            -(-m.yx * s.x + m.xx * s.y) / det,
        )
    };
    let pixel = det.abs().sqrt();
    let mut scale = 1.0;
    for (k, drawing) in followed.drawings.iter().enumerate() {
        let outline = &drawing.outline;
        let frames: Vec<u64> = outline.tiles.iter().map(|t| t.frame).collect();
        assert_eq!(frames, (0..=k as u64).collect::<Vec<_>>());
        assert!(outline.width.max(outline.height) <= LONGEST, "{outline:?}");
        assert!(outline.scale <= scale, "{} after {scale}", outline.scale);
        scale = outline.scale;
        let expected: Vec<PointPx> = followed.stages[..=k].iter().map(back).collect();
        let least = (
            expected.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
            expected.iter().map(|p| p.y).fold(f64::INFINITY, f64::min),
        );
        for (got, want) in drawn(drawing).iter().zip(&expected) {
            let (x, y) = (want.x - least.0, want.y - least.1);
            assert!(
                (got.x - x).abs() < 1e-6 && (got.y - y).abs() < 1e-6,
                "frame {k}: drawn at {got:?}, not ({x}, {y})"
            );
        }
        let decoded = tetera_jpeg::decode(&drawing.jpeg, 64 << 20).unwrap();
        assert_eq!(
            (decoded.width(), decoded.height()),
            (outline.width, outline.height)
        );
    }
    // The stage's error, at most `error` µm along each axis; each site's own, so twice that
    // between two; and no correlation takes it out.
    let most = 2.0 * grid.error * std::f64::consts::SQRT_2 / pixel + 1e-6;
    let off = off(&drawn(&followed.last), &followed.truth);
    assert!(off.iter().all(|&o| o <= most), "{off:.2?} past {most:.2}");
    assert!(off.iter().any(|&o| o > 1.0), "uncorrelated: {off:.2?}");
}

#[test]
fn a_scan_on_the_defaults_grows_its_mosaic_each_frame_where_its_stage_puts_it() {
    // The simulator's defaults, and P4.01's: 3 × 2 sites, 35 % apart, in a snake.
    let bench = Bench::new(&SimCameraSettings::default());
    let grid = Grid::default();
    let followed = followed(&bench, &grid, None, None);
    assert_each_where_its_stage_puts_it(&followed, &bench, &grid);
    let outline = &followed.last.outline;
    assert_eq!(outline.dataset, followed.dataset);
    assert_eq!(outline.frames, 6);
    assert!(outline.passed.is_empty());
    // Past the longest side: shrunk to it, its tiles whole pixels.
    assert!(
        outline.width.max(outline.height) + 2 >= LONGEST,
        "{outline:?}"
    );
    assert!(outline.scale < 1.0);
    let trouble: Vec<&Said> = followed.said.iter().filter(|s| s.trouble).collect();
    assert!(trouble.is_empty(), "{trouble:?}");
}

#[test]
fn a_camera_turned_on_its_mount_draws_each_frame_where_its_stage_puts_it() {
    for (rotation, flipped) in [(30.0, false), (-75.0, true)] {
        let turned = SimCameraSettings {
            mount_rotation_deg: rotation,
            mount_flipped: flipped,
            ..SimCameraSettings::default()
        };
        let bench = Bench::new(&turned);
        let grid = Grid::default();
        let followed = followed(&bench, &grid, None, None);
        assert_each_where_its_stage_puts_it(&followed, &bench, &grid);
        // Along the camera's own axes: the grid's rows stay rows, a step apart.
        let places = drawn(&followed.last);
        let step = f64::from(bench.shape().height) * (1.0 - grid.overlap);
        let rows: Vec<f64> = places.iter().map(|p| p.y).collect();
        let level = (rows[0] - rows[2]).abs().max((rows[3] - rows[5]).abs());
        assert!(level < step / 20.0, "{rotation}°: {places:?}");
        assert!(
            (rows[3] - rows[0] - step).abs() < step / 20.0,
            "{rotation}°: {places:?}"
        );
    }
}

#[test]
fn calibrated_with_tissue_in_view_the_tiles_are_developed_through_the_set_the_scan_names() {
    // Checkpoint D's slide, with the conditions calibration finds on (P3.08's), its set's
    // dark and flat recorded as P4.03's test records them.
    let calibrated = SimCameraSettings {
        specimen: SpecimenConfig::Tissue(TissueConfig::default()),
        fixed_offset_e: 3.0,
        fixed_response: 0.01,
        hot_fraction: 2e-4,
        optics_dust: 4,
        slide_dust_per_mm2: 20.0,
        ..SimCameraSettings::default()
    };
    let bench = Bench::new(&calibrated);
    bench.expose(5);
    let (sets, named) = bench.calibrated("live", 8);
    let grid = Grid {
        columns: 3,
        rows: 3,
        at: (5_021.0, 1_294.0),
        ..Grid::default()
    };
    let followed = followed(&bench, &grid, Some(named), Some(sets));
    assert_each_where_its_stage_puts_it(&followed, &bench, &grid);
    let outline = &followed.last.outline;
    assert_eq!(outline.calibration, Some(named));
    assert_eq!(outline.frames, 9);
    // Nothing left out, nothing passed by, and nothing said.
    assert!(followed.said.is_empty(), "{:?}", followed.said);
    // The tissue shows: darker than glass, and not black.
    let decoded = tetera_jpeg::decode(&followed.last.jpeg, 64 << 20).unwrap();
    let samples = decoded.samples();
    let mean = samples.iter().map(|&v| f64::from(v)).sum::<f64>() / samples.len() as f64;
    assert!(mean > 40.0 && mean < 240.0, "{mean}");
}
