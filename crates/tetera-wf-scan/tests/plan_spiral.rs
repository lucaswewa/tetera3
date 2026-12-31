//! P4.01's spiral, the histo scan's: microscope's round sample, range and focus, ported; the
//! spiral over any sample, checked against a search of the sample's shape; and around a
//! piece of the simulator's tissue, where its truth says the tissue is, through the
//! simulator's camera and through Checkpoint C's turned one.

use proptest::prelude::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use tetera_ext_api::core::{ErrorKind, PointUm, Result, Um, VectorUm};
use tetera_sim_sample::specimen::Specimen;
use tetera_sim_sample::{Options, Piece, Tissue, TissueConfig};
use tetera_wf_scan::plan::{
    Bounds, End, HistoSettings, Next, Outcome, Planner, Site, Spiral, Step, Travel, View, Visit,
};

/// A pixel of the simulator's camera at 10×, µm.
const PIXEL: f64 = 0.24;

/// A lattice cell, in steps from the start: across, then down.
type Cell = (i64, i64);

/// The simulator's camera at 10×, as `plan.rs` has it: 1,600 × 1,200 frames, on a mount
/// turned by `degrees`, mirrored where `flipped`, its objective `factor` of its nominal.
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

/// A travel of `half` µm about the origin, moved `off` along x.
fn travel_of(half: f64, off: f64) -> Travel {
    let bounds = |lo: f64, hi: f64| Bounds::new(Um(lo), Um(hi)).unwrap();
    Travel {
        x: bounds(off - half, off + half),
        y: bounds(-half, half),
        z: bounds(-half, half),
    }
}

/// The simulated stage's travel: x ±50 mm, y ±37.5 mm, z ±5 mm.
fn travel() -> Travel {
    let bounds = |half: f64| Bounds::new(Um(-half), Um(half)).unwrap();
    Travel {
        x: bounds(50_000.0),
        y: bounds(37_500.0),
        z: bounds(5_000.0),
    }
}

/// A step of `x` µm across, along the stage's x, and `y` down, along its y.
fn square(x: f64, y: f64) -> Step {
    Step::from_vectors(VectorUm::new(x, 0.0), VectorUm::new(0.0, y)).unwrap()
}

/// A site's place on the lattice, in half steps from the start.
fn halves(site: &Site) -> Cell {
    let steps = site.steps.expect("the spiral's sites say their steps");
    ((steps.across * 2.0) as i64, (steps.down * 2.0) as i64)
}

/// A main site's place on the lattice, in steps from the start.
fn cell(site: &Site) -> Cell {
    let (i, j) = halves(site);
    assert!(i % 2 == 0 && j % 2 == 0, "{site:?} is a between site");
    (i / 2, j / 2)
}

/// The four cells beside `c`.
fn beside(c: Cell) -> [Cell; 4] {
    [
        (c.0 - 1, c.1),
        (c.0 + 1, c.1),
        (c.0, c.1 - 1),
        (c.0, c.1 + 1),
    ]
}

/// Drives `spiral` to its end, `outcome` saying what each site gave. It fails at once where
/// the spiral gives a place twice, and where it doesn't end in 200,000 sites.
fn drive(spiral: &mut Spiral, mut outcome: impl FnMut(&Spiral, &Next) -> Outcome) -> Vec<Visit> {
    let mut given = HashSet::new();
    for _ in 0..200_000 {
        let Some(next) = spiral.next() else {
            assert!(spiral.ended().is_some(), "no site, and no end");
            return spiral.visits().to_vec();
        };
        let at = (next.site.at.x.to_bits(), next.site.at.y.to_bits());
        assert!(given.insert(at), "{:?} twice", next.site);
        let outcome = outcome(spiral, &next);
        spiral.visited(outcome);
    }
    panic!("the spiral didn't end");
}

/// Runs `spiral` to its end: an image where `sample` says, in focus there at the z `focus`
/// gives.
fn run(
    spiral: &mut Spiral,
    sample: impl Fn(PointUm) -> bool,
    focus: impl Fn(&Site) -> f64,
) -> Vec<Visit> {
    drive(spiral, |_, next| {
        let imaged = sample(next.site.at);
        Outcome {
            imaged,
            focused: imaged,
            z: Um(focus(&next.site)),
        }
    })
}

/// What a spiral should find over a sample, by a search of the lattice out from its start
/// through the sample's cells: the main sites imaged, those found to be background, and
/// whether a neighbour of an image was left out for the range or for the travel.
#[derive(Debug, Default)]
struct Shape {
    imaged: HashSet<Cell>,
    background: HashSet<Cell>,
    out_of_range: bool,
    out_of_travel: bool,
}

impl Shape {
    fn of(
        step: Step,
        start: PointUm,
        range: f64,
        travel: &Travel,
        sample: &dyn Fn(PointUm) -> bool,
    ) -> Shape {
        let mut shape = Shape::default();
        if !sample(start) {
            shape.background.insert((0, 0));
            return shape;
        }
        shape.imaged.insert((0, 0));
        let mut queue = VecDeque::from([(0, 0)]);
        while let Some(c) = queue.pop_front() {
            for n in beside(c) {
                if shape.imaged.contains(&n) || shape.background.contains(&n) {
                    continue;
                }
                let away = step.of(n.0 as f64, n.1 as f64);
                if away.length() > range {
                    shape.out_of_range = true;
                } else if !travel.holds(start + away) {
                    shape.out_of_travel = true;
                } else if sample(start + away) {
                    shape.imaged.insert(n);
                    queue.push_back(n);
                } else {
                    shape.background.insert(n);
                }
            }
        }
        shape
    }

    /// How a spiral over it ends.
    fn end(&self) -> End {
        if self.out_of_range {
            End::RangeReached
        } else if self.out_of_travel {
            End::TravelReached
        } else {
            End::Surrounded
        }
    }
}

/// Runs `spiral`, from `start` within `range` and `travel`, over `sample` to its end, and
/// checks it: no site twice; every site within the range and the travel; each main site
/// after the first beside an image before it; each between site halfway between an image and
/// background beside it, and each such pair with one; the images and background what a
/// search of the sample finds; and the end what that search says. Gives the visits.
fn check(
    spiral: &mut Spiral,
    start: PointUm,
    range: f64,
    travel: &Travel,
    sample: &dyn Fn(PointUm) -> bool,
) -> Vec<Visit> {
    let step = spiral.step();
    let visits = run(spiral, sample, |site| site.at.x / 10.0);
    let mut seen = HashSet::new();
    let mut places = HashSet::new();
    for (k, visit) in visits.iter().enumerate() {
        let site = &visit.site;
        assert_eq!(site.index as usize, k);
        assert!(seen.insert(halves(site)), "{site:?} twice");
        assert!(
            places.insert((site.at.x.to_bits(), site.at.y.to_bits())),
            "{site:?} twice"
        );
        assert!(travel.holds(site.at), "{site:?} beyond the travel");
        let steps = site.steps.unwrap();
        assert!(
            step.of(steps.across, steps.down).length() <= range,
            "{site:?} beyond range"
        );
        let at = start + step.of(steps.across, steps.down);
        assert!((at - site.at).length() < 1e-9, "{site:?} off its lattice");
    }
    assert_eq!(halves(&visits[0].site), (0, 0), "the start first");
    let main: HashMap<Cell, bool> = (visits.iter())
        .filter(|v| !v.site.between())
        .map(|v| (cell(&v.site), v.imaged))
        .collect();
    let mut images = HashSet::new();
    for (k, visit) in visits.iter().enumerate() {
        if visit.site.between() {
            continue;
        }
        let c = cell(&visit.site);
        assert!(
            k == 0 || beside(c).iter().any(|n| images.contains(n)),
            "{visit:?} beside no image before it"
        );
        if visit.imaged {
            images.insert(c);
        }
    }
    let between: HashSet<Cell> = (visits.iter())
        .filter(|v| v.site.between())
        .map(|v| halves(&v.site))
        .collect();
    for &(i, j) in &between {
        let ends = if i % 2 != 0 {
            [((i - 1) / 2, j / 2), ((i + 1) / 2, j / 2)]
        } else {
            [(i / 2, (j - 1) / 2), (i / 2, (j + 1) / 2)]
        };
        let kinds = ends.map(|e| main.get(&e).copied());
        assert!(
            kinds == [Some(true), Some(false)] || kinds == [Some(false), Some(true)],
            "({i}, {j}) half steps isn't between an image and background: {kinds:?}"
        );
    }
    for (&c, _) in main.iter().filter(|(_, imaged)| **imaged) {
        for n in beside(c) {
            if main.get(&n) == Some(&false) {
                let halfway = (c.0 + n.0, c.1 + n.1);
                assert!(
                    between.contains(&halfway),
                    "no site between {c:?} and {n:?}"
                );
            }
        }
    }
    let shape = Shape::of(step, start, range, travel, sample);
    let found = |imaged: bool| -> HashSet<Cell> {
        (main.iter())
            .filter(|(_, i)| **i == imaged)
            .map(|(c, _)| *c)
            .collect()
    };
    assert_eq!(found(true), shape.imaged, "the images");
    assert_eq!(found(false), shape.background, "the background");
    assert_eq!(spiral.ended(), Some(shape.end()));
    assert!(spiral.next().is_none());
    visits
}

/// A round sample of `radius` µm about `centre`.
fn disk(centre: (f64, f64), radius: f64) -> impl Fn(PointUm) -> bool {
    move |p| (p.x - centre.0).hypot(p.y - centre.1) <= radius
}

#[test]
fn the_spiral_covers_a_round_sample_and_stops_at_its_edge() {
    // microscope's: 100 µm across, 80 down, a disk of 500 about the start.
    let step = square(100.0, 80.0);
    let sample = disk((0.0, 0.0), 500.0);
    let mut spiral = Spiral::from_step(step, 10_000.0, PointUm::ORIGIN, &travel()).unwrap();
    let visits = check(&mut spiral, PointUm::ORIGIN, 10_000.0, &travel(), &sample);
    assert_eq!(spiral.ended(), Some(End::Surrounded));
    // Every lattice site on the sample is imaged.
    let imaged: HashSet<Cell> = (visits.iter())
        .filter(|v| v.imaged && !v.site.between())
        .map(|v| cell(&v.site))
        .collect();
    for i in -6..=6 {
        for j in -7..=7 {
            let on = sample(PointUm::new(100.0 * i as f64, 80.0 * j as f64));
            assert_eq!(imaged.contains(&(i, j)), on, "({i}, {j})");
        }
    }
    // The first nine go round the start, before going further.
    let first: HashSet<Cell> = visits[..9].iter().map(|v| cell(&v.site)).collect();
    let ring: HashSet<Cell> = (-1..=1)
        .flat_map(|i| (-1..=1).map(move |j| (i, j)))
        .collect();
    assert_eq!(first, ring);
    // The edge's gaps are filled: halfway from the last image along x, at 500, on the
    // radius, to the background at 600.
    let gap = visits
        .iter()
        .find(|v| v.site.between() && v.site.at == PointUm::new(550.0, 0.0));
    assert!(gap.is_some(), "no site at (550, 0)");
}

#[test]
fn the_spiral_stops_at_its_range_and_says_so() {
    // microscope's: sample everywhere, 100 µm steps, a range of 250 from (1000, 0).
    let start = PointUm::new(1_000.0, 0.0);
    let mut spiral = Spiral::from_step(square(100.0, 100.0), 250.0, start, &travel()).unwrap();
    let visits = check(&mut spiral, start, 250.0, &travel(), &|_| true);
    assert_eq!(spiral.ended(), Some(End::RangeReached));
    // Every lattice site within 250 µm, and only those.
    let sites: HashSet<Cell> = visits.iter().map(|v| cell(&v.site)).collect();
    let within: HashSet<Cell> = (-2..=2)
        .flat_map(|i| (-2..=2).map(move |j| (i, j)))
        .filter(|&(i, j)| (100.0 * i as f64).hypot(100.0 * j as f64) <= 250.0)
        .collect();
    assert_eq!(within.len(), 21);
    assert_eq!(sites, within);
}

#[test]
fn the_spiral_stops_at_the_stage_travel_and_says_so() {
    // Sample everywhere, the start 150 µm from the travel's end in x: the spiral keeps to
    // the travel within its range.
    let start = PointUm::new(49_850.0, 0.0);
    let mut spiral = Spiral::from_step(square(100.0, 100.0), 450.0, start, &travel()).unwrap();
    let visits = check(&mut spiral, start, 450.0, &travel(), &|_| true);
    assert_eq!(spiral.ended(), Some(End::RangeReached), "out of range too");
    assert!(visits.iter().all(|v| v.site.at.x <= 50_000.0));
    assert!(visits.iter().any(|v| v.site.at.x == 49_950.0));
    // Within a range that the travel cuts alone, it says the travel.
    let mut spiral = Spiral::from_step(
        square(100.0, 100.0),
        10_000.0,
        start,
        &travel_of(300.0, 49_850.0),
    )
    .unwrap();
    let visits = check(
        &mut spiral,
        start,
        10_000.0,
        &travel_of(300.0, 49_850.0),
        &|_| true,
    );
    assert_eq!(spiral.ended(), Some(End::TravelReached));
    assert_eq!(
        visits.len(),
        7 * 7,
        "the travel's 600 µm square, 100 µm apart"
    );
}

#[test]
fn the_spiral_starts_focusing_from_the_lowest_nearby_focus() {
    // microscope's, worked by hand.
    let mut spiral =
        Spiral::from_step(square(100.0, 100.0), 10_000.0, PointUm::ORIGIN, &travel()).unwrap();
    let next = |spiral: &Spiral| {
        let next = spiral.next().unwrap();
        ((next.site.at.x, next.site.at.y), next.z)
    };
    assert_eq!(next(&spiral), ((0.0, 0.0), None));
    spiral.visited(Outcome::in_focus(Um(50.0)));
    // Its neighbours are planned back across, on across, up and down, and all tie.
    assert_eq!(next(&spiral), ((-100.0, 0.0), Some(Um(50.0))));
    spiral.visited(Outcome::in_focus(Um(20.0)));
    // Then the nearest to here first: a corner, near both focused sites.
    assert_eq!(next(&spiral), ((-100.0, -100.0), Some(Um(20.0))));
    spiral.visited(Outcome::background(Um(30.0)));
    // Background: the gap to the image beside it is filled first, and the unfocused
    // background doesn't count.
    assert_eq!(next(&spiral), ((-100.0, -50.0), Some(Um(20.0))));
    let gap = spiral.next().unwrap().site;
    assert!(gap.between() && gap.column.is_none() && gap.name.is_none());
}

#[test]
fn the_spiral_goes_on_to_the_site_fewest_moves_from_where_the_stage_is() {
    // A strip of sample a field high, worked by hand: after the background below the strip
    // at (100, -100), and the gap above it, the spiral goes on along the strip, a move away,
    // before the background below the start's neighbour, two moves away though nearer the
    // start.
    let sample = |p: PointUm| p.y.abs() < 1.0 && p.x.abs() <= 500.0;
    let mut spiral =
        Spiral::from_step(square(100.0, 100.0), 10_000.0, PointUm::ORIGIN, &travel()).unwrap();
    let visits = run(&mut spiral, sample, |_| 0.0);
    let order: Vec<(f64, f64)> = visits[..10]
        .iter()
        .map(|v| (v.site.at.x, v.site.at.y))
        .collect();
    let worked = [
        (0.0, 0.0),
        (-100.0, 0.0),
        (-100.0, -100.0),
        (-100.0, -50.0),
        (0.0, -100.0),
        (0.0, -50.0),
        (100.0, 0.0),
        (100.0, -100.0),
        (100.0, -50.0),
        (200.0, 0.0),
    ];
    assert_eq!(order, worked);
    assert_eq!(spiral.ended(), Some(End::Surrounded));
    let imaged: Vec<f64> = (visits.iter())
        .filter(|v| v.imaged && !v.site.between())
        .map(|v| v.site.at.x)
        .collect();
    assert_eq!(imaged.len(), 11, "the strip's 11 fields: {imaged:?}");
}

#[test]
fn a_spiral_begun_on_background_ends_at_once_surrounded() {
    let mut spiral =
        Spiral::from_step(square(100.0, 100.0), 10_000.0, PointUm::ORIGIN, &travel()).unwrap();
    assert_eq!(spiral.planned(), None, "the spiral finds its own sites");
    assert!(spiral.sites().is_none());
    spiral.visited(Outcome::background(Um::ZERO));
    assert_eq!(spiral.ended(), Some(End::Surrounded));
    assert_eq!(spiral.visits().len(), 1);
    assert!(spiral.next().is_none());
    spiral.visited(Outcome::in_focus(Um::ZERO));
    assert_eq!(spiral.visits().len(), 1, "nothing once ended");
}

#[test]
fn a_spiral_is_refused_beyond_the_travel_or_with_a_bad_range_or_settings() {
    let refused = |result: Result<Spiral>| {
        let error = result.expect_err("refused");
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        error.message().to_string()
    };
    let step = square(100.0, 100.0);
    let why = refused(Spiral::from_step(
        step,
        1_000.0,
        PointUm::new(0.0, 40_000.0),
        &travel(),
    ));
    assert!(
        why.contains("the spiral's start, (0, 40000) µm: y, 40000 µm, is beyond"),
        "{why}"
    );
    let zero = Step {
        across: VectorUm::ZERO,
        down: VectorUm::new(0.0, 100.0),
    };
    let why = refused(Spiral::from_step(zero, 1_000.0, PointUm::ORIGIN, &travel()));
    assert!(why.contains("zero"), "{why}");
    for range in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(
            refused(Spiral::from_step(step, range, PointUm::ORIGIN, &travel())).contains("range")
        );
    }
    let settings = HistoSettings {
        overlap: 0.8,
        ..HistoSettings::default()
    };
    let view = camera(0.0, false, 1.0);
    let why = refused(Spiral::new(&settings, &view, PointUm::ORIGIN, &travel()));
    assert_eq!(why, "the overlap is 0.1 to 0.7, not 0.8");
    let flat = View {
        image_to_stage: [[0.0, 0.0], [0.0, 0.0]],
        ..view
    };
    assert!(
        refused(Spiral::new(
            &HistoSettings::default(),
            &flat,
            PointUm::ORIGIN,
            &travel()
        ))
        .contains("zero")
    );
}

#[test]
fn the_histo_settings_make_the_step_and_its_equal_steps() {
    let view = camera(30.0, true, 0.988);
    let settings = HistoSettings::default();
    let spiral = Spiral::new(&settings, &view, PointUm::ORIGIN, &travel()).unwrap();
    assert_eq!(spiral.step(), Step::new(&view, 0.35).unwrap());
    assert_eq!(spiral.range_um(), 5_000.0);
    let equal = HistoSettings {
        equal_steps: true,
        ..settings
    };
    let spiral = Spiral::new(&equal, &view, PointUm::ORIGIN, &travel()).unwrap();
    assert_eq!(spiral.step(), Step::new(&view, 0.35).unwrap().equal());
    let step = spiral.step();
    assert!((step.across.length() - step.down.length()).abs() < 1e-9);
}

/// The z to begin from at `site`, by the rule: the lowest of the focused sites within a step
/// across and a step down of it; else the lowest of the focused sites nearest it, to the
/// nanometre.
fn spiral_z(step: Step, visits: &[Visit], site: &Site) -> (Option<Um>, bool) {
    let at = site.steps.unwrap();
    let focused: Vec<&Visit> = visits.iter().filter(|v| v.focused).collect();
    let offset = |v: &Visit| {
        let s = v.site.steps.unwrap();
        (s.across - at.across, s.down - at.down)
    };
    let lowest = |pool: Vec<&&Visit>| pool.iter().map(|v| v.z).min_by(|a, b| a.0.total_cmp(&b.0));
    let near: Vec<&&Visit> = (focused.iter())
        .filter(|v| {
            let (i, j) = offset(v);
            i.abs() <= 1.0 && j.abs() <= 1.0
        })
        .collect();
    if !near.is_empty() {
        return (lowest(near), true);
    }
    let apart = |v: &Visit| {
        let (i, j) = offset(v);
        (step.of(i, j).length() * 1_000.0).round() as i64
    };
    let nearest = focused.iter().map(|v| apart(v)).min();
    let pool: Vec<&&Visit> = focused
        .iter()
        .filter(|v| Some(apart(v)) == nearest)
        .collect();
    (lowest(pool), false)
}

/// A small deterministic generator, for what a scan finds at each site.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// A camera P3.02 could measure: turned, mirrored, its axes stretched and skewed a little.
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
        pixel in 0.06f64..0.14,
        degrees in -180f64..180.0,
        flipped in any::<bool>(),
        stretch in -0.05f64..0.05,
        skew in -0.05f64..0.05,
    ) -> View {
        any_camera(pixel, degrees, flipped, stretch, skew)
    }
}

prop_compose! {
    /// One to four disks, each 100 to 500 µm across its radius, within 600 µm of the start.
    fn blobs()(disks in prop::collection::vec((-600f64..600.0, -600f64..600.0, 100f64..500.0), 1..=4))
        -> Vec<(f64, f64, f64)> {
        disks
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn the_spiral_keeps_its_properties_over_any_sample(
        disks in blobs(),
        view in cameras(),
        overlap in 0.1f64..0.7,
        equal in any::<bool>(),
        range in 200f64..1_100.0,
        half in 600f64..2_000.0,
        off in -500f64..500.0,
    ) {
        let sample = |p: PointUm| disks.iter().any(|&(x, y, r)| (p.x - x).hypot(p.y - y) <= r);
        let travel = travel_of(half, off);
        let settings = HistoSettings { overlap, range_um: range.max(100.0), equal_steps: equal };
        let mut spiral = Spiral::new(&settings, &view, PointUm::ORIGIN, &travel).unwrap();
        check(&mut spiral, PointUm::ORIGIN, settings.range_um, &travel, &sample);
    }

    #[test]
    fn the_spiral_follows_its_focus_rule_on_any_scan(
        seed in 1u64..u64::MAX,
        centre in (-300f64..300.0, -300f64..300.0),
        radius in 200f64..700.0,
        view in cameras(),
    ) {
        let sample = disk(centre, radius);
        let mut random = Random(seed);
        let mut spiral = Spiral::new(&HistoSettings { range_um: 2_000.0, ..HistoSettings::default() }, &view, PointUm::ORIGIN, &travel()).unwrap();
        let step = spiral.step();
        drive(&mut spiral, |spiral, Next { site, z }| {
            let (expected, _) = spiral_z(step, spiral.visits(), site);
            assert_eq!(*z, expected, "at {site:?}");
            // Autofocus fails often, so that some sites have no focus near.
            let imaged = sample(site.at);
            let focused = imaged && random.below(3) == 0;
            let z = Um(random.below(1_000) as f64 - 500.0);
            Outcome { imaged, focused, z }
        });
    }
}

#[test]
fn the_focus_rule_reaches_past_its_near_sites_on_random_scans() {
    // The rule's second half: some sites have no focus within a step, and begin from the
    // nearest. Over these seeds, some do.
    let mut far = 0;
    for seed in 1..40u64 {
        let mut random = Random(seed * 7_919);
        let sample = disk((0.0, 0.0), 600.0);
        let view = camera(0.0, false, 1.0);
        let settings = HistoSettings::default();
        let mut spiral = Spiral::new(&settings, &view, PointUm::ORIGIN, &travel()).unwrap();
        let step = spiral.step();
        drive(&mut spiral, |spiral, Next { site, z }| {
            let (expected, near) = spiral_z(step, spiral.visits(), site);
            assert_eq!(*z, expected, "at {site:?}");
            far += usize::from(!near && expected.is_some());
            let imaged = sample(site.at);
            let focused = imaged && random.below(3) == 0;
            Outcome {
                imaged,
                focused,
                z: Um(random.below(100) as f64),
            }
        });
    }
    assert!(far > 0, "no site was far from every focus");
}

/// Whether the field at `at` through `view` is sample, as the histo scan judges it: more than
/// a quarter of it tissue, P3.04's coverage by default, by `specimen`'s truth at 16 × 12
/// points over the field. A pixel p of a frame taken at `at` shows the slide at
/// `at + image_to_stage·(middle − p)` (ADR-0041).
fn field_is_sample(specimen: &dyn Specimen, view: &View, at: PointUm) -> bool {
    let m = view.image_to_stage;
    let (w, h) = (f64::from(view.width), f64::from(view.height));
    let mut tissue = 0.0;
    for u in 0..16 {
        for v in 0..12 {
            let du = (f64::from(u) + 0.5) / 16.0 * w - w / 2.0;
            let dv = (f64::from(v) + 0.5) / 12.0 * h - h / 2.0;
            let x = at.x - (m[0][0] * du + m[0][1] * dv);
            let y = at.y - (m[1][0] * du + m[1][1] * dv);
            tissue += f64::from(specimen.tissue(PointUm::new(x, y)));
        }
    }
    tissue / 192.0 > 0.25
}

/// A piece of the simulator's own section, seed 7: `radii` µm about `centre`.
fn piece(centre: [f64; 2], radii: [f64; 2]) -> Tissue {
    let config = TissueConfig {
        pieces: vec![Piece { centre, radii }],
        ..TissueConfig::default()
    };
    Tissue::with(config, &Options::cpu()).unwrap()
}

/// Spirals around `tissue` through `view` on the defaults, from the field nearest `near` that
/// is sample, and checks it: against a search of the tissue's shape, as its truth gives it,
/// surrounded at the end. Gives the visits, and how many main sites were imaged.
fn around(tissue: &Tissue, view: &View, near: PointUm) -> (Vec<Visit>, usize) {
    let settings = HistoSettings::default();
    let step = Step::new(view, settings.overlap).unwrap();
    let known = RefCell::new(HashMap::new());
    let sample = |p: PointUm| {
        let key = (p.x.to_bits(), p.y.to_bits());
        *known
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| field_is_sample(tissue, view, p))
    };
    let start = (0..=6i32)
        .flat_map(|r| (-r..=r).flat_map(move |i| (-r..=r).map(move |j| (i, j))))
        .map(|(i, j)| near + step.of(f64::from(i), f64::from(j)))
        .find(|&p| sample(p))
        .expect("tissue near the piece's middle");
    let mut spiral = Spiral::new(&settings, view, start, &travel()).unwrap();
    let visits = check(&mut spiral, start, settings.range_um, &travel(), &sample);
    assert_eq!(
        spiral.ended(),
        Some(End::Surrounded),
        "within the 5 mm range"
    );
    let images = visits
        .iter()
        .filter(|v| v.imaged && !v.site.between())
        .count();
    (visits, images)
}

#[test]
fn the_spiral_on_the_defaults_surrounds_a_piece_of_the_simulators_tissue_and_stops() {
    let tissue = piece([2_000.0, -1_000.0], [1_200.0, 800.0]);
    let view = camera(0.0, false, 1.0);
    let (visits, images) = around(&tissue, &view, PointUm::new(2_000.0, -1_000.0));
    // The piece is some 60 fields of 250 × 187 µm: the spiral images it, and the glass round
    // it, and no more.
    assert!((30..=120).contains(&images), "{images} fields imaged");
    let furthest = (visits.iter())
        .map(|v| (v.site.at.x - 2_000.0).hypot(v.site.at.y + 1_000.0))
        .fold(0.0, f64::max);
    assert!(
        furthest < 1_200.0 + 120.0 + 600.0,
        "a site {furthest} µm from the piece's middle"
    );
}

#[test]
fn the_spiral_on_checkpoint_c_camera_surrounds_the_tissue_along_its_turned_fields() {
    let tissue = piece([-3_000.0, 2_500.0], [900.0, 1_400.0]);
    let view = camera(30.0, true, 0.988);
    let (visits, images) = around(&tissue, &view, PointUm::new(-3_000.0, 2_500.0));
    assert!((30..=120).contains(&images), "{images} fields imaged");
    // Its sites step along the image's turned axes: each main site's offset from the start
    // is whole fields of the image, right and down.
    let start = visits[0].site.at;
    let [[a, b], [c, d]] = view.image_to_stage;
    let det = a * d - b * c;
    for visit in visits.iter().filter(|v| !v.site.between()) {
        let v = visit.site.at - start;
        let (u, w) = ((d * v.x - b * v.y) / det, (a * v.y - c * v.x) / det);
        let (i, j) = cell(&visit.site);
        assert!((u + 1_040.0 * i as f64).abs() < 1e-6 && (w + 780.0 * j as f64).abs() < 1e-6);
    }
}
