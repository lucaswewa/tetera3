//! The stitching on synthetic tiles (Tetera's tests of its P3.02c, on P3.01's registration):
//! each pair's shift over tissue found to a tenth of a pixel, at every fraction of one; each
//! tile on tissue placed within a tenth of a pixel of its truth; glass unsure, and the tiles
//! over it left where the stage put them; a wrong pair dropped; and an overlap too small for
//! a shift given none.

use tetera_ext_api::core::{Cancel, PointPx, VectorPx};
use tetera_imaging::Image;
use tetera_stitch::correlation::{self, Options, SMALLEST};
use tetera_stitch::placement::{self, Frame};
use tetera_stitch::solve::{self, Fate};
use tetera_stitch::synthetic::{Grid, Random, Scene};

/// The most a tile's place over tissue may be off, pixels: the phase's aim; and a pair's
/// shift with its fraction, of two tiles alone, at P3.01's precision of a tenth of its
/// square's pixel.
const WITHIN: f64 = 0.1;
/// The most a pair's shift over tissue may be off, pixels, over a scan's pairs: some of
/// them partly over glass.
const PAIR_WITHIN: f64 = 0.15;

/// A slide of tissue all over.
fn tissue() -> Scene {
    Scene::new([2_000.0, 1_500.0], 3.0, &mut Random::new(7))
}

/// A slide of glass alone.
fn glass() -> Scene {
    Scene::new([2_000.0, 1_500.0], 0.0, &mut Random::new(7))
}

/// Two tiles of `size` from `scene`, with noise of 0.02: the first truly at (100, 100), the
/// second `truth` from it.
fn two(scene: &Scene, size: (u32, u32), truth: [f64; 2], seed: u64) -> (Image<u8>, Image<u8>) {
    let at = [100.0, 100.0];
    let mut random = Random::new(seed);
    let first = scene.tile(at, size, 0.02, &mut random);
    let second = scene.tile(
        [at[0] + truth[0], at[1] + truth[1]],
        size,
        0.02,
        &mut random,
    );
    (first, second)
}

/// How far `found` is from `truth`, along the worse axis.
fn off(found: VectorPx, truth: [f64; 2]) -> f64 {
    (found.x - truth[0]).abs().max((found.y - truth[1]).abs())
}

/// The tiles' size: their overlaps, 35 % of a tile, are each at least 256 pixels wide, so
/// P3.01's registration takes its square of 256 at their own pixels, unbinned.
const SIZE: (u32, u32) = (1_024, 768);

#[test]
fn a_fraction_of_a_pixel_is_found_to_a_tenth_with_noise() {
    // Side by side and one above the other, 35 % of a tile apart: the stage 3 pixels out,
    // and each a different fraction of a pixel.
    let scene = tissue();
    for (k, f) in [0.1, 0.25, 0.4, 0.5, 0.6, 0.75, 0.9]
        .into_iter()
        .enumerate()
    {
        for (stage, truth) in [
            ([666.0, 0.0], [669.0 + f, -2.0 - f / 2.0]),
            ([0.0, 499.0], [-3.0 + f / 2.0, 496.0 - f]),
        ] {
            let (a, b) = two(&scene, SIZE, truth, k as u64);
            let expected = VectorPx::new(stage[0], stage[1]);
            let found = correlation::shift(a.view(), b.view(), expected, &Options::default())
                .expect("a shift");
            assert!(
                off(found.shift, truth) < WITHIN,
                "{found:?} against {truth:?}"
            );
            assert!(found.is_sure(), "{found:?}");
        }
    }
}

#[test]
fn glass_is_unsure_and_an_overlap_too_small_has_no_shift() {
    for (stage, truth) in [([666.0, 0.0], [669.0, -2.0]), ([0.0, 499.0], [-3.0, 496.0])] {
        let (a, b) = two(&glass(), SIZE, truth, 3);
        let expected = VectorPx::new(stage[0], stage[1]);
        let found = correlation::shift(a.view(), b.view(), expected, &Options::default());
        let found = found.expect("noise has detail");
        assert!(!found.is_sure(), "{found:?}");
    }
    // Narrower than the least overlap where the stage puts them, either way.
    let scene = tissue();
    let options = Options::default();
    let smallest = f64::from(SMALLEST);
    let across = |overlap: f64| {
        let stage = [640.0 - overlap, 0.0];
        let (a, b) = two(&scene, (640, 480), stage, 1);
        correlation::shift(a.view(), b.view(), VectorPx::new(stage[0], 0.0), &options)
    };
    assert_eq!(across(smallest - 1.0), None);
    assert!(across(smallest + 8.0).is_some());
    let down = |overlap: f64| {
        let stage = [0.0, 480.0 - overlap];
        let (a, b) = two(&scene, (640, 480), stage, 1);
        correlation::shift(a.view(), b.view(), VectorPx::new(0.0, stage[1]), &options)
    };
    assert_eq!(down(smallest - 1.0), None);
    assert!(down(smallest + 8.0).is_some());
}

/// Tetera's scan: 4 × 4 tiles, tissue in an ellipse over a third of the slide's width and
/// height, glass round it, so that the corners' pairs are over glass alone.
fn grid() -> Grid {
    Grid {
        columns: 4,
        rows: 4,
        size: SIZE,
        overlap: 0.35,
        stage_error: 4.0,
        tissue: 0.35,
        seed: 3,
        ..Grid::default()
    }
}

#[test]
fn over_a_scan_tissue_is_found_to_a_tenth_and_glass_unsure() {
    let grid = grid();
    let scan = grid.scan();
    let found = placement::shifts(
        &scan.frames,
        |k| Ok(scan.tiles[k].clone()),
        &Options::default(),
        &Cancel::new(),
    )
    .unwrap();
    assert_eq!(found.len(), 24);
    let (mut over_tissue, mut over_glass, mut worst) = (0, 0, 0.0f64);
    for (pair, shift) in found {
        let truth = scan.true_shift(pair);
        let tissue = scan.tissue_between(pair);
        let sure = shift.filter(|s| s.is_sure());
        if tissue >= 0.25 {
            over_tissue += 1;
            let s = sure.unwrap_or_else(|| panic!("{pair:?}, over tissue, unsure: {shift:?}"));
            worst = worst.max(off(s.shift, truth));
            assert!(
                off(s.shift, truth) < PAIR_WITHIN,
                "{pair:?}, {tissue:.2} tissue: {s:?} against {truth:?}"
            );
        } else if tissue == 0.0 {
            over_glass += 1;
            assert!(sure.is_none(), "{pair:?}, over glass, sure: {shift:?}");
        }
    }
    assert!(
        over_tissue >= 4 && over_glass >= 4,
        "{over_tissue} over tissue, {over_glass} over glass"
    );
    println!("{over_tissue} pairs over tissue, the worst {worst:.3} pixel off");
    // Solved: each tile over glass alone stays where the stage put it.
    let found = placement::shifts(
        &scan.frames,
        |k| Ok(scan.tiles[k].clone()),
        &Options::default(),
        &Cancel::new(),
    )
    .unwrap();
    let expected: Vec<PointPx> = scan.frames.iter().map(|f| f.expected).collect();
    let placed = solve::solve(&expected, &found, &solve::Options::default());
    let tissue = scan.tissue_by_tile(found.iter().map(|(pair, _)| *pair));
    let on_glass: Vec<usize> = (0..16).filter(|&k| tissue[k] == 0.0).collect();
    assert!(!on_glass.is_empty(), "{tissue:?}");
    for &t in &on_glass {
        assert_eq!(placed.places[t], scan.frames[t].expected, "tile {t}");
    }
}

#[test]
fn over_a_scan_tiles_on_tissue_are_placed_to_a_tenth_and_a_wrong_pair_is_dropped() {
    // The tissue over half the slide, so that the middle tiles' pairs are all over it.
    let grid = Grid {
        tissue: 0.5,
        ..grid()
    };
    let scan = grid.scan();
    let correlation = Options::default();
    let mut found = placement::shifts(
        &scan.frames,
        |k| Ok(scan.tiles[k].clone()),
        &correlation,
        &Cancel::new(),
    )
    .unwrap();
    // The two middle tiles' pair, over tissue, made 15 pixels wrong across: outvoted by the
    // three others of each of its tiles.
    let wrong = (found.iter())
        .position(|(pair, _)| (pair.first, pair.second) == (5, 6))
        .expect("the middle tiles' pair");
    let shift = found[wrong].1.as_mut().expect("a shift");
    assert!(shift.is_sure(), "{shift:?}");
    shift.shift.x += 15.0;
    let expected: Vec<PointPx> = scan.frames.iter().map(|f| f.expected).collect();
    let placed = solve::solve(&expected, &found, &solve::Options::default());
    assert!(
        matches!(placed.ties[wrong].fate, Fate::Missed { .. }),
        "{:?}",
        placed.ties[wrong]
    );

    let tissue = scan.tissue_by_tile(found.iter().map(|(pair, _)| *pair));
    let on_tissue: Vec<usize> = (0..16).filter(|&k| tissue[k] >= 0.25).collect();
    assert!(on_tissue.len() >= 8, "{tissue:?}");
    // The mosaic's common shift: the stage's average error over the tiles on tissue.
    let common = [0, 1].map(|k| {
        let pick = |p: PointPx| if k == 0 { p.x } else { p.y };
        (on_tissue.iter())
            .map(|&t| pick(placed.places[t]) - pick(scan.truth[t]))
            .sum::<f64>()
            / on_tissue.len() as f64
    });
    let mut worst = 0.0f64;
    for &t in &on_tissue {
        let error = (
            placed.places[t].x - scan.truth[t].x - common[0],
            placed.places[t].y - scan.truth[t].y - common[1],
        );
        worst = worst.max(error.0.hypot(error.1));
        assert!(error.0.hypot(error.1) < WITHIN, "tile {t}: {error:?}");
    }
    println!(
        "{} tiles on tissue, the worst {worst:.3} pixel off",
        on_tissue.len()
    );
}

#[test]
fn a_scan_placed_reads_each_tile_once_and_drops_it_after_its_last_pair() {
    let scan = grid().scan();
    let mut asked = vec![0; scan.tiles.len()];
    let placed = placement::place(
        &scan.frames,
        |k| {
            asked[k] += 1;
            Ok(scan.tiles[k].clone())
        },
        &placement::Options::default(),
        &Cancel::new(),
    )
    .unwrap();
    assert_eq!(placed.places.len(), 16);
    assert!(asked.iter().all(|&n| n == 1), "{asked:?}");
    // A tile of another size is refused, as is a cancelled placement.
    let small = Image::new(8, 8, 3, vec![0; 192]).unwrap();
    let refused = placement::place(
        &scan.frames,
        |_| Ok(small.clone()),
        &placement::Options::default(),
        &Cancel::new(),
    );
    assert!(refused.is_err());
    let cancel = Cancel::new();
    cancel.cancel();
    let cancelled = placement::place(
        &scan.frames,
        |k| Ok(scan.tiles[k].clone()),
        &placement::Options::default(),
        &cancel,
    );
    assert!(cancelled.is_err());
    // Tiles apart give no pairs, and stay where the stage put them.
    let apart: Vec<Frame> = (0..3)
        .map(|k| Frame {
            expected: PointPx::new(f64::from(k) * 1_000.0, 0.0),
            size: (640, 480),
        })
        .collect();
    let placed = placement::place(
        &apart,
        |_| unreachable!("no tile is read without a pair"),
        &placement::Options::default(),
        &Cancel::new(),
    )
    .unwrap();
    assert!(placed.ties.is_empty());
    let expected: Vec<PointPx> = apart.iter().map(|f| f.expected).collect();
    assert_eq!(placed.places, expected);
}
