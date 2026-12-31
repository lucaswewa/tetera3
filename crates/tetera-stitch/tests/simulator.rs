//! The stitching on the simulator's scans (P4.03), in the tests' own process: the HAL's fake
//! stage and light, the simulated camera imaging through them, on a `ManualClock`; each scan
//! written to the in-memory store and read back through `DatasetReader`, as P4.04's `stitch`
//! reads one. Against the simulator's truths: each tile within a pixel, on the defaults and
//! with the camera turned on its mount; a scan of glass unsure, each tile where the stage
//! put it; a wrong pair dropped; and the tissue, with its calibration conditions on and its
//! set's dark and flat taken out, showing no tile's vignette.

mod bench;

use bench::{Bench, Grid, NET, Taken, off, scan, vignette};
use tetera_ext_api::core::{Cancel, PointPx};
use tetera_imaging::Image;
use tetera_sim_camera::SimCameraSettings;
use tetera_sim_sample::{GlassConfig, SpecimenConfig, TissueConfig};
use tetera_stitch::correlation::Measured;
use tetera_stitch::develop::Development;
use tetera_stitch::mosaic::{Layout, Mosaic};
use tetera_stitch::placement::{self, Frame, Options, Pair};
use tetera_stitch::scan::Scan;
use tetera_stitch::solve::{self, Fate, Placed};

/// A scan's tiles, developed by `development`, and their frames.
struct Stitched {
    scan: Scan,
    frames: Vec<Frame>,
    tiles: Vec<Image<u8>>,
    shifts: Vec<(Pair, Option<Measured>)>,
    placed: Placed,
}

/// `taken`, stitched: read back, its tiles developed by `development`, each pair's shift
/// measured and solved.
fn stitched(taken: &Taken, development: &Development) -> Stitched {
    let reader = taken.reader();
    let scan = Scan::read(&*reader).expect("the scan read");
    let frames = scan.frames().expect("its frames expected");
    let tiles: Vec<Image<u8>> = (0..scan.tiles.len())
        .map(|k| scan.develop(&*reader, development, k).expect("a tile"))
        .collect();
    let options = Options::default();
    let shifts = placement::shifts(
        &frames,
        |k| Ok(tiles[k].clone()),
        &options.correlation,
        &Cancel::new(),
    )
    .expect("the shifts");
    let expected: Vec<PointPx> = frames.iter().map(|f| f.expected).collect();
    let placed = solve::solve(&expected, &shifts, &options.solve);
    Stitched {
        scan,
        frames,
        tiles,
        shifts,
        placed,
    }
}

/// How far each tile is from its truth, and each pair's fate, said.
fn said(stitched: &Stitched, truth: &[PointPx]) -> String {
    let off = off(&stitched.placed.places, truth);
    let fates: Vec<String> = (stitched.placed.ties.iter())
        .map(|t| {
            let ratio = t.shift.map_or(0.0, |s| s.ratio);
            format!(
                "{}–{}: {:?} at {ratio:.2}",
                t.pair.first, t.pair.second, t.fate
            )
        })
        .collect();
    format!("off {off:.3?}; {fates:#?}")
}

#[test]
fn each_tile_of_a_scan_on_the_defaults_lies_within_a_pixel_of_its_truth() {
    // The simulator's defaults, its blobs, and P4.01's: 3 × 2 sites, 35 % apart, in a snake.
    let bench = Bench::new(&SimCameraSettings::default());
    let taken = scan(&bench, &Grid::default(), None);
    let stitched = stitched(&taken, &Development::of(None, &no_sets(&bench)));
    let off = off(&stitched.placed.places, &taken.truth);
    assert!(
        off.iter().all(|&o| o < 1.0),
        "{}",
        said(&stitched, &taken.truth)
    );
    // Every pair along a side, and only those: 3 across in each row, 3 down.
    assert_eq!(stitched.placed.ties.len(), 7);
    assert!(
        (stitched.placed.ties.iter()).all(|t| matches!(t.fate, Fate::Used { miss } if miss < 0.5)),
        "{}",
        said(&stitched, &taken.truth)
    );
    // The stage put the tiles up to 1.5 µm out, 6 pixels: the solve took it out.
    let by_stage = off_expected(&stitched.frames, &taken.truth);
    assert!(by_stage > 3.0, "{by_stage}");
    println!("{}", said(&stitched, &taken.truth));
}

#[test]
fn turned_on_its_mount_each_tile_still_lies_within_a_pixel_of_its_truth() {
    // Turned by 30°, and mirrored: the scan steps along the camera's own axes, back through
    // the mapping, so its tiles pair along their sides.
    for (rotation, flipped) in [(30.0, false), (-75.0, true)] {
        let turned = SimCameraSettings {
            mount_rotation_deg: rotation,
            mount_flipped: flipped,
            ..SimCameraSettings::default()
        };
        let bench = Bench::new(&turned);
        let taken = scan(&bench, &Grid::default(), None);
        let stitched = stitched(&taken, &Development::preview());
        let off = off(&stitched.placed.places, &taken.truth);
        assert!(
            off.iter().all(|&o| o < 1.0),
            "{rotation}°, {flipped}: {}",
            said(&stitched, &taken.truth)
        );
        assert_eq!(stitched.placed.ties.len(), 7, "{rotation}°");
        assert!(
            (stitched.placed.ties.iter()).all(|t| matches!(t.fate, Fate::Used { .. })),
            "{rotation}°: {}",
            said(&stitched, &taken.truth)
        );
        println!(
            "{rotation}°, mirrored {flipped}: {}",
            said(&stitched, &taken.truth)
        );
    }
}

#[test]
fn a_scan_of_glass_is_unsure_and_each_tile_stays_where_the_stage_put_it() {
    let glass = SimCameraSettings {
        specimen: SpecimenConfig::Glass(GlassConfig::default()),
        ..SimCameraSettings::default()
    };
    let bench = Bench::new(&glass);
    let taken = scan(&bench, &Grid::default(), None);
    let stitched = stitched(&taken, &Development::preview());
    assert!(
        (stitched.placed.ties.iter()).all(|t| t.fate == Fate::Unsure),
        "{}",
        said(&stitched, &taken.truth)
    );
    let expected: Vec<PointPx> = stitched.frames.iter().map(|f| f.expected).collect();
    assert_eq!(stitched.placed.places, expected);
}

#[test]
fn a_wrong_pair_is_dropped_and_the_rest_still_place_each_tile() {
    let bench = Bench::new(&SimCameraSettings::default());
    let grid = Grid {
        columns: 3,
        rows: 3,
        ..Grid::default()
    };
    let taken = scan(&bench, &grid, None);
    let mut stitched = stitched(&taken, &Development::preview());
    // The middle tile's surest pair, 12 pixels wrong down: still sure, and outvoted by the
    // others of its two tiles. In the snake, the middle tile is site 4.
    let k = (0..stitched.shifts.len())
        .filter(|&k| {
            let p = stitched.shifts[k].0;
            p.first == 4 || p.second == 4
        })
        .max_by(|&a, &b| {
            let ratio = |k: usize| stitched.shifts[k].1.map_or(0.0, |s| s.ratio);
            ratio(a).total_cmp(&ratio(b))
        })
        .expect("a pair of the middle tile");
    let shift = stitched.shifts[k].1.as_mut().expect("a shift");
    assert!(shift.is_sure(), "{shift:?}");
    shift.shift.y += 12.0;
    let expected: Vec<PointPx> = stitched.frames.iter().map(|f| f.expected).collect();
    stitched.placed = solve::solve(&expected, &stitched.shifts, &solve::Options::default());
    assert!(
        matches!(stitched.placed.ties[k].fate, Fate::Missed { miss } if miss > 1.5),
        "{}",
        said(&stitched, &taken.truth)
    );
    let off = off(&stitched.placed.places, &taken.truth);
    assert!(
        off.iter().all(|&o| o < 1.0),
        "{}",
        said(&stitched, &taken.truth)
    );
}

#[test]
fn the_tissue_with_its_calibration_conditions_on_stitches_and_shows_no_tiles_vignette() {
    // Checkpoint D's slide: tissue, with the conditions calibration finds on (P3.08's fixed
    // pattern and dust, the light's unevenness and the vignetting at the camera's own), its
    // set's dark and flat taken out.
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
    let (sets, named) = bench.calibrated("conditions", 8);
    // Where the section is whole enough that each overlap is nearly all tissue: elsewhere it
    // has bays of glass, where pairs are rightly unsure and tiles stay where the stage put them.
    let grid = Grid {
        columns: 3,
        rows: 3,
        at: (5_021.0, 1_294.0),
        ..Grid::default()
    };
    let taken = scan(&bench, &grid, Some(named));
    let reader = taken.reader();
    let scan = Scan::read(&*reader).unwrap();
    assert_eq!(scan.calibration, Some(named));
    let development = Development::of(scan.calibration, &sets);
    assert_eq!(development.version(), Some((named.set, named.version)));
    let through = stitched(&taken, &development);
    assert!(development.said().is_empty(), "{:?}", development.said());
    let off = off(&through.placed.places, &taken.truth);
    assert!(
        off.iter().all(|&o| o < 1.0),
        "{}",
        said(&through, &taken.truth)
    );
    let pairs: Vec<Pair> = through.placed.ties.iter().map(|t| t.pair).collect();
    let shown = vignette(&through.tiles, &through.placed.places, &pairs);
    // The same scan as a capture's preview shows it: its vignette there, at the seams.
    let preview = stitched(&taken, &Development::preview());
    let unflat = vignette(&preview.tiles, &through.placed.places, &pairs);
    println!(
        "vignette: {shown:.4} through the set, {unflat:.4} without; {}",
        said(&through, &taken.truth)
    );
    assert!(unflat > 0.04, "{unflat}");
    assert!(shown < 0.01, "{shown} against {unflat} without the set");

    // Blended a band at a time: the mosaic as P4.04 draws it, each tile developed once.
    let layout = Layout::of(
        &through.placed,
        (through.scan.shape.width, through.scan.shape.height),
    )
    .unwrap();
    let (w, h) = layout.size;
    let mut asked = vec![0; through.tiles.len()];
    let mut mosaic = Mosaic::new(layout, |k| {
        asked[k] += 1;
        through.scan.develop(&*reader, &development, k)
    });
    let cancel = Cancel::new();
    let mut lit = 0.0;
    for top in (0..h).step_by(256) {
        let rows = top..(top + 256).min(h);
        let band = mosaic.band(rows.clone(), &cancel).unwrap();
        assert_eq!(band.len(), rows.len() * w as usize * 3);
        lit += band.iter().map(|&v| f64::from(v)).sum::<f64>();
    }
    drop(mosaic);
    assert!(asked.iter().all(|&n| n == 1), "{asked:?}");
    let mean = lit / (f64::from(w) * f64::from(h) * 3.0);
    assert!(mean > 40.0 && mean < 250.0, "{mean}");
    let _ = NET;
}

/// No calibration sets, in a folder of the test's own.
fn no_sets(bench: &Bench) -> std::sync::Arc<tetera_store::calibration::Calibrations> {
    let folder = std::env::temp_dir().join(format!("tetera-stitch-none-{}", std::process::id()));
    let settings = std::sync::Arc::new(tetera_ext_api::ui::MemorySettings::new());
    tetera_store::calibration::open(&folder, settings, bench.shared.clone()).unwrap()
}

/// How far the stage put the tiles from their truths, at the worst.
fn off_expected(frames: &[Frame], truth: &[PointPx]) -> f64 {
    let expected: Vec<PointPx> = frames.iter().map(|f| f.expected).collect();
    off(&expected, truth).into_iter().fold(0.0, f64::max)
}
