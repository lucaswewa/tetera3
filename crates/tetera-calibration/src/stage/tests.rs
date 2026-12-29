//! The stage's record: kept and read back, stale on another stage, and its positions put in
//! the frame as it counts now.

use super::backlash::median;
use super::*;
use crate::Setup;
use serde_json::{Value, json};
use std::sync::Arc;
use tetera_core::{ManualClock, UtcTime};
use tetera_hal::fake::{FakeCamera, FakeStage, Pace};
use tetera_hal::{Span, Stage};
use tetera_ui_api::{MemorySettings, OwnerId, Stored};

fn stage() -> StageId {
    StageId {
        model: "Tetera fake stage".into(),
        step_um: 0.1,
        travel_um: Lengths {
            x: 100_000.0,
            y: 75_000.0,
            z: 10_000.0,
        },
    }
}

fn setup() -> Setup {
    let camera = FakeCamera::new(Arc::new(ManualClock::default()), 30.0);
    Setup::of(&camera, Some("10x")).unwrap()
}

fn axis(min: f64, max: f64, inverted: bool) -> AxisFraming {
    AxisFraming {
        travel: Span { min, max },
        inverted,
    }
}

fn framing(x: AxisFraming, y: AxisFraming, z: AxisFraming) -> Framing {
    Framing { x, y, z }
}

/// The fake stage's own frame: each axis from 0, none turned.
fn own() -> Framing {
    framing(
        axis(0.0, 100_000.0, false),
        axis(0.0, 75_000.0, false),
        axis(0.0, 10_000.0, false),
    )
}

fn end(at_um: f64, found: Found) -> End {
    End { at_um, found }
}

fn range() -> Range {
    Range {
        setup: setup(),
        made: UtcTime::UNIX_EPOCH,
        framing: own(),
        x: AxisRange::new(
            end(1_000.0, Found::Image),
            end(9_000.0, Found::Image),
            0.1,
            43.2,
            0.24,
            Some(Focus {
                at_min_um: -3.0,
                at_max_um: 5.0,
            }),
        ),
        y: AxisRange::new(
            end(500.0, Found::Travel),
            end(70_000.0, Found::Bound),
            0.1,
            43.2,
            0.24,
            None,
        ),
        recentred: None,
    }
}

#[test]
fn a_record_is_kept_with_each_part_and_read_back() {
    let store = MemorySettings::new();
    let mut record = StageCalibration::load_or_new(&store, &stage()).unwrap();
    assert_eq!(record, StageCalibration::new(stage()), "nothing yet");
    record.range = Some(range());
    record.backlash = Some(MeasuredBacklash {
        setup: setup(),
        made: UtcTime::UNIX_EPOCH,
        x: AxisBacklash::new(vec![5.1, 4.9, 5.0, 5.4], 0.1, 28.8),
        y: AxisBacklash::new(vec![2.0, 2.2, 2.1], 0.1, 28.8),
    });
    record.z_direction = Some(ZDirection::new(UtcTime::UNIX_EPOCH, Seen::Up, true));
    record.save(&store).unwrap();
    let kept = StageCalibration::load(&store, &stage()).unwrap();
    assert_eq!(kept, Some(record.clone()));
    let stored = store
        .load(&OwnerId::new("calibration.stage").unwrap())
        .unwrap()
        .expect("kept as calibration.stage");
    assert_eq!(stored.version, 1);
}

#[test]
fn its_json_is_as_the_app_reads_it() {
    let mut record = StageCalibration::new(stage());
    record.range = Some(range());
    record.z_direction = Some(ZDirection::new(UtcTime::UNIX_EPOCH, Seen::Down, false));
    let json = serde_json::to_value(&record).unwrap();
    assert_eq!(json["stage"]["step_um"], json!(0.1));
    assert_eq!(json["stage"]["travel_um"]["y"], json!(75_000.0));
    let x = &json["range"]["x"];
    assert_eq!(x["min"], json!({"at_um": 1_000.0, "found": "image"}));
    assert_eq!(x["travel_um"], json!(8_000.0));
    assert_eq!(x["travel_steps"], json!(80_000));
    assert_eq!(x["middle_um"], json!(5_000.0));
    assert_eq!(x["focus"], json!({"at_min_um": -3.0, "at_max_um": 5.0}));
    assert_eq!(json["range"]["y"]["min"]["found"], json!("travel"));
    assert_eq!(json["range"]["y"]["max"]["found"], json!("bound"));
    assert_eq!(json["range"]["y"]["focus"], Value::Null);
    assert_eq!(
        json["range"]["framing"]["x"],
        json!({"travel": {"min": 0.0, "max": 100_000.0}, "inverted": false})
    );
    assert_eq!(json["range"]["recentred"], Value::Null);
    assert_eq!(json["backlash"], Value::Null);
    assert_eq!(
        json["z_direction"],
        json!({"made": "1970-01-01T00:00:00Z", "seen": "down", "was_inverted": false, "inverted": true})
    );
}

#[test]
fn a_record_of_another_stage_is_stale_and_one_in_another_frame_isnt() {
    let store = MemorySettings::new();
    let mut record = StageCalibration::new(stage());
    record.range = Some(range());
    record.save(&store).unwrap();
    let changes: [fn(&mut StageId); 4] = [
        |s| s.model = "Another stage".into(),
        |s| s.step_um = 0.3125,
        |s| s.travel_um.x += 1.0,
        |s| s.travel_um.z /= 2.0,
    ];
    for change in changes {
        let mut other = stage();
        change(&mut other);
        assert_eq!(
            StageCalibration::load(&store, &other).unwrap(),
            None,
            "{other:?}"
        );
        let fresh = StageCalibration::load_or_new(&store, &other).unwrap();
        assert_eq!(fresh, StageCalibration::new(other.clone()), "{other:?}");
    }
    // The fake stage's travel, moved to another origin and turned, travels as far.
    let fake = FakeStage::new(Arc::new(ManualClock::default()), Pace::Instant);
    let mut caps = fake.capabilities();
    assert!(StageId::of(&caps).is_same(&stage()));
    for a in &mut caps.axes {
        let (min, max) = (a.travel.min, a.travel.max);
        a.travel = Span {
            min: 0.3 - max - 12_345.678_9,
            max: 0.3 - min - 12_345.678_9,
        };
    }
    assert!(StageId::of(&caps).is_same(&stage()), "{caps:?}");
    assert!(
        StageCalibration::load(&store, &StageId::of(&caps))
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_position_follows_the_origin_and_the_axis_turned() {
    let own = axis(0.0, 100_000.0, false);
    // The origin at 40,000 of the stage's own.
    let moved = axis(-40_000.0, 60_000.0, false);
    assert_eq!(own.to(&moved, 41_000.0), 1_000.0);
    assert_eq!(moved.to(&own, 1_000.0), 41_000.0);
    // Turned about the same origin: the travel's ends change places, negated.
    let turned = axis(-60_000.0, 40_000.0, true);
    assert_eq!(own.to(&turned, 41_000.0), -1_000.0);
    assert_eq!(turned.to(&own, -1_000.0), 41_000.0);
    assert_eq!(moved.to(&turned, 1_000.0), -1_000.0);
    // There and back is where it was, each way round.
    let frames = [own, moved, turned, axis(-500.0, 99_500.0, true)];
    for a in &frames {
        for b in &frames {
            for p in [0.0, 123.456, 41_000.0, 99_999.9] {
                let there = a.to(b, p);
                assert!((b.to(a, there) - p).abs() < 1e-9, "{a:?} {b:?} {p}");
            }
        }
    }
    // A displacement turns with the axis, and moves with no origin.
    assert_eq!(own.by(&moved, 5.0), 5.0);
    assert_eq!(own.by(&turned, 5.0), -5.0);
    assert!(own.turns(&turned) && !own.turns(&moved));
}

#[test]
fn along_a_travel_that_isnt_finite_only_the_turn_is_followed() {
    let open = axis(f64::NEG_INFINITY, f64::INFINITY, false);
    let turned = axis(f64::NEG_INFINITY, f64::INFINITY, true);
    assert_eq!(open.to(&turned, 250.0), -250.0);
    assert_eq!(open.to(&open, 250.0), 250.0);
    assert_eq!(open.to(&axis(0.0, 10.0, false), 250.0), 250.0);
}

#[test]
fn a_range_in_another_frame_moves_its_ends_and_turns_them_with_the_axis() {
    let range = range();
    assert_eq!(range.in_frame(&own()), range, "the same frame");
    // x's origin at 5,000 and turned; y's at 70,000; z turned.
    let now = framing(
        axis(-95_000.0, 5_000.0, true),
        axis(-70_000.0, 5_000.0, false),
        axis(-10_000.0, 0.0, true),
    );
    let moved = range.in_frame(&now);
    assert_eq!(moved.framing, now);
    assert_eq!(moved.x.min, end(-4_000.0, Found::Image), "was the max");
    assert_eq!(moved.x.max, end(4_000.0, Found::Image), "was the min");
    assert_eq!(moved.x.middle_um, 0.0);
    assert_eq!(moved.x.travel_um, range.x.travel_um);
    assert_eq!(moved.x.travel_steps, range.x.travel_steps);
    assert_eq!(
        moved.x.focus,
        Some(Focus {
            at_min_um: -5.0,
            at_max_um: 3.0
        }),
        "the ends' places changed, and z turned"
    );
    assert_eq!(moved.y.min, end(-69_500.0, Found::Travel));
    assert_eq!(moved.y.max, end(0.0, Found::Bound));
    assert_eq!(range.middle(&now), (0.0, -34_750.0));
    assert_eq!(range.axis(tetera_hal::Axis::Z), None);
    // Back again, it is as it was.
    assert_eq!(moved.in_frame(&own()), range);
}

#[test]
fn the_frame_now_is_the_stages_travel_and_the_stage_owners_turned_axes() {
    let stage = FakeStage::new(Arc::new(ManualClock::default()), Pace::Instant);
    let store = MemorySettings::new();
    assert_eq!(Framing::now(&stage, &store).unwrap(), own(), "none kept");
    let owner = OwnerId::new(STAGE_OWNER).unwrap();
    let kept = json!({"backlash_steps": null, "axis_inverted": {"x": false, "y": true, "z": true}});
    store.save(&owner, Stored::new(1, kept).unwrap()).unwrap();
    let now = Framing::now(&stage, &store).unwrap();
    assert_eq!(
        (now.x.inverted, now.y.inverted, now.z.inverted),
        (false, true, true)
    );
    assert_eq!(
        now.y.travel,
        Span {
            min: 0.0,
            max: 75_000.0
        }
    );
    // In another version, and saying nothing of an axis.
    let partial = json!({"axis_inverted": {"x": true}});
    store
        .save(&owner, Stored::new(2, partial).unwrap())
        .unwrap();
    let said = inverted(&store).unwrap();
    assert_eq!(
        said,
        Inverted {
            x: true,
            y: false,
            z: false
        }
    );
    assert!(said.of(tetera_hal::Axis::X) && !said.of(tetera_hal::Axis::Z));
}

#[test]
fn an_axis_range_is_its_ends_travel_steps_and_middle() {
    let r = AxisRange::new(
        end(-1_000.2, Found::Image),
        end(1_000.1, Found::Travel),
        0.3125,
        43.2,
        0.24,
        None,
    );
    assert!((r.travel_um - 2_000.3).abs() < 1e-9);
    assert_eq!(r.travel_steps, 6_401);
    assert!((r.middle_um + 0.05).abs() < 1e-9);
    assert!(!r.min.found.is_limit() && r.max.found.is_limit() && Found::Bound.is_limit());
}

#[test]
fn the_backlash_is_its_turns_median_in_um_and_in_steps() {
    let b = AxisBacklash::new(vec![5.4, 4.9, 5.1, 5.0], 0.3125, 28.8);
    assert!((b.um - 5.05).abs() < 1e-9, "{b:?}");
    assert_eq!(b.steps, 16);
    assert_eq!(b.turns_um, [5.4, 4.9, 5.1, 5.0], "in the order made");
    assert_eq!(AxisBacklash::new(vec![3.0, 1.0, 2.0], 0.1, 1.0).um, 2.0);
    assert_eq!(AxisBacklash::new(Vec::new(), 0.1, 1.0).um, 0.0);
    assert_eq!(median(&[f64::NAN, 1.0, 2.0]), Some(2.0), "NaN sorts last");
    assert_eq!(super::range::steps(1.0, 0.0), 0, "a step of nothing");
}

#[test]
fn a_move_up_seen_going_down_turns_z() {
    let made = UtcTime::UNIX_EPOCH;
    let cases = [
        (Seen::Up, false, false),
        (Seen::Down, false, true),
        (Seen::Up, true, true),
        (Seen::Down, true, false),
    ];
    for (seen, was, must) in cases {
        let z = ZDirection::new(made, seen, was);
        assert_eq!(z.inverted, must, "{seen:?} {was}");
        assert_eq!(z.must_change(), seen == Seen::Down, "{seen:?} {was}");
    }
}
