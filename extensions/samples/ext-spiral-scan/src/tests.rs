//! The spiral's shape, as Tetera's sample tested it; the settings read and refused; the
//! descriptor, its panel and its schema; the card type; a scan's name; and how long a move
//! may take. Its runs are `tests/bench.rs`'s, on the HAL's fakes, and `tests/sim.rs`'s, on
//! the simulator.

use super::*;
use crate::workflow::{SpiralScan, named, panel, travel_time};
use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Duration;
use tetera_ext_api::core::{ErrorKind, Id, ManualClock, StagePos, Um, UtcTime};
use tetera_ext_api::data::card::{Downloadable, Viewer};
use tetera_ext_api::data::name::MAX_NAME;
use tetera_ext_api::data::{Dataset, DatasetKind, DatasetSpec, card_for};
use tetera_ext_api::hal::fake::stage::{FakeStage, Pace};
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::LockUse;
use tetera_ext_api::serde_json::{self, Value, json};
use tetera_ext_api::ui::Values;
use tetera_ext_api::workflow::{Category, Workflow, parse};

fn distance([ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> f64 {
    (ax - bx).hypot(ay - by)
}

/// `json`, an object, as settings.
fn values(json: Value) -> Values {
    match json {
        Value::Object(values) => values,
        other => panic!("settings are an object, not {other}"),
    }
}

#[test]
fn it_starts_in_the_middle_and_its_points_are_soon_a_spacing_apart() {
    let points: Vec<_> = spiral(10.0).take(500).collect();
    assert_eq!(points[0], [0.0, 0.0]);
    for (n, pair) in points.windows(2).enumerate() {
        // A chord is shorter than its arc, and the spiral curls most in the middle.
        let apart = distance(pair[0], pair[1]);
        let least = match n {
            0 => 5.0,
            1..6 => 8.9,
            _ => 9.7,
        };
        assert!((least..=10.0 + 1e-9).contains(&apart), "{n}: {apart}");
    }
}

#[test]
fn its_turns_are_a_spacing_apart() {
    for [x, y] in spiral(10.0).take(500) {
        // On r = bθ, the radius over the spacing is the angle in turns.
        let turns = x.hypot(y) / 10.0;
        let off = (turns - y.atan2(x) / TAU).rem_euclid(1.0);
        assert!(off.min(1.0 - off) < 1e-6 || turns < 1e-9, "{x}, {y}: {off}");
    }
}

#[test]
fn no_two_points_are_close() {
    let points: Vec<_> = spiral(10.0).take(300).collect();
    for (n, a) in points.iter().enumerate() {
        for b in &points[..n] {
            assert!(distance(*a, *b) > 5.0, "{a:?} and {b:?}");
        }
    }
}

#[test]
fn it_is_as_long_as_its_points_say() {
    // Its length over b, summed from short pieces of the curve to the last point's angle.
    let last = spiral(TAU).nth(40).unwrap();
    let end = last[0].hypot(last[1]);
    let pieces = 200_000;
    let piece = end / f64::from(pieces);
    let sum: f64 = (0..pieces)
        .map(|i| ((f64::from(i) + 0.5) * piece).hypot(1.0) * piece)
        .sum();
    assert!((sum - 40.0 * TAU).abs() < 1e-3, "{sum}");
}

#[test]
fn what_it_cant_run_with_is_refused_naming_each_setting() {
    let scan = SpiralScan::new().unwrap();
    let why = |settings: Value| scan.check(&values(settings)).unwrap_err();
    for frames in [0, 10_001] {
        let e = why(json!({ "frames": frames }));
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(e.message(), format!("frames: 1 to 10000, not {frames}"));
    }
    for spacing in [0.0, -1.0, 0.09, 10_000.5] {
        let e = why(json!({ "spacing": spacing }));
        let said = format!("spacing: 0.1 to 10000 µm, not {spacing}");
        assert_eq!(e.message(), said);
    }
    // Every problem, at once.
    let all = why(json!({ "frames": 0, "spacing": 0.0, "name": " leading" }));
    let problems: Vec<&str> = all.message().split("; ").collect();
    assert_eq!(problems.len(), 3, "{all}");
    assert!(problems[2].starts_with("name: "), "{all}");
    let good = [
        json!({}),
        json!({ "frames": 1, "spacing": 0.1 }),
        json!({ "frames": 10_000, "spacing": 10_000.0, "name": "A spiral" }),
    ];
    for settings in good {
        let checked = scan.check(&values(settings.clone()));
        checked.unwrap_or_else(|e| panic!("{settings}: {e}"));
    }
    let nan = SpiralSettings {
        spacing: f64::NAN,
        ..SpiralSettings::default()
    };
    assert_eq!(nan.problems().len(), 1, "a spacing that is no number");
}

#[test]
fn its_settings_are_read_with_their_defaults_and_a_misspelt_one_is_refused() {
    let read = |json: Value| parse::<SpiralSettings>(values(json));
    let defaults = read(json!({})).unwrap();
    assert_eq!(defaults, SpiralSettings::default());
    assert_eq!((defaults.frames, defaults.spacing), (10, 250.0));
    assert!(defaults.name.is_empty(), "named by its time");
    defaults.check().unwrap();
    let given = read(json!({ "frames": 5, "name": "A spiral" })).unwrap();
    let expected = SpiralSettings {
        frames: 5,
        name: "A spiral".into(),
        ..SpiralSettings::default()
    };
    assert_eq!(given, expected);
    let misspelt = read(json!({ "spacng": 2.0 })).unwrap_err();
    assert!(
        misspelt.message().contains("unknown field `spacng`"),
        "{misspelt}"
    );
}

#[test]
fn its_descriptor_passes_the_registrars_check_and_its_schema_holds_the_checks_limits() {
    let scan = SpiralScan::new().unwrap();
    tetera_ext_api::workflow::workflow::check(&scan).unwrap();
    let d = scan.descriptor();
    assert_eq!(
        (d.id.as_str(), d.name.as_str(), d.category),
        (ID, "Spiral scan", Category::Scan)
    );
    assert_eq!(d.lock, LockUse::Exclusive, "it moves the stage");
    assert_eq!(d.panel, panel());
    let schema = &d.settings.schema;
    let frames = &schema["properties"]["frames"];
    assert_eq!(
        (frames["minimum"].as_u64(), frames["maximum"].as_u64()),
        (Some(1), Some(u64::from(MOST_FRAMES)))
    );
    let spacing = &schema["properties"]["spacing"];
    assert_eq!(
        (spacing["minimum"].as_f64(), spacing["maximum"].as_f64()),
        (Some(LEAST_SPACING), Some(MOST_SPACING))
    );
    assert_eq!(spacing["unit"], "µm");
    assert_eq!(
        schema["properties"]["name"]["maxLength"].as_u64(),
        Some(MAX_NAME as u64)
    );
    let defaults = serde_json::to_value(SpiralSettings::default()).unwrap();
    assert_eq!(Value::Object(d.settings.defaults.clone()), defaults);
    // The panel binds its settings, and runs it.
    let panel = serde_json::to_value(&d.panel).unwrap();
    let elements = panel["elements"].as_array().unwrap();
    assert_eq!(elements.len(), 4, "{panel}");
    assert_eq!(elements[3]["action"], "run", "{panel}");
}

#[test]
fn its_card_shows_its_own_scans_and_leaves_the_others_theirs() {
    let card_type = card_type();
    card_type.check().unwrap();
    let types = [card_type];
    let scan = |kind, workflow: Option<&str>| {
        let mut spec = DatasetSpec::new("A scan", kind);
        spec.workflow = workflow.map(str::to_owned);
        Dataset::begun(Id::new(), Id::new(), &spec, UtcTime::UNIX_EPOCH)
    };
    let ours = card_for(&types, &scan(DatasetKind::Scan, Some(ID)));
    assert_eq!(ours.card_type, CARD);
    assert_eq!(ours.viewer, Viewer::Frames);
    assert_eq!(ours.downloads[0].file, Downloadable::Archive);
    assert!(!ours.downloads[0].secondary, "the whole first");
    // Another workflow's scan, and a scan of none, keep a scan's standard card.
    let theirs = card_for(&types, &scan(DatasetKind::Scan, Some("smart_scan")));
    assert_eq!(theirs.card_type, "scan");
    assert_eq!(
        card_for(&types, &scan(DatasetKind::Scan, None)).card_type,
        "scan"
    );
    let burst = card_for(&types, &scan(DatasetKind::Burst, Some(ID)));
    assert_eq!(burst.card_type, "burst", "a scan's card alone");
}

#[test]
fn a_scan_is_named_by_its_first_frames_time_in_utc() {
    let at = UtcTime::UNIX_EPOCH.saturating_add(Duration::from_millis(1_798_063_509_250));
    assert_eq!(named(at), "Spiral scan 2026-12-23 22:05:09 UTC");
    assert_eq!(
        named(UtcTime::UNIX_EPOCH),
        "Spiral scan 1970-01-01 00:00:00 UTC"
    );
}

#[test]
fn a_move_may_take_each_axis_in_turn_at_its_fastest_and_twice_that() {
    // The fake stage: x and y at 10 mm/s, z at 2 mm/s, each speeding up in a tenth of a
    // second.
    let stage = FakeStage::new(Arc::new(ManualClock::default()), Pace::Instant);
    let caps = stage.capabilities();
    let here = StagePos::default();
    let there = StagePos::new(Um(1_000.0), Um::ZERO, Um::ZERO);
    // 0.1 s along x, and 0.2 s to speed up and slow down along each axis, twice over.
    let took = travel_time(&caps, &here, &there).as_secs_f64();
    assert!((took - 2.0 * (0.1 + 3.0 * 0.2)).abs() < 1e-9, "{took}");
    assert_eq!(
        travel_time(&caps, &there, &here),
        travel_time(&caps, &here, &there)
    );
    let still = travel_time(&caps, &here, &here).as_secs_f64();
    assert!((still - 1.2).abs() < 1e-9, "{still}");
}
