//! The smart stack's climb on synthetic probes: found from near focus, from below and from
//! above, its planes kept about the focus, three attempts at most, and an empty field.

use super::*;
use crate::search::search;
use crate::settings::{AutofocusSettings, Mode};
use crate::synthetic::{Shape, Synthetic};

const TRAVEL: (f64, f64) = (-10_000.0, 10_000.0);

/// Half a stack's step of 2 µm made of the stage's steps of 0.3125 µm: up to 2.1875 µm.
const HALF: f64 = (2.0 + 0.3125) / 2.0;

/// A stage at `start` over a broad peak at 0, 8 µm wide, as the normalised variance's is on
/// the simulator's 10×, with a little noise and backlash.
fn broad(start: f64, seed: u64) -> Synthetic {
    let mut probe = Synthetic::new(start, 0.0, seed);
    probe.width = 8.0;
    probe.base = 1.0;
    probe.height = 1.0;
    probe.noise = 0.001;
    probe.backlash = 3.0;
    probe.resolution = 0.3125;
    probe
}

/// The climb of nine planes judged, `keep` kept, 2 µm apart, taking up 10 µm.
fn climb(window: u32, keep: u32) -> Climb {
    Climb {
        counts: Counts::new(window, keep),
        step: 2.0,
        take_up: 10.0,
        travel: TRAVEL,
    }
}

/// Autofocus, stepped, through ±60 µm.
fn refocus(probe: &mut Synthetic) -> Result<Option<f64>> {
    let settings = AutofocusSettings {
        mode: Mode::Looping,
        ..AutofocusSettings::default()
    };
    Ok(search(probe, &settings, TRAVEL)?.z_um)
}

/// The carriage's z of a plane whose screw was at `z`, rising: `z` less the backlash.
fn carried(probe: &Synthetic, z: f64) -> f64 {
    z - probe.backlash
}

#[test]
fn a_stack_near_focus_keeps_the_plane_nearest_its_peak_in_one_attempt() {
    for keep in [1, 3, 5] {
        let mut probe = broad(2.0, 11);
        let found = smart_stack(&mut probe, climb(9, keep), &mut refocus).unwrap();
        assert!(found.focused, "{keep}: {:?}", found.attempts);
        assert_eq!(found.attempts.len(), 1);
        assert_eq!(found.attempts[0].ended, Ended::Focused);
        assert_eq!(found.kept.len(), keep as usize);
        assert_eq!(found.centre, (keep as usize - 1) / 2);
        // The plane kept is within half a step of the focus, as the carriage saw it: a step
        // of the stack's, made of the stage's own steps.
        let centre = &found.kept[found.centre];
        let off = carried(&probe, centre.z_um) - probe.focus;
        assert!(off.abs() <= HALF, "{keep}: {off}");
        // The peak, between planes, nearer still.
        let peak = carried(&probe, found.focus_um.unwrap());
        assert!(peak.abs() < 0.5, "{keep}: {peak}");
        // The planes kept: a step apart, rising, centred on it.
        assert!(
            found
                .kept
                .windows(2)
                .all(|w| (w[1].z_um - w[0].z_um - 2.0).abs() < 0.32)
        );
        assert!(found.kept[found.centre].sharpness >= found.kept[0].sharpness);
        // Every plane taken still, reached from below.
        assert!(probe.measured_rising.iter().all(|&r| r));
        // It started 5 steps and half its window below where the stage stood.
        assert!((found.attempts[0].from_um - (2.0 - 9.0 * 2.0)).abs() < 1e-9);
    }
}

#[test]
fn a_focus_out_of_reach_above_is_found_by_autofocus_and_a_second_attempt() {
    // 35 µm below the focus: its first attempt climbs to 7 µm below it, and autofocus from
    // where that attempt began reaches 7 µm above it.
    let mut probe = broad(-35.0, 12);
    let found = smart_stack(&mut probe, climb(9, 1), &mut refocus).unwrap();
    assert!(found.focused, "{:?}", found.attempts);
    let ended: Vec<Ended> = found.attempts.iter().map(|a| a.ended).collect();
    assert_eq!(ended, [Ended::OutOfReach, Ended::Focused]);
    // As many planes as it may: the window and 15 more.
    assert_eq!(found.attempts[0].planes.len(), 9 + MAX_EXTRA);
    let refocused = found.attempts[0].refocused_um.unwrap();
    assert!(carried(&probe, refocused).abs() < 1.0, "{refocused}");
    let off = carried(&probe, found.kept[0].z_um);
    assert!(off.abs() <= HALF, "{off}");
    // The second attempt began below the focus autofocus found.
    let from = found.attempts[1].from_um;
    assert!((from - (refocused - 18.0)).abs() <= 0.3125, "{from}");
}

#[test]
fn a_focus_out_of_reach_of_an_attempt_and_its_autofocus_isnt_found() {
    // 50 µm below it: the attempt climbs to 22 µm below it, and autofocus from where it began
    // reaches 8 µm below it, its sharpest at its range's end.
    let mut probe = broad(-50.0, 12);
    let e = smart_stack(&mut probe, climb(9, 1), &mut refocus).unwrap();
    assert!(!e.focused);
    assert_eq!(e.attempts.len(), 1);
    assert_eq!(e.attempts[0].refocused_um, None);
}

#[test]
fn a_focus_below_the_window_restarts_from_autofocus() {
    let mut probe = broad(30.0, 13);
    let found = smart_stack(&mut probe, climb(9, 1), &mut refocus).unwrap();
    assert!(found.focused, "{:?}", found.attempts);
    let ended: Vec<Ended> = found.attempts.iter().map(|a| a.ended).collect();
    assert_eq!(ended, [Ended::Below, Ended::Focused]);
    let off = carried(&probe, found.kept[0].z_um);
    assert!(off.abs() <= HALF, "{off}");
}

#[test]
fn an_empty_field_ends_when_autofocus_finds_nothing_keeping_the_sharpest() {
    let mut probe = broad(0.0, 14);
    probe.shape = Shape::Flat;
    probe.noise = 0.002;
    let found = smart_stack(&mut probe, climb(9, 3), &mut refocus).unwrap();
    assert!(!found.focused);
    assert_eq!(found.focus_um, None);
    assert_eq!(found.attempts.len(), 1, "autofocus found nothing");
    assert_eq!(found.attempts[0].ended, Ended::OutOfReach);
    assert_eq!(found.attempts[0].refocused_um, None);
    // The planes about the sharpest it kept, three of them.
    assert_eq!(found.kept.len(), 3);
    let best = (found.kept.iter())
        .map(|s| s.sharpness)
        .fold(f64::NEG_INFINITY, f64::max);
    assert_eq!(found.kept[found.centre].sharpness, best);
    // Back where the attempt began, as autofocus left it, to the stage's step.
    let off = probe.z().unwrap() - found.attempts[0].from_um;
    assert!(off.abs() <= 0.3125 / 2.0, "{off}");
}

#[test]
fn it_makes_three_attempts_at_most() {
    // Autofocus that says it found a focus far below each time, where there's none.
    let mut probe = broad(0.0, 15);
    probe.focus = 5_000.0;
    let mut runs = 0;
    let mut lying = |p: &mut Synthetic| -> Result<Option<f64>> {
        runs += 1;
        p.move_to(-200.0 * f64::from(runs))?;
        Ok(Some(-200.0 * f64::from(runs)))
    };
    let found = smart_stack(&mut probe, climb(5, 1), &mut lying).unwrap();
    assert!(!found.focused);
    assert_eq!(found.attempts.len(), ATTEMPTS as usize);
    assert_eq!(runs, 2, "autofocus between attempts, not after the last");
    assert!(
        (found.attempts.iter()).all(|a| a.ended == Ended::OutOfReach),
        "{:?}",
        found.attempts
    );
    // Each attempt from below where autofocus left the stage.
    assert!((found.attempts[1].from_um - (-200.0 - 7.0 * 2.0)).abs() < 1e-9);
    assert!((found.attempts[2].from_um - (-400.0 - 7.0 * 2.0)).abs() < 1e-9);
}

#[test]
fn its_progress_says_each_plane_and_its_error_stops_it() {
    let mut probe = broad(2.0, 16);
    probe.fail_at = Some(4);
    let e = smart_stack(&mut probe, climb(9, 1), &mut refocus).unwrap_err();
    assert_eq!(e.kind(), tetera_ext_api::core::ErrorKind::Cancelled);
    assert_eq!(probe.measured_rising.len(), 3, "three planes, then stopped");
    assert!(
        probe.steps[0].1.starts_with("Attempt 1: plane 1 at"),
        "{:?}",
        probe.steps[0]
    );
}

#[test]
fn an_attempt_beyond_the_travel_is_refused_before_it_moves() {
    // From 2 µm: the first plane 18 µm below, its take-up 10 µm below that; the window and
    // 15 more planes, and none to keep above, 46 µm above the first.
    for (travel, fits) in [
        ((-26.0, 30.0), true),
        ((-26.1, 30.0), true),
        ((-25.9, 30.0), false),
        ((-26.0, 29.9), false),
    ] {
        let mut probe = broad(2.0, 17);
        probe.focus = 5_000.0;
        let climb = Climb {
            travel,
            ..climb(9, 1)
        };
        let mut none = |_: &mut Synthetic| -> Result<Option<f64>> { Ok(None) };
        let r = smart_stack(&mut probe, climb, &mut none);
        assert_eq!(r.is_ok(), fits, "{travel:?}");
        if let Err(e) = r {
            assert!(e.message().contains("beyond the stage's z travel"), "{e}");
            assert!(probe.moves.is_empty());
        }
    }
}
