//! Property tests for the stage's limits, its jogs, and its backlash compensation, on any
//! travel and any positions within it, and on the fake stage.

use proptest::prelude::*;
use std::sync::Arc;
use tetera_core::{ErrorKind, ManualClock, StagePos, Um};
use tetera_hal::fake::stage::{FakeStage, Pace};
use tetera_hal::span::Span;
use tetera_hal::stage::{Axis, AxisCapabilities, Backlash, Stage, StageCapabilities, Velocity};

/// Any stage: each axis's travel anywhere, from 1 µm to 100 mm long, at up to 10 mm/s.
fn caps() -> impl Strategy<Value = StageCapabilities> {
    let axis = (-1e4f64..1e4, 1.0f64..1e5, 1.0f64..1e4);
    (axis.clone(), axis.clone(), axis).prop_map(|(x, y, z)| StageCapabilities {
        model: "any stage".into(),
        axes: [(Axis::X, x), (Axis::Y, y), (Axis::Z, z)]
            .into_iter()
            .map(|(axis, (min, length, max_speed))| AxisCapabilities {
                axis,
                travel: Span {
                    min,
                    max: min + length,
                },
                max_speed,
                acceleration: 10.0 * max_speed,
            })
            .collect(),
        resolution: Um(0.1),
        home: None,
    })
}

/// The point `f` of the way along each axis's travel: within it for `f` from 0 to 1.
fn along(caps: &StageCapabilities, f: [f64; 3]) -> StagePos {
    Axis::ALL
        .iter()
        .zip(f)
        .fold(StagePos::default(), |pos, (&axis, f)| {
            let t = caps.axis(axis).unwrap().travel;
            let v = if f <= 0.0 {
                t.min
            } else if f >= 1.0 {
                t.max
            } else {
                t.min + (t.max - t.min) * f
            };
            axis.with(pos, Um(v))
        })
}

/// Fractions of the travel, the ends often.
fn within() -> impl Strategy<Value = [f64; 3]> {
    let f = prop_oneof![1 => Just(0.0), 1 => Just(1.0), 6 => 0.0f64..1.0];
    [f.clone(), f.clone(), f]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn a_target_is_refused_exactly_when_a_coordinate_is_beyond_its_travel(
        caps in caps(),
        f in [-0.5f64..1.5, -0.5f64..1.5, -0.5f64..1.5],
    ) {
        let target = Axis::ALL.iter().zip(f).fold(StagePos::default(), |pos, (&axis, f)| {
            let t = caps.axis(axis).unwrap().travel;
            axis.with(pos, Um(t.min + (t.max - t.min) * f))
        });
        let inside = Axis::ALL.iter().all(|&a| caps.axis(a).unwrap().travel.holds(a.of(&target).um()));
        prop_assert_eq!(caps.check_target(&target).is_ok(), inside, "{:?}", target);
    }

    #[test]
    fn the_fake_reaches_any_target_within_its_travel_and_refuses_any_beyond(
        f in [-0.2f64..1.2, -0.2f64..1.2, -0.2f64..1.2],
        backlash in [-50.0f64..50.0, -50.0f64..50.0, -50.0f64..50.0],
    ) {
        let stage = FakeStage::new(Arc::new(ManualClock::default()), Pace::Instant);
        let caps = stage.capabilities();
        stage.set_backlash(Backlash { x: Um(backlash[0]), y: Um(backlash[1]), z: Um(backlash[2]) }).unwrap();
        stage.move_to(along(&caps, [0.5; 3]), None).unwrap();
        let before = stage.reading().unwrap().position;
        let target = Axis::ALL.iter().zip(f).fold(StagePos::default(), |pos, (&axis, f)| {
            let t = caps.axis(axis).unwrap().travel;
            axis.with(pos, Um(t.min + (t.max - t.min) * f))
        });
        match caps.check_target(&target) {
            Ok(()) => {
                stage.move_to(target, None).unwrap();
                prop_assert_eq!(stage.reading().unwrap().position, target);
            }
            Err(_) => {
                let e = stage.move_to(target, None).unwrap_err();
                prop_assert_eq!(e.kind(), ErrorKind::InvalidArgument);
                prop_assert_eq!(stage.reading().unwrap().position, before, "nothing moved");
            }
        }
    }

    #[test]
    fn a_jog_ends_within_the_travel_on_its_line_at_an_end_and_no_axis_too_fast(
        caps in caps(),
        from in within(),
        v in [-2e4f64..2e4, -2e4f64..2e4, -2e4f64..2e4],
    ) {
        let v = Velocity { x: v[0], y: v[1], z: v[2] };
        prop_assume!(v.speed() > 1.0);
        let from = along(&caps, from);
        let end = caps.jog_end(&from, &v);
        caps.check_target(&end).unwrap();
        let mut at_an_end = false;
        for a in &caps.axes {
            let (d, s, t) = ((a.axis.of(&end) - a.axis.of(&from)).um(), v.of(a.axis), a.travel);
            prop_assert!(d == 0.0 || d.signum() == s.signum(), "{:?} goes the jog's way", a.axis);
            let bound = if s > 0.0 { t.max } else { t.min };
            at_an_end |= s != 0.0 && (a.axis.of(&end).um() - bound).abs() <= 1e-6 * (t.max - t.min);
        }
        prop_assert!(at_an_end, "it ends where an axis's travel ends: {:?} from {:?}", end, from);
        // On the line: its displacement is parallel to the velocity.
        let d = [end.x - from.x, end.y - from.y, end.z - from.z].map(Um::um);
        let cross = [d[1] * v.z - d[2] * v.y, d[2] * v.x - d[0] * v.z, d[0] * v.y - d[1] * v.x];
        let scale = from.distance(&end).um() * v.speed();
        prop_assert!(cross.iter().all(|c| c.abs() <= 1e-6 * scale.max(1.0)), "{:?}", cross);
        let limited = caps.limit(&v);
        for a in &caps.axes {
            prop_assert!(limited.of(a.axis).abs() <= a.max_speed * (1.0 + 1e-12));
            prop_assert!((limited.of(a.axis) * v.speed() - v.of(a.axis) * limited.speed()).abs() <= 1e-6 * v.speed() * limited.speed(), "the same direction");
        }
    }

    #[test]
    fn a_compensated_path_ends_on_target_within_the_travel_taking_up_the_slack_its_way(
        caps in caps(),
        from in within(),
        to in within(),
        b in [-1.0f64..1.0, -1.0f64..1.0, -1.0f64..1.0],
        zero in [any::<bool>(), any::<bool>(), any::<bool>()],
    ) {
        // Each axis's backlash up to a tenth of its travel, either way, or none.
        let backlash = Axis::ALL.iter().zip(b).zip(zero).fold(Backlash::NONE, |bl, ((&axis, b), zero)| {
            let t = caps.axis(axis).unwrap().travel;
            let v = if zero { Um::ZERO } else { Um(b * (t.max - t.min) / 10.0) };
            match axis {
                Axis::X => Backlash { x: v, ..bl },
                Axis::Y => Backlash { y: v, ..bl },
                Axis::Z => Backlash { z: v, ..bl },
            }
        });
        caps.check(&backlash).unwrap();
        let (from, to) = (along(&caps, from), along(&caps, to));
        let path = backlash.path(&caps, &from, &to);
        prop_assert!(matches!(path.len(), 1 | 2), "{:?}", path);
        prop_assert_eq!(*path.last().unwrap(), to);
        for p in &path {
            caps.check_target(p).unwrap();
        }
        let points: Vec<StagePos> = std::iter::once(from).chain(path.iter().copied()).collect();
        for axis in Axis::ALL {
            let b = backlash.of(axis).um();
            let t = caps.axis(axis).unwrap().travel;
            let (start, end) = (axis.of(&from).um(), axis.of(&to).um());
            if b == 0.0 || start == end {
                // Straight to its target in the first leg, and still after.
                prop_assert!(points[1..].iter().all(|p| axis.of(p).um() == end), "{:?} goes straight", axis);
                continue;
            }
            // Its last leg that moves it goes the backlash's way, at least the backlash, or
            // as far as the travel allows.
            let last = points.windows(2).rev().find(|w| axis.of(&w[0]) != axis.of(&w[1])).unwrap();
            let moved = (axis.of(&last[1]) - axis.of(&last[0])).um() * b.signum();
            let room = if b > 0.0 { end - t.min } else { t.max - end };
            if room <= 0.0 {
                continue; // At the end of its travel it can only arrive from the other side.
            }
            prop_assert!(moved > 0.0, "{:?} ends moving its backlash's way", axis);
            prop_assert!(moved >= b.abs().min(room) * (1.0 - 1e-9), "{:?} takes up its slack: {} of {}", axis, moved, b);
        }
        prop_assert_eq!(Backlash::NONE.path(&caps, &from, &to), vec![to], "none, straight there");
    }
}
