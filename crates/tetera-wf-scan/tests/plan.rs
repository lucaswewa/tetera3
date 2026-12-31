//! P4.01's planners as a scan drives them, but the spiral's (`plan_spiral.rs`): the step
//! through the camera–stage mapping, on the simulator's camera and on Checkpoint C's turned
//! one; snakes and rasters; lists of places; their settings and schemas; and every site
//! within the stage's travel. Ported from microscope's `tests/scan.rs` and Tetera's
//! `ext-scans` tests, and grown.

use proptest::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use tetera_ext_api::core::schema::{unsupported, validate};
use tetera_ext_api::core::{ErrorKind, PointUm, Result, StagePos, Um, VectorUm};
use tetera_ext_api::data::name::check_dataset_name;
use tetera_wf_scan::plan::{
    Bounds, End, Grid, GridSettings, HistoSettings, MOST_PLACES, MOST_SITES, Next, Order, Outcome,
    Place, Places, Planner, PositionsSettings, Site, Step, Travel, VERSION, View, Visit,
};

/// A pixel of the simulator's camera at 10×, µm: its 2.4 µm sites (P1.13).
const PIXEL: f64 = 0.24;

/// The simulator's camera at 10×, its frames 1,600 × 1,200 pixels, on a mount turned by
/// `degrees` and mirrored where `flipped`, its objective `factor` of its nominal
/// magnification: the matrix as P3.08's truth makes it, the stage's axes running as its own.
fn camera(degrees: f64, flipped: bool, factor: f64) -> View {
    let pixel = PIXEL / factor;
    let (sin, cos) = degrees.to_radians().sin_cos();
    let f = if flipped { -1.0 } else { 1.0 };
    let mount = [[cos * f, -sin], [sin * f, cos]];
    View {
        width: 1_600,
        height: 1_200,
        image_to_stage: mount.map(|row| row.map(|m| -pixel * m)),
    }
}

/// The simulator's camera, upright.
fn simulator() -> View {
    camera(0.0, false, 1.0)
}

/// Checkpoint C's camera: turned 30° on its mount, mirrored, its objective 0.988 of its
/// nominal (`configs/checkpoint-c/device.sim-camera.json`).
fn checkpoint_c() -> View {
    camera(30.0, true, 0.988)
}

/// The simulated stage's travel (P1.13): x ±50 mm, y ±37.5 mm, z ±5 mm.
fn travel() -> Travel {
    let bounds = |half: f64| Bounds::new(Um(-half), Um(half)).unwrap();
    Travel {
        x: bounds(50_000.0),
        y: bounds(37_500.0),
        z: bounds(5_000.0),
    }
}

/// How far the image's content moves, pixels, when the stage moves by `v`: the inverse of
/// `view`'s matrix.
fn in_image(view: &View, v: VectorUm) -> (f64, f64) {
    let [[a, b], [c, d]] = view.image_to_stage;
    let det = a * d - b * c;
    ((d * v.x - b * v.y) / det, (a * v.y - c * v.x) / det)
}

/// Whether `a` and `b` are within `tolerance` of each other in both coordinates.
fn near(a: (f64, f64), b: (f64, f64), tolerance: f64) -> bool {
    (a.0 - b.0).abs() <= tolerance && (a.1 - b.1).abs() <= tolerance
}

/// Runs `planner` to its end: an image where `sample` says, in focus there at the z `focus`
/// gives. A plan that doesn't end in 200,000 sites fails.
fn run(
    planner: &mut dyn Planner,
    sample: impl Fn(&Site) -> bool,
    focus: impl Fn(&Site) -> f64,
) -> Vec<Visit> {
    for _ in 0..200_000 {
        let Some(Next { site, .. }) = planner.next() else {
            assert!(planner.ended().is_some(), "no site, and no end");
            return planner.visits().to_vec();
        };
        let imaged = sample(&site);
        planner.visited(Outcome {
            imaged,
            focused: imaged,
            z: Um(focus(&site)),
        });
    }
    panic!("the plan didn't end");
}

/// Each visit's place.
fn places(visits: &[Visit]) -> Vec<(f64, f64)> {
    visits.iter().map(|v| (v.site.at.x, v.site.at.y)).collect()
}

/// The error's kind and message.
fn refused<T: std::fmt::Debug>(result: Result<T>) -> String {
    let error = result.expect_err("refused");
    assert_eq!(error.kind(), ErrorKind::InvalidArgument, "{error}");
    error.message().to_string()
}

#[test]
fn the_step_is_the_field_less_the_overlap_through_the_mapping() {
    // microscope's: frames 820 × 616 at an overlap of 0.35 through 1.12 µm a pixel, in this
    // project's sense of the matrix (ADR-0041), OpenFlexure's opposite.
    let view = |m: [[f64; 2]; 2]| View {
        width: 820,
        height: 616,
        image_to_stage: m,
    };
    let step = |m| Step::new(&view(m), 0.35).unwrap();
    let close = |v: VectorUm, x: f64, y: f64| near((v.x, v.y), (x, y), 1e-9);
    let upright = step([[-1.12, 0.0], [0.0, -1.12]]);
    assert!(close(upright.across, 596.96, 0.0), "{upright:?}");
    assert!(close(upright.down, 0.0, 448.448), "{upright:?}");
    // Mirrored in x, the grid still runs right in the image, so the other way on the stage.
    let mirrored = step([[1.12, 0.0], [0.0, -1.12]]);
    assert!(close(mirrored.across, -596.96, 0.0), "{mirrored:?}");
    assert!(close(mirrored.down, 0.0, 448.448), "{mirrored:?}");
    // Turned a quarter, across the image is along the stage's y, and down it along x.
    let quarter = step([[0.0, -1.12], [-1.12, 0.0]]);
    assert!(close(quarter.across, 0.0, 596.96), "{quarter:?}");
    assert!(close(quarter.down, 448.448, 0.0), "{quarter:?}");
    // On the defaults, the simulator's camera steps by 0.65 of its 384 × 288 µm field.
    let simulated = Step::new(&simulator(), GridSettings::default().overlap).unwrap();
    assert!(close(simulated.across, 249.6, 0.0), "{simulated:?}");
    assert!(close(simulated.down, 0.0, 187.2), "{simulated:?}");
}

#[test]
fn a_turned_camera_steps_along_the_image_axes_not_the_stage() {
    let view = checkpoint_c();
    let step = Step::new(&view, 0.35).unwrap();
    // Each step moves the image by the field less the overlap, along its own axis alone.
    assert!(near(in_image(&view, step.across), (-1_040.0, 0.0), 1e-9));
    assert!(near(in_image(&view, step.down), (0.0, -780.0), 1e-9));
    // So on the stage each is turned by the mount's 30°, and mirrored: neither along x or y.
    let pixel = PIXEL / 0.988;
    let (across, down) = (1_040.0 * pixel, 780.0 * pixel);
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let close = |v: VectorUm, x: f64, y: f64| near((v.x, v.y), (x, y), 1e-9);
    assert!(close(step.across, -across * cos, -across * sin), "{step:?}");
    assert!(close(step.down, -down * sin, down * cos), "{step:?}");
    assert!((step.across.length() - across).abs() < 1e-9);
    assert!(
        step.across.dot(step.down).abs() < 1e-9,
        "square, as the image's axes are"
    );
}

#[test]
fn a_bad_overlap_a_step_of_zero_and_steps_all_but_parallel_are_refused() {
    let view = simulator();
    for overlap in [-0.1, 1.0, 1.5, f64::NAN, f64::INFINITY] {
        let why = refused(Step::new(&view, overlap));
        assert!(why.contains("overlap"), "{overlap}: {why}");
    }
    assert!(Step::new(&view, 0.0).is_ok() && Step::new(&view, 0.99).is_ok());
    for (width, height) in [(0, 1_200), (1_600, 0)] {
        let frames = View {
            width,
            height,
            ..view
        };
        let why = refused(Step::new(&frames, 0.35));
        let said =
            format!("frames of {width} by {height} pixels: the step between them would be zero");
        assert_eq!(why, said);
    }
    let matrix = |m| View {
        image_to_stage: m,
        ..view
    };
    // A column of zeros moves the stage nowhere.
    let why = refused(Step::new(&matrix([[0.0, 0.0], [0.0, -0.24]]), 0.35));
    assert!(
        why.contains("the step across") && why.contains("zero"),
        "{why}"
    );
    let why = refused(Step::new(&matrix([[-0.24, 0.0], [0.0, 0.0]]), 0.35));
    assert!(
        why.contains("the step down") && why.contains("zero"),
        "{why}"
    );
    let why = refused(Step::new(&matrix([[-0.24, f64::NAN], [0.0, -0.24]]), 0.35));
    assert!(why.contains("numbers"), "{why}");
    // Columns along one line: the image would move one way whichever way it was stepped.
    let why = refused(Step::new(&matrix([[0.24, 0.24], [0.24, 0.24]]), 0.35));
    assert!(why.contains("parallel"), "{why}");
    let tiny = VectorUm::new(0.000_5, 0.0);
    assert!(refused(Step::from_vectors(tiny, VectorUm::new(0.0, 10.0))).contains("zero"));
    let skewed = Step::from_vectors(VectorUm::new(10.0, 0.0), VectorUm::new(10.0, 0.3));
    assert!(skewed.is_ok(), "1.7° apart is a camera's, if a poor one");
}

#[test]
fn a_step_made_by_hand_or_read_from_json_is_checked_again_by_a_grid() {
    let flat = Step {
        across: VectorUm::new(10.0, 0.0),
        down: VectorUm::new(-20.0, 0.0),
    };
    let grid = Grid::from_step(Order::Raster, flat, 3, 2, PointUm::ORIGIN, &travel());
    assert!(refused(grid).contains("parallel"));
    let read: Step = serde_json::from_value(json!({
        "across": {"x": 0.0, "y": 0.0},
        "down": {"x": 0.0, "y": 10.0},
    }))
    .unwrap();
    let grid = Grid::from_step(Order::Snake, read, 3, 2, PointUm::ORIGIN, &travel());
    assert!(refused(grid).contains("zero"));
}

#[test]
fn a_travel_runs_from_a_number_to_one_no_less_and_holds_its_ends() {
    for (min, max) in [(1.0, 0.0), (f64::NAN, 1.0), (0.0, f64::INFINITY)] {
        let why = refused(Bounds::new(Um(min), Um(max)));
        assert!(why.contains("from a number to one no less"), "{why}");
    }
    let bounds = Bounds::new(Um(-1.0), Um(1.0)).unwrap();
    for v in [-1.0, 0.0, 1.0] {
        assert!(bounds.holds(Um(v)), "{v}");
    }
    for v in [-1.000_001, 1.000_001, f64::NAN, f64::INFINITY] {
        assert!(!bounds.holds(Um(v)), "{v}");
    }
    assert!(Bounds::new(Um(2.0), Um(2.0)).unwrap().holds(Um(2.0)));
    let why = travel().beyond(PointUm::new(-50_001.0, 37_501.0)).unwrap();
    assert_eq!(
        why,
        "x, -50001 µm, is beyond the stage's travel, -50000 to 50000 µm, and y, 37501 µm, is \
         beyond the stage's travel, -37500 to 37500 µm"
    );
    assert_eq!(travel().beyond_z(Um(0.0)), None);
}

#[test]
fn equal_steps_are_the_shorter_each_along_its_own_axis() {
    // microscope's: (−597, 0) and (0, 448) made equal are (−448, 0) and (0, 448).
    let step = Step::from_vectors(VectorUm::new(-597.0, 0.0), VectorUm::new(0.0, 448.0)).unwrap();
    let equal = step.equal();
    assert!(
        near((equal.across.x, equal.across.y), (-448.0, 0.0), 1e-9),
        "{equal:?}"
    );
    assert!(
        near((equal.down.x, equal.down.y), (0.0, 448.0), 1e-9),
        "{equal:?}"
    );
    // Turned, each keeps its direction.
    let view = checkpoint_c();
    let turned = Step::new(&view, 0.35).unwrap().equal();
    assert!((turned.across.length() - turned.down.length()).abs() < 1e-9);
    let (u, v) = in_image(&view, turned.across);
    assert!(u < 0.0 && v.abs() < 1e-9, "({u}, {v})");
    let (u, v) = in_image(&view, turned.down);
    assert!(v < 0.0 && u.abs() < 1e-9, "({u}, {v})");
}

#[test]
fn raster_and_snake_grids_visit_every_site_in_their_order() {
    // microscope's: 3 × 2 from (100, 0), 10 µm across and −5 µm down.
    let step = Step::from_vectors(VectorUm::new(10.0, 0.0), VectorUm::new(0.0, -5.0)).unwrap();
    let sites = |order| {
        let start = PointUm::new(100.0, 0.0);
        let mut grid = Grid::from_step(order, step, 3, 2, start, &travel()).unwrap();
        let visits = run(&mut grid, |_| true, |_| 0.0);
        assert_eq!(grid.ended(), Some(End::AllVisited));
        assert_eq!(
            grid.sites().unwrap(),
            visits.iter().map(|v| v.site.clone()).collect::<Vec<_>>()
        );
        places(&visits)
    };
    let row = |y: f64| [(100.0, y), (110.0, y), (120.0, y)];
    let (first, second) = (row(0.0), row(-5.0));
    let raster: Vec<(f64, f64)> = first.iter().chain(&second).copied().collect();
    assert_eq!(sites(Order::Raster), raster);
    let snake: Vec<(f64, f64)> = first.iter().chain(second.iter().rev()).copied().collect();
    assert_eq!(sites(Order::Snake), snake);
}

#[test]
fn a_snake_on_the_defaults_is_three_columns_by_two_rows_overlapping_by_0_35() {
    let settings = GridSettings::default();
    assert_eq!(
        (settings.columns, settings.rows, settings.overlap),
        (3, 2, 0.35)
    );
    let start = PointUm::new(1_000.0, -2_000.0);
    let mut snake = Grid::new(Order::Snake, &settings, &simulator(), start, &travel()).unwrap();
    assert_eq!(snake.planned(), Some(6));
    let visits = run(&mut snake, |_| true, |_| 0.0);
    let expected = [(0, 0), (1, 0), (2, 0), (2, 1), (1, 1), (0, 1)];
    assert_eq!(visits.len(), expected.len());
    for (k, (visit, &(column, row))) in visits.iter().zip(&expected).enumerate() {
        let site = &visit.site;
        assert_eq!(site.index, k as u32);
        assert_eq!((site.column, site.row), (Some(column), Some(row)));
        let at = (
            1_000.0 + 249.6 * f64::from(column),
            -2_000.0 + 187.2 * f64::from(row),
        );
        assert!(near((site.at.x, site.at.y), at, 1e-9), "{site:?}");
        assert!(site.name.is_none() && site.steps.is_none() && !site.between());
    }
    // A raster takes the second row the same way as the first.
    let mut raster = Grid::new(Order::Raster, &settings, &simulator(), start, &travel()).unwrap();
    let rows: Vec<(u32, u32)> = run(&mut raster, |_| true, |_| 0.0)
        .iter()
        .map(|v| (v.site.column.unwrap(), v.site.row.unwrap()))
        .collect();
    assert_eq!(rows, [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)]);
}

#[test]
fn a_grid_on_a_turned_camera_runs_right_and_down_in_the_image() {
    let view = checkpoint_c();
    let settings = GridSettings {
        columns: 4,
        rows: 3,
        ..GridSettings::default()
    };
    let start = PointUm::new(-300.0, 450.0);
    for order in [Order::Snake, Order::Raster] {
        let grid = Grid::new(order, &settings, &view, start, &travel()).unwrap();
        for site in grid.sites().unwrap() {
            let (i, j) = (
                f64::from(site.column.unwrap()),
                f64::from(site.row.unwrap()),
            );
            // Column i of row j is where the content i fields right and j fields down of the
            // start's middle comes to the middle: the image moves left and up by as much.
            let moved = in_image(&view, site.at - start);
            assert!(
                near(moved, (-1_040.0 * i, -780.0 * j), 1e-6),
                "{site:?}: {moved:?}"
            );
        }
    }
}

#[test]
fn a_grid_starts_focusing_from_the_nearest_focused_site() {
    // microscope's, worked by hand: a 3 × 3 snake, 10 µm apart.
    let step = Step::from_vectors(VectorUm::new(10.0, 0.0), VectorUm::new(0.0, 10.0)).unwrap();
    let mut grid = Grid::from_step(Order::Snake, step, 3, 3, PointUm::ORIGIN, &travel()).unwrap();
    let next = |grid: &Grid| {
        let next = grid.next().unwrap();
        ((next.site.at.x, next.site.at.y), next.z)
    };
    assert_eq!(next(&grid), ((0.0, 0.0), None));
    // The first row in focus at z 1 and 2, then not at its end.
    grid.visited(Outcome::in_focus(Um(1.0)));
    grid.visited(Outcome::in_focus(Um(2.0)));
    grid.visited(Outcome::unfocused(Um(3.0)));
    // (20, 10) is 2 moves from (10, 0) and 3 from (0, 0).
    assert_eq!(next(&grid), ((20.0, 10.0), Some(Um(2.0))));
    grid.visited(Outcome::in_focus(Um(4.0)));
    // (10, 10) is a move from (10, 0) and from (20, 10): the later wins.
    assert_eq!(next(&grid), ((10.0, 10.0), Some(Um(4.0))));
    // Background, or a z that isn't a number, is no focus to begin from.
    grid.visited(Outcome::background(Um(9.0)));
    grid.visited(Outcome::in_focus(Um(f64::NAN)));
    assert!(!grid.visits()[5].focused);
    // (0, 20) is two moves from (0, 0), focused at 1, and three from (10, 0) and (20, 10):
    // the nearer wins, however late the others were.
    assert_eq!(next(&grid), ((0.0, 20.0), Some(Um(1.0))));
}

#[test]
fn grids_of_no_columns_or_rows_or_of_more_than_the_most_sites_are_refused() {
    let step = Step::new(&simulator(), 0.35).unwrap();
    let wide = {
        let far = Bounds::new(Um(-1e12), Um(1e12)).unwrap();
        Travel {
            x: far,
            y: far,
            z: far,
        }
    };
    let grid =
        |columns, rows| Grid::from_step(Order::Snake, step, columns, rows, PointUm::ORIGIN, &wide);
    for (columns, rows) in [(0, 3), (3, 0), (0, 0)] {
        assert!(refused(grid(columns, rows)).contains("a column and a row"));
    }
    // 100,000 is the most (Tetera's), made whole before the first is visited.
    let most = grid(1_000, 100).unwrap();
    assert_eq!(most.planned(), Some(u64::from(MOST_SITES)));
    let why = refused(grid(1_000, 101));
    assert!(
        why.contains("101000 sites") && why.contains("at most 100000"),
        "{why}"
    );
    let why = refused(grid(u32::MAX, u32::MAX));
    assert!(why.contains("at most 100000"), "{why}");
    // The settings say so too, before any step is made.
    let settings = GridSettings {
        columns: 400,
        rows: 300,
        ..GridSettings::default()
    };
    let why = refused(Grid::new(
        Order::Raster,
        &settings,
        &simulator(),
        PointUm::ORIGIN,
        &wide,
    ));
    assert!(
        why.contains("a grid of 400 by 300 is 120000 sites"),
        "{why}"
    );
}

#[test]
fn a_grid_beyond_the_stage_travel_is_refused_before_its_first_site() {
    let step = Step::from_vectors(VectorUm::new(250.0, 0.0), VectorUm::new(0.0, 250.0)).unwrap();
    let grid = |start: PointUm| Grid::from_step(Order::Snake, step, 3, 2, start, &travel());
    // Its last column is on the travel's edge, which the stage reaches.
    let edge = grid(PointUm::new(49_500.0, 37_250.0)).unwrap();
    let last = edge
        .sites()
        .unwrap()
        .iter()
        .map(|s| s.at.x)
        .fold(f64::MIN, f64::max);
    assert_eq!(last, 50_000.0);
    // A quarter of a millimetre on, its last column is beyond it, and so the grid.
    let why = refused(grid(PointUm::new(49_750.0, 0.0)));
    assert!(
        why.starts_with("2 of the grid's 6 sites are beyond the stage's travel"),
        "{why}"
    );
    assert!(
        why.contains("column 2 and row 0") && why.contains("(50250, 0) µm"),
        "{why}"
    );
    assert!(
        why.contains("x, 50250 µm, is beyond the stage's travel, -50000 to 50000 µm"),
        "{why}"
    );
    // Down the image, its rows run off the travel's y.
    let why = refused(grid(PointUm::new(0.0, 37_400.0)));
    assert!(why.contains("y, 37650 µm, is beyond"), "{why}");
    // A start that isn't a number is beyond every travel.
    assert!(refused(grid(PointUm::new(f64::NAN, 0.0))).contains("6 of the grid's 6 sites"));
}

#[test]
fn a_list_of_places_is_visited_in_order_each_named() {
    let settings = PositionsSettings {
        places: vec![
            Place::new("well A1", 100.0, 200.0),
            Place::new("well A2", -100.0, 200.0).at_z(12.5),
            Place::new("well B1", 100.0, -200.0),
        ],
    };
    let start = StagePos::new(Um(0.0), Um(0.0), Um(-3.0));
    let mut list = Places::new(&settings, start, &travel()).unwrap();
    assert_eq!(list.planned(), Some(3));
    let names: Vec<_> = list
        .sites()
        .unwrap()
        .iter()
        .map(|s| s.name.clone().unwrap())
        .collect();
    assert_eq!(names, ["well A1", "well A2", "well B1"]);
    let visits = run(&mut list, |_| true, |_| 7.0);
    assert_eq!(
        places(&visits),
        [(100.0, 200.0), (-100.0, 200.0), (100.0, -200.0)]
    );
    assert!(
        visits
            .iter()
            .all(|v| v.site.column.is_none() && v.site.steps.is_none())
    );
    assert_eq!(list.ended(), Some(End::AllVisited));
    assert!(list.next().is_none());
}

#[test]
fn a_place_begins_from_its_own_z_else_the_last_focus_else_where_the_scan_began() {
    // Tetera's: its own z, if given; else the last focus found; else the start's.
    let settings = PositionsSettings {
        places: vec![
            Place::new("a", 0.0, 0.0),
            Place::new("b", 1.0, 0.0).at_z(40.0),
            Place::new("c", 2.0, 0.0),
            Place::new("d", 3.0, 0.0),
            Place::new("e", 4.0, 0.0),
        ],
    };
    let start = StagePos::new(Um(5.0), Um(5.0), Um(-20.0));
    let mut list = Places::new(&settings, start, &travel()).unwrap();
    let z = |list: &Places| list.next().unwrap().z;
    assert_eq!(z(&list), Some(Um(-20.0)), "no focus yet: the start's");
    list.visited(Outcome::unfocused(Um(-19.0)));
    assert_eq!(z(&list), Some(Um(40.0)), "its own");
    list.visited(Outcome::in_focus(Um(41.0)));
    assert_eq!(z(&list), Some(Um(41.0)), "the last focus");
    list.visited(Outcome::background(Um(30.0)));
    assert_eq!(z(&list), Some(Um(41.0)), "background is no focus");
    list.visited(Outcome::in_focus(Um(43.5)));
    assert_eq!(z(&list), Some(Um(43.5)), "the last focus, the latest");
}

#[test]
fn a_list_is_refused_for_a_place_beyond_the_travel() {
    let list = |places: Vec<Place>| {
        let start = StagePos::default();
        Places::new(&PositionsSettings { places }, start, &travel())
    };
    let why = refused(list(vec![
        Place::new("in", 50_000.0, -37_500.0),
        Place::new("out", 60_000.0, 0.0),
        Place::new("high", 0.0, 0.0).at_z(5_001.0),
    ]));
    assert!(
        why.contains("place \"out\", at (60000, 0) µm: x, 60000 µm, is beyond"),
        "{why}"
    );
    assert!(
        why.contains("place \"high\", at (0, 0) µm: z, 5001 µm, is beyond"),
        "{why}"
    );
    assert!(!why.contains("\"in\""), "{why}");
    assert!(list(vec![Place::new("edge", -50_000.0, 37_500.0).at_z(-5_000.0)]).is_ok());
    let begun = Places::new(
        &PositionsSettings {
            places: vec![Place::new("a", 0.0, 0.0)],
        },
        StagePos::new(Um(0.0), Um(0.0), Um(f64::NAN)),
        &travel(),
    );
    assert!(refused(begun).contains("a z of NaN"));
}

#[test]
fn a_list_is_refused_for_no_places_too_many_or_a_bad_or_shared_name() {
    let problems = |places: Vec<Place>| PositionsSettings { places }.problems();
    assert_eq!(problems(vec![]), ["a list has 1 to 1000 places, not 0"]);
    assert_eq!(
        PositionsSettings::default().problems().len(),
        1,
        "none by default"
    );
    let many: Vec<Place> = (0..=MOST_PLACES)
        .map(|k| Place::new(format!("p{k}"), 0.0, 0.0))
        .collect();
    assert_eq!(problems(many), ["a list has 1 to 1000 places, not 1001"]);
    let most: Vec<Place> = (0..MOST_PLACES)
        .map(|k| Place::new(format!("p{k}"), 0.0, 0.0))
        .collect();
    assert!(problems(most).is_empty());
    let long = "x".repeat(65);
    for name in ["", " a", "a ", "a\tb", "a\nb", long.as_str()] {
        let said = problems(vec![Place::new(name, 0.0, 0.0)]);
        assert_eq!(said.len(), 1, "{name:?}: {said:?}");
        assert!(said[0].starts_with("a place's name"), "{said:?}");
    }
    assert!(problems(vec![Place::new("x".repeat(64), 0.0, 0.0)]).is_empty());
    assert!(problems(vec![Place::new("µ ünï 位置", 0.0, 0.0)]).is_empty());
    let said = problems(vec![Place::new("a", 0.0, 0.0), Place::new("a", 1.0, 1.0)]);
    assert_eq!(said, ["more than one place is named \"a\""]);
    let said = problems(vec![
        Place::new("a", f64::NAN, 0.0),
        Place::new("b", 0.0, 0.0).at_z(f64::INFINITY),
    ]);
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(
        said.iter()
            .all(|s| s.ends_with("its coordinates are numbers")),
        "{said:?}"
    );
    // A thousand broken names are said ten at a time, the rest counted.
    let broken: Vec<Place> = (0..30).map(|_| Place::new("", 0.0, 0.0)).collect();
    let said = problems(broken);
    assert_eq!(said.len(), 11, "{said:?}");
    assert!(said[10].starts_with("and 21 more"), "{said:?}");
    let why = refused(Places::new(
        &PositionsSettings::default(),
        StagePos::default(),
        &travel(),
    ));
    assert!(why.contains("1 to 1000 places"), "{why}");
}

#[test]
fn the_settings_defaults_are_openflexures_and_each_problem_is_said() {
    assert_eq!(VERSION, 1);
    let grid = GridSettings::default();
    assert!(grid.problems().is_empty());
    let histo = HistoSettings::default();
    assert_eq!(
        (histo.overlap, histo.range_um, histo.equal_steps),
        (0.35, 5_000.0, false)
    );
    assert!(histo.problems().is_empty());
    for overlap in [0.1, 0.7] {
        assert!(
            GridSettings {
                overlap,
                ..grid.clone()
            }
            .problems()
            .is_empty()
        );
    }
    for overlap in [0.09, 0.71, f64::NAN] {
        let said = GridSettings {
            overlap,
            ..grid.clone()
        }
        .problems();
        assert_eq!(said, [format!("the overlap is 0.1 to 0.7, not {overlap}")]);
        let said = HistoSettings {
            overlap,
            ..histo.clone()
        }
        .problems();
        assert_eq!(said, [format!("the overlap is 0.1 to 0.7, not {overlap}")]);
    }
    let said = GridSettings {
        columns: 0,
        ..grid.clone()
    }
    .problems();
    assert_eq!(said, ["the columns are 1 to 100000, not 0"]);
    let said = GridSettings {
        columns: 400,
        rows: 300,
        ..grid.clone()
    }
    .problems();
    assert_eq!(
        said,
        ["a grid of 400 by 300 is 120000 sites; a scan takes at most 100000"]
    );
    let said = GridSettings {
        rows: 100_001,
        ..grid.clone()
    }
    .problems();
    assert_eq!(said[0], "the rows are 1 to 100000, not 100001");
    for range_um in [99.0, 100_001.0, f64::INFINITY] {
        let said = HistoSettings {
            range_um,
            ..histo.clone()
        }
        .problems();
        assert_eq!(
            said,
            [format!("the range is 100 to 100000 µm, not {range_um}")]
        );
    }
    let why = refused(
        HistoSettings {
            range_um: 0.0,
            overlap: 0.9,
            ..histo
        }
        .check(),
    );
    assert_eq!(
        why,
        "the overlap is 0.1 to 0.7, not 0.9; the range is 100 to 100000 µm, not 0"
    );
}

/// A workflow's settings as P4.02's may be: its own, and a planner's taken in whole.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Workflow<T: Default> {
    /// Its own.
    name: String,
    /// The planner's.
    #[serde(flatten)]
    plan: T,
}

/// `T`'s schema and default checked as settings given as a schema are (ADR-0011): within
/// the subset, and taking its default.
fn schema_of<T: JsonSchema + Serialize + Default>() -> Value {
    let schema = schemars::schema_for!(T).to_value();
    assert_eq!(unsupported(&schema), [], "{schema:#}");
    let defaults = serde_json::to_value(T::default()).unwrap();
    assert_eq!(validate(&schema, &defaults), [], "{defaults}");
    schema
}

#[test]
fn the_settings_schemas_are_within_the_subset_and_take_their_defaults() {
    let grid = schema_of::<GridSettings>();
    assert_eq!(grid["additionalProperties"], json!(false));
    let properties = &grid["properties"];
    assert_eq!(properties["overlap"]["minimum"], json!(0.1));
    assert_eq!(properties["overlap"]["maximum"], json!(0.7));
    assert_eq!(properties["columns"]["minimum"], json!(1));
    assert!(!validate(&grid, &json!({"overlap": 0.8})).is_empty());
    assert!(!validate(&grid, &json!({"rows": 0})).is_empty());
    let histo = schema_of::<HistoSettings>();
    assert_eq!(histo["properties"]["range_um"]["maximum"], json!(100_000.0));
    assert!(!validate(&histo, &json!({"range_um": 50})).is_empty());
    let positions = schema_of::<PositionsSettings>();
    let list = json!({"places": [{"name": "a", "x_um": 1.5, "y_um": -2, "z_um": null}]});
    assert_eq!(validate(&positions, &list), []);
    assert!(
        !validate(
            &positions,
            &json!({"places": [{"name": "", "x_um": 0, "y_um": 0}]})
        )
        .is_empty()
    );
    assert!(!validate(&positions, &json!({"places": [{"name": "a", "x_um": 0}]})).is_empty());
    // A workflow's settings take a planner's in whole: their schema too.
    let flat = schema_of::<Workflow<GridSettings>>();
    for name in ["name", "columns", "rows", "overlap"] {
        assert!(flat["properties"].get(name).is_some(), "{name}: {flat:#}");
    }
    assert!(!validate(&flat, &json!({"name": "a", "overlap": 0.05})).is_empty());
    schema_of::<Workflow<HistoSettings>>();
    schema_of::<Workflow<PositionsSettings>>();
}

#[test]
fn the_settings_read_from_json_each_name_its_default_when_left_out() {
    let grid: GridSettings = serde_json::from_value(json!({"rows": 5})).unwrap();
    assert_eq!(
        grid,
        GridSettings {
            rows: 5,
            ..GridSettings::default()
        }
    );
    let histo: HistoSettings = serde_json::from_value(json!({"equal_steps": true})).unwrap();
    assert_eq!(
        histo,
        HistoSettings {
            equal_steps: true,
            ..HistoSettings::default()
        }
    );
    let list: PositionsSettings =
        serde_json::from_value(json!({"places": [{"name": "a", "x_um": 1, "y_um": 2}]})).unwrap();
    assert_eq!(list.places, [Place::new("a", 1.0, 2.0)]);
    assert_eq!(
        serde_json::to_value(&list.places[0]).unwrap(),
        json!({"name": "a", "x_um": 1.0, "y_um": 2.0})
    );
    // A place refuses what it doesn't know: it is never taken in whole.
    let wrong = serde_json::from_value::<Place>(json!({"name": "a", "x_um": 1, "y_um": 2, "x": 3}));
    assert!(wrong.is_err());
    // In a workflow's settings, each side reads its own.
    // Each refuses a name it doesn't know, alone; taken in whole, the workflow's own do.
    for typo in [
        json!({"colums": 3}),
        json!({"overlap": 0.3, "rows": 2, "row": 1}),
    ] {
        let why = serde_json::from_value::<GridSettings>(typo).unwrap_err();
        assert!(why.to_string().contains("unknown field"), "{why}");
    }
    assert!(serde_json::from_value::<HistoSettings>(json!({"range": 1_000})).is_err());
    assert!(serde_json::from_value::<PositionsSettings>(json!({"place": []})).is_err());
    let flat: Workflow<GridSettings> =
        serde_json::from_value(json!({"name": "scan", "columns": 7, "overlap": 0.5})).unwrap();
    assert_eq!(flat.name, "scan");
    assert_eq!(
        flat.plan,
        GridSettings {
            columns: 7,
            overlap: 0.5,
            ..GridSettings::default()
        }
    );
    // Its own refuse what neither it nor the planner's know, in JSON and in its schema.
    let typo = json!({"name": "scan", "colums": 7});
    let why = serde_json::from_value::<Workflow<GridSettings>>(typo.clone()).unwrap_err();
    assert!(why.to_string().contains("colums"), "{why}");
    assert!(!validate(&schema_of::<Workflow<GridSettings>>(), &typo).is_empty());
    let back = serde_json::to_value(&flat).unwrap();
    assert_eq!(
        back,
        json!({"name": "scan", "columns": 7, "rows": 2, "overlap": 0.5})
    );
}

#[test]
fn ends_are_said_for_the_log_and_named_in_json() {
    let ends = [
        (End::AllVisited, "all_visited", "every site was visited"),
        (
            End::RangeReached,
            "range_reached",
            "the spiral reached its range",
        ),
        (
            End::TravelReached,
            "travel_reached",
            "the spiral reached the stage's travel",
        ),
        (
            End::Surrounded,
            "surrounded",
            "background surrounds the sample",
        ),
        (
            End::MostSites,
            "most_sites",
            "the spiral visited the most sites a scan takes, 100000",
        ),
    ];
    for (end, name, says) in ends {
        assert_eq!(serde_json::to_value(end).unwrap(), json!(name));
        assert_eq!(end.to_string(), says);
    }
    assert_eq!(serde_json::to_value(Order::Snake).unwrap(), json!("snake"));
}

#[test]
fn sites_and_visits_round_trip_in_json_saying_only_what_they_have() {
    let mut list = Places::new(
        &PositionsSettings {
            places: vec![Place::new("a", 1.0, 2.0)],
        },
        StagePos::default(),
        &travel(),
    )
    .unwrap();
    list.visited(Outcome::in_focus(Um(3.0)));
    let visit = serde_json::to_value(&list.visits()[0]).unwrap();
    let expected = json!({
        "site": {"index": 0, "at": {"x": 1.0, "y": 2.0}, "name": "a"},
        "imaged": true, "focused": true, "z": 3.0
    });
    assert_eq!(visit, expected);
    let back: Visit = serde_json::from_value(visit).unwrap();
    assert_eq!(back, list.visits()[0]);
    let site = Site {
        column: Some(2),
        row: Some(0),
        ..Site::new(5, PointUm::new(-1.0, 0.5))
    };
    let json = serde_json::to_value(&site).unwrap();
    assert_eq!(
        json,
        json!({"index": 5, "at": {"x": -1.0, "y": 0.5}, "column": 2, "row": 0})
    );
    assert_eq!(serde_json::from_value::<Site>(json).unwrap(), site);
}

/// A matrix of any camera P3.02 could measure: a pixel of `pixel` µm, turned by `degrees`,
/// mirrored where `flipped`, its axes stretched by `stretch` and skewed by `skew`.
fn any_camera(pixel: f64, degrees: f64, flipped: bool, stretch: f64, skew: f64) -> View {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let f = if flipped { -1.0 } else { 1.0 };
    let shape = [[1.0 + stretch, skew], [0.0, 1.0 - stretch]];
    let turn = [[cos * f, -sin], [sin * f, cos]];
    let m = [0, 1]
        .map(|r| [0, 1].map(|c| -pixel * (turn[r][0] * shape[0][c] + turn[r][1] * shape[1][c])));
    View {
        width: 1_600,
        height: 1_200,
        image_to_stage: m,
    }
}

prop_compose! {
    fn cameras()(
        pixel in 0.02f64..5.0,
        degrees in -180f64..180.0,
        flipped in any::<bool>(),
        stretch in -0.05f64..0.05,
        skew in -0.05f64..0.05,
    ) -> View {
        any_camera(pixel, degrees, flipped, stretch, skew)
    }
}

/// A travel of `half` about the origin, `off` along x.
fn travel_of(half: f64, off: f64) -> Travel {
    let bounds = |lo: f64, hi: f64| Bounds::new(Um(lo), Um(hi)).unwrap();
    Travel {
        x: bounds(off - half, off + half),
        y: bounds(-half, half),
        z: bounds(-half, half),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn the_steps_follow_the_image_through_any_camera(
        view in cameras(),
        overlap in 0.0f64..0.95,
        width in 16u32..8_192,
        height in 16u32..8_192,
    ) {
        let view = View { width, height, ..view };
        let step = Step::new(&view, overlap).unwrap();
        let (w, h) = (f64::from(width) * (1.0 - overlap), f64::from(height) * (1.0 - overlap));
        let tolerance = 1e-9 * w.max(h);
        prop_assert!(near(in_image(&view, step.across), (-w, 0.0), tolerance));
        prop_assert!(near(in_image(&view, step.down), (0.0, -h), tolerance));
    }

    #[test]
    fn grids_are_whole_and_unique_and_snakes_move_to_neighbours(
        view in cameras(),
        columns in 1u32..12,
        rows in 1u32..12,
        x in -1_000f64..1_000.0,
        y in -1_000f64..1_000.0,
        raster in any::<bool>(),
    ) {
        let order = if raster { Order::Raster } else { Order::Snake };
        let start = PointUm::new(x, y);
        let settings = GridSettings { columns, rows, overlap: 0.35 };
        let wide = travel_of(1e9, 0.0);
        let mut grid = Grid::new(order, &settings, &view, start, &wide).unwrap();
        let visits = run(&mut grid, |_| true, |_| 0.0);
        prop_assert_eq!(visits.len() as u32, columns * rows);
        let cells: HashSet<(u32, u32)> =
            visits.iter().map(|v| (v.site.column.unwrap(), v.site.row.unwrap())).collect();
        prop_assert_eq!(cells.len(), visits.len(), "a site twice");
        let step = grid.step();
        for (k, visit) in visits.iter().enumerate() {
            let site = &visit.site;
            prop_assert_eq!(site.index as usize, k);
            let (i, j) = (site.column.unwrap(), site.row.unwrap());
            prop_assert!(i < columns && j < rows);
            let at = start + step.of(f64::from(i), f64::from(j));
            prop_assert!(near((site.at.x, site.at.y), (at.x, at.y), 1e-9));
        }
        for pair in visits.windows(2) {
            let (a, b) = (&pair[0].site, &pair[1].site);
            let (i0, j0, i1, j1) = (a.column.unwrap(), a.row.unwrap(), b.column.unwrap(), b.row.unwrap());
            match order {
                Order::Snake => prop_assert_eq!(i0.abs_diff(i1) + j0.abs_diff(j1), 1),
                Order::Raster => prop_assert!(
                    (j1 == j0 && i1 == i0 + 1) || (j1 == j0 + 1 && i1 == 0 && i0 == columns - 1)
                ),
            }
        }
    }

    #[test]
    fn a_grid_is_within_the_travel_or_refused(
        view in cameras(),
        columns in 1u32..8,
        rows in 1u32..8,
        x in -3_000f64..3_000.0,
        y in -3_000f64..3_000.0,
        half in 500f64..5_000.0,
        off in -2_000f64..2_000.0,
    ) {
        let travel = travel_of(half, off);
        let settings = GridSettings { columns, rows, overlap: 0.35 };
        let start = PointUm::new(x, y);
        let step = Step::new(&view, 0.35).unwrap();
        let all_within = (0..columns).all(|i| (0..rows).all(|j| {
            travel.holds(start + step.of(f64::from(i), f64::from(j)))
        }));
        match Grid::new(Order::Snake, &settings, &view, start, &travel) {
            Ok(grid) => {
                prop_assert!(all_within);
                prop_assert!(grid.sites().unwrap().iter().all(|s| travel.holds(s.at)));
            }
            Err(error) => {
                prop_assert!(!all_within, "{}", error);
                prop_assert!(error.message().contains("beyond the stage's travel"));
            }
        }
    }

    #[test]
    fn a_list_is_within_the_travel_or_refused(
        places in prop::collection::vec((-6_000f64..6_000.0, -6_000f64..6_000.0, prop::option::of(-6_000f64..6_000.0)), 1..20),
        half in 1_000f64..5_000.0,
    ) {
        let travel = travel_of(half, 0.0);
        let list: Vec<Place> = (places.iter().enumerate())
            .map(|(k, &(x, y, z))| Place { name: format!("p{k}"), x_um: x, y_um: y, z_um: z })
            .collect();
        let within = list.iter().all(|p| {
            travel.holds(PointUm::new(p.x_um, p.y_um)) && p.z_um.is_none_or(|z| travel.z.holds(Um(z)))
        });
        match Places::new(&PositionsSettings { places: list }, StagePos::default(), &travel) {
            Ok(plan) => {
                prop_assert!(within);
                prop_assert!(plan.sites().unwrap().iter().all(|s| travel.holds(s.at)));
            }
            Err(error) => prop_assert!(!within, "{}", error),
        }
    }

    #[test]
    fn a_name_a_list_takes_is_one_a_frame_takes(name in "[ a-z\\t\\n\\u{00e9}\\u{4f4d}]{0,70}") {
        let ours = PositionsSettings { places: vec![Place::new(name.clone(), 0.0, 0.0)] }.problems();
        prop_assert_eq!(ours.is_empty(), check_dataset_name(&name).is_ok(), "{:?}", name);
    }
}
