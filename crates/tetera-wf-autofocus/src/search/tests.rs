//! The search through synthetic probes (Tetera's, P1.16a): known curves with noise, a stage
//! with backlash and steps, flat curves and peaks beyond the range, refusals, progress and
//! its error, each by steps and by sweeps; and sweeps whose frames are lost at the camera,
//! or measured more slowly than they come, before their pace is timed or after, and on a stage
//! that sweeps no slower than some speed (P4.10).

use super::*;
use crate::synthetic::{Shape, Synthetic};
use tetera_ext_api::core::ErrorKind;

const TRAVEL: (f64, f64) = (0.0, 10_000.0);

/// Tetera's search in µm for a depth of field `d`: ±8 d in steps of d, then ±2 d in halves,
/// taking up 10 µm.
fn tetera(d: f64, mode: Mode) -> AutofocusSettings {
    AutofocusSettings {
        mode,
        range_um: 16.0 * d,
        step_um: d,
        fine_range_um: 4.0 * d,
        fine_step_um: d / 2.0,
        take_up_um: 10.0,
        ..AutofocusSettings::default()
    }
}

/// The search, 100 times at 50×'s depth of field through the virtual stage's steps and 2 µm
/// of backlash, from starts within ±6 d, on Gaussian and Lorentzian peaks of `widths` depths
/// of field and `noise`: the trials within a quarter of the depth of field, and the worst
/// error, µm. The backlash shifts the window the carriage sees by its own size, so ±8 d
/// leaves room for 1.5 d; a sweep's frames lie from half a step within its ends, so a fast
/// search's starts are within ±5 d.
fn trials(widths: &[f64], noise: f64, mode: Mode) -> (usize, f64) {
    let d = 1.9;
    let reach = match mode {
        Mode::Looping => 6.0,
        Mode::Fast => 5.0,
    };
    let mut within = 0;
    let mut worst = 0.0f64;
    for trial in 0..100u64 {
        let mut offsets = Synthetic::new(0.0, 0.0, 1_000 + trial);
        let offset = (offsets.uniform() * 2.0 - 1.0) * reach * d;
        let mut probe = Synthetic::new(1_000.0, 1_000.0 + offset, trial);
        probe.backlash = 2.0;
        probe.resolution = 0.3125;
        probe.noise = noise;
        probe.width = d * widths[trial as usize % widths.len()];
        probe.shape = match trial % 2 {
            0 => Shape::Gaussian,
            _ => Shape::Lorentzian,
        };
        let focus = search(&mut probe, &tetera(d, mode), TRAVEL).unwrap();
        let z = focus.found().unwrap();
        assert_eq!(
            probe.z().unwrap(),
            (z / 0.3125).round() * 0.3125,
            "the stage at the focus"
        );
        let error = (probe.carriage() - probe.focus).abs();
        worst = worst.max(error);
        within += usize::from(error <= d / 4.0);
        assert!(
            probe.measured_rising.iter().all(|&r| r),
            "every still measure from below"
        );
        if mode == Mode::Looping {
            assert_eq!(focus.of(Pass::Coarse).len(), 17);
            assert!(focus.of(Pass::Fine).len() <= 9);
        }
    }
    (within, worst)
}

#[test]
fn the_search_finds_a_known_peak_within_a_quarter_of_the_depth_of_field_in_99_of_100() {
    for mode in [Mode::Looping, Mode::Fast] {
        // As sharp as the gradient measures' on the simulator, with 1 % noise.
        let (within, worst) = trials(&[0.75, 1.0, 1.25], 0.01, mode);
        assert!(
            within >= 99,
            "{mode:?}: {within} of 100 within d / 4; the worst {worst:.3} µm"
        );
        // As broad as the normalised variance's, and broader, with its smaller noise: the fine
        // pass's reach and its fit of the top half see the flat top's fall.
        let (within, worst) = trials(&[2.5, 4.0, 5.0, 6.0], 0.002, mode);
        assert!(
            within >= 99,
            "{mode:?}: {within} of 100 within d / 4; the worst {worst:.3} µm"
        );
    }
}

#[test]
fn backlash_is_taken_up_before_each_pass_and_the_focus() {
    let d = 7.9;
    for mode in [Mode::Looping, Mode::Fast] {
        let mut probe = Synthetic::new(2_000.0, 2_013.0, 7);
        probe.backlash = 6.0;
        probe.width = d;
        probe.base = 2.0;
        let settings = tetera(d, mode);
        let focus = search(&mut probe, &settings, TRAVEL).unwrap();
        // The carriage lags the screw by the backlash, measured and final alike.
        let carriage = probe.carriage();
        assert!(
            (carriage - 2_013.0).abs() <= d / 20.0,
            "{mode:?}: {carriage}"
        );
        let z = focus.z_um.unwrap();
        assert!((z - 2_019.0).abs() <= d / 20.0, "{mode:?}: {focus:?}");
        // Each pass and the focus: down by the take-up, then up.
        let downs: Vec<(f64, f64)> = (probe.moves.iter().copied())
            .filter(|(from, to)| to < from)
            .collect();
        assert_eq!(
            downs.len(),
            3,
            "{mode:?}: the coarse pass, the fine, the focus: {downs:?}"
        );
        for (i, &(from, to)) in probe.moves.iter().enumerate() {
            if to < from {
                let (up_from, up_to) = probe.moves[i + 1];
                assert_eq!(up_from, to);
                assert!(
                    (up_to - to - settings.take_up_um).abs() < 1e-9,
                    "taken up by 10 µm"
                );
            }
        }
        assert!(probe.measured_rising.iter().all(|&r| r));
        assert_eq!((focus.start_um, focus.mode), (2_000.0, mode));
        // The coarse pass through the range, then the fine about its focus.
        let coarse: Vec<f64> = focus.of(Pass::Coarse).iter().map(|s| s.0).collect();
        let fine: Vec<f64> = focus.of(Pass::Fine).iter().map(|s| s.0).collect();
        match mode {
            Mode::Looping => {
                assert_eq!(coarse.len(), 17);
                assert!((coarse[0] - (2_000.0 - 8.0 * d)).abs() < 1e-9);
                assert!((coarse[16] - (2_000.0 + 8.0 * d)).abs() < 1e-9);
                assert_eq!(fine.len(), 9);
                assert!(
                    fine.windows(2)
                        .all(|w| (w[1] - w[0] - d / 2.0).abs() < 1e-9)
                );
            }
            Mode::Fast => {
                // A frame each step, as the sweep's speed is a step a frame time.
                assert!(coarse.windows(2).all(|w| (w[1] - w[0] - d).abs() < 1e-6));
                assert!(coarse[0] > 2_000.0 - 8.0 * d && coarse[0] < 2_000.0 - 7.0 * d);
                // The coarse sweep goes a step past the range's top, the fine one a fine
                // step past its own, and neither keeps a frame beyond it.
                let top = 2_000.0 + 8.0 * d;
                assert!(coarse[coarse.len() - 1] > top - d && coarse[coarse.len() - 1] <= top);
                let ups: Vec<f64> = (probe.moves.iter())
                    .filter(|(from, to)| to - from > settings.take_up_um + 1e-9)
                    .map(|&(_, to)| to)
                    .collect();
                assert_eq!(ups.len(), 2, "the two sweeps: {:?}", probe.moves);
                assert!((ups[0] - (top + d)).abs() < 1e-9, "{ups:?}");
                let fine_top = (centroid(&focus.of(Pass::Coarse)).unwrap() + 2.0 * d).min(top);
                assert!((ups[1] - (fine_top + d / 2.0)).abs() < 1e-9, "{ups:?}");
                assert!(fine.iter().all(|&z| z <= fine_top), "{fine:?}");
                assert!(
                    fine.windows(2)
                        .all(|w| (w[1] - w[0] - d / 2.0).abs() < 1e-6)
                );
                let speeds = &probe.speeds;
                // 1/15 s is a whole number of nanoseconds only to within one.
                assert!((speeds[0] / (d * 15.0) - 1.0).abs() < 1e-7, "{speeds:?}");
                assert!((speeds[1] / (d * 7.5) - 1.0).abs() < 1e-7, "{speeds:?}");
            }
        }
        // The fine pass is about the coarse pass's centroid.
        let centre = centroid(&focus.of(Pass::Coarse)).unwrap();
        assert!(
            fine[0] >= centre - 2.0 * d - 1e-9 && fine[fine.len() - 1] <= centre + 2.0 * d + 1e-9
        );
        // The rise: the coarse pass's sharpest over its least sharp.
        assert!((focus.rise - rise(&focus.of(Pass::Coarse))).abs() < 1e-12);
        // The focus: the fine pass's vertex.
        assert_eq!(focus.z_um, Some(vertex(&focus.of(Pass::Fine))));
    }
}

#[test]
fn a_flat_curve_finds_no_focus_and_the_stage_goes_back_to_its_start_from_below() {
    for mode in [Mode::Looping, Mode::Fast] {
        let mut probe = Synthetic::new(1_500.0, 1_500.0, 3);
        probe.shape = Shape::Flat;
        probe.noise = 0.005;
        probe.backlash = 4.0;
        let focus = search(&mut probe, &tetera(3.4, mode), TRAVEL).unwrap();
        assert_eq!(focus.z_um, None);
        let why = focus.why_not.clone().unwrap();
        assert!(why.contains("nothing to focus on"), "{why}");
        assert_eq!(probe.z().unwrap(), 1_500.0, "back at the start");
        assert!(
            probe.moves.last().is_some_and(|(from, to)| to > from),
            "from below"
        );
        assert!(focus.of(Pass::Fine).is_empty(), "no fine pass");
        assert!(focus.rise < MIN_RISE, "{}", focus.rise);
        let e = focus.found().unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
        assert!(e.to_string().contains("nothing to focus on"), "{e}");
    }
    // A curve rising just past the least rise is a focus; one just short isn't.
    for (height, found) in [(0.04, true), (0.02, false)] {
        let mut probe = Synthetic::new(1_500.0, 1_500.0, 3);
        probe.height = height;
        probe.width = 3.4;
        let focus = search(&mut probe, &tetera(3.4, Mode::Looping), TRAVEL).unwrap();
        assert_eq!(focus.z_um.is_some(), found, "{height}: {focus:?}");
    }
    // Nothing measured but 0: no rise.
    let mut probe = Synthetic::new(1_500.0, 1_500.0, 3);
    probe.base = 0.0;
    probe.shape = Shape::Flat;
    let focus = search(&mut probe, &tetera(3.4, Mode::Looping), TRAVEL).unwrap();
    assert_eq!((focus.z_um, focus.rise), (None, 0.0));
}

#[test]
fn a_peak_at_the_ranges_end_finds_no_focus() {
    for mode in [Mode::Looping, Mode::Fast] {
        for (focus_at, end) in [
            (1_500.0 + 14.0 * 3.4, "top"),
            (1_500.0 - 14.0 * 3.4, "bottom"),
        ] {
            let mut probe = Synthetic::new(1_500.0, focus_at, 5);
            probe.width = 4.0 * 3.4;
            let focus = search(&mut probe, &tetera(3.4, mode), TRAVEL).unwrap();
            assert_eq!(focus.z_um, None, "{mode:?}, {end}");
            let why = focus.why_not.unwrap();
            assert!(why.contains("range's end"), "{why}");
            assert_eq!(probe.z().unwrap(), 1_500.0);
            // A peak well inside is found.
            let inside = match focus_at > 1_500.0 {
                true => 1_500.0 + 6.0 * 3.4,
                false => 1_500.0 - 6.0 * 3.4,
            };
            let mut probe = Synthetic::new(1_500.0, inside, 5);
            probe.width = 3.4;
            let focus = search(&mut probe, &tetera(3.4, mode), TRAVEL).unwrap();
            let z = focus.z_um.unwrap();
            assert!((z - inside).abs() < 3.4 / 4.0, "{mode:?}, {end}: {focus:?}");
        }
    }
}

#[test]
fn bad_settings_and_a_range_beyond_the_travel_are_refused_before_a_move() {
    let base = tetera(2.0, Mode::Looping);
    for bad in [
        AutofocusSettings {
            range_um: 0.0,
            ..base.clone()
        },
        AutofocusSettings {
            step_um: 0.0,
            ..base.clone()
        },
        AutofocusSettings {
            fine_step_um: 9.0,
            ..base.clone()
        },
        AutofocusSettings {
            take_up_um: -1.0,
            ..base.clone()
        },
    ] {
        let mut probe = Synthetic::new(1_000.0, 1_000.0, 1);
        let e = search(&mut probe, &bad, TRAVEL).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{bad:?}");
        assert!(probe.moves.is_empty());
    }
    // ±8 d of 3 µm by steps, and the take-up below: 1,000 − 24 − 10 = 966, and 1,024; a
    // sweep a step past the top, 1,027.
    for mode in [Mode::Looping, Mode::Fast] {
        let top = match mode {
            Mode::Looping => 1_024.0,
            Mode::Fast => 1_027.0,
        };
        for (limits, fits) in [
            ((966.0, top), true),
            ((966.1, top), false),
            ((966.0, top - 0.1), false),
        ] {
            let mut probe = Synthetic::new(1_000.0, 1_000.0, 1);
            probe.width = 3.0;
            let r = search(&mut probe, &tetera(3.0, mode), limits);
            assert_eq!(r.is_ok(), fits, "{mode:?}, {limits:?}: {r:?}");
            assert_eq!(probe.moves.is_empty(), !fits);
            if let Err(e) = r {
                assert!(e.message().contains("beyond the stage's z travel"), "{e}");
            }
        }
    }
}

#[test]
fn the_step_says_where_the_search_is_and_its_error_stops_it() {
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = 3.0;
    search(&mut probe, &tetera(3.0, Mode::Looping), TRAVEL).unwrap();
    let seen = &probe.steps;
    assert_eq!(seen.len(), 17 + 9 + 1);
    assert_eq!(seen[0].0, 0.0);
    assert!(seen.windows(2).all(|w| w[1].0 >= w[0].0));
    assert!((seen[17].0 - 17.0 / 26.0).abs() < 1e-12, "{:?}", seen[17]);
    assert_eq!(seen[26].0, 1.0);
    assert!(
        seen[0].1.starts_with("Coarse steps: 1 of 17"),
        "{}",
        seen[0].1
    );
    assert!(
        seen[17].1.starts_with("Fine steps: 1 of 9"),
        "{}",
        seen[17].1
    );
    assert!(seen[26].1.starts_with("To the focus"), "{}", seen[26].1);
    // A fast one: the coarse sweep, the fine, the focus.
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = 3.0;
    search(&mut probe, &tetera(3.0, Mode::Fast), TRAVEL).unwrap();
    let said: Vec<&str> = probe.steps.iter().map(|s| s.1.as_str()).collect();
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[0].starts_with("Sweeping up") && said[1].starts_with("Sweeping finely"));
    // Stopped at the fifth position: no more moves.
    let mut probe = Synthetic::new(1_000.0, 1_004.0, 2);
    probe.fail_at = Some(5);
    let e = search(&mut probe, &tetera(2.0, Mode::Looping), TRAVEL).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Cancelled);
    assert_eq!(probe.measured_rising.len(), 4);
    // Stopped before the fine sweep: no fine sweep.
    let mut probe = Synthetic::new(1_000.0, 1_004.0, 2);
    probe.fail_at = Some(2);
    let e = search(&mut probe, &tetera(2.0, Mode::Fast), TRAVEL).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Cancelled);
    assert_eq!(probe.speeds.len(), 1);
}

#[test]
fn a_sweep_moves_a_step_for_each_frame_as_frames_come() {
    // Frames every 1/5 s, where the camera's frame time is 1/15 s: two of every three lost.
    let d = 3.0;
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = d;
    probe.pace = Some(std::time::Duration::from_secs(1) / 5);
    let focus = search(&mut probe, &tetera(d, Mode::Fast), TRAVEL).unwrap();
    assert_eq!(focus.mode, Mode::Fast);
    assert!((focus.z_um.unwrap() - 1_006.0).abs() < 0.75, "{focus:?}");
    // A third as fast as at the camera's frame time, each pass.
    let speeds = &probe.speeds;
    assert!((speeds[0] / (d * 5.0) - 1.0).abs() < 1e-7, "{speeds:?}");
    assert!(
        (speeds[1] / (d / 2.0 * 5.0) - 1.0).abs() < 1e-7,
        "{speeds:?}"
    );
    // So a frame a step still: 16 through the range's 16 steps.
    let coarse: Vec<f64> = focus.of(Pass::Coarse).iter().map(|s| s.0).collect();
    assert!(
        coarse.windows(2).all(|w| (w[1] - w[0] - d).abs() < 1e-6),
        "{coarse:?}"
    );
    assert_eq!(coarse.len(), 16, "{coarse:?}");
}

/// The synthetic camera's frame time, 1/15 s.
fn frame() -> Duration {
    Duration::from_secs(1) / 15
}

/// Each sweep's pass, the frames it planned and those it saw.
fn seen(focus: &Focus) -> Vec<(Pass, usize, usize)> {
    (focus.sweeps.iter())
        .map(|s| (s.pass, s.planned, s.seen))
        .collect()
}

#[test]
fn a_sweep_sees_its_frames_a_step_apart_where_measuring_each_outlasts_a_frame() {
    // Each frame measured for three frame times before the next is looked for, the newest by
    // then: the sweep takes every third frame, and its pace, timed taking them so, slows the
    // stage to match, as frames lost at the camera do.
    let d = 3.0;
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = d;
    probe.measure = frame() * 3;
    let focus = search(&mut probe, &tetera(d, Mode::Fast), TRAVEL).unwrap();
    assert!((focus.z_um.unwrap() - 1_006.0).abs() < 0.75, "{focus:?}");
    // One sweep a pass, a third as fast as at the camera's frame time, seeing every frame it
    // planned: 16 through the range's 16 steps, 8 through the fine pass's.
    assert_eq!(seen(&focus), [(Pass::Coarse, 16, 16), (Pass::Fine, 8, 8)]);
    let speeds = &probe.speeds;
    assert!((speeds[0] / (d * 5.0) - 1.0).abs() < 1e-7, "{speeds:?}");
    let coarse: Vec<f64> = focus.of(Pass::Coarse).iter().map(|s| s.0).collect();
    assert!(
        coarse.windows(2).all(|w| (w[1] - w[0] - d).abs() < 1e-6),
        "{coarse:?}"
    );
    // Measured for two and a half frame times, the frames taken come two and three apart by
    // turns, and the pace, the middle of three, is two: most of the frames planned still.
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = d;
    probe.measure = frame() * 5 / 2;
    let focus = search(&mut probe, &tetera(d, Mode::Fast), TRAVEL).unwrap();
    assert!((focus.z_um.unwrap() - 1_006.0).abs() < 0.75, "{focus:?}");
    let sweeps = seen(&focus);
    assert_eq!(sweeps.len(), 2, "one sweep a pass: {sweeps:?}");
    assert!(sweeps[0].2 >= 12, "{sweeps:?}");
}

#[test]
fn a_sweep_that_sees_too_few_frames_is_swept_again_paced_by_what_it_saw() {
    // After the pace is timed, each frame is measured for five frame times through two
    // sweeps, as when other work takes the processor then: the first sweep takes a fifth of
    // its frames, too few to judge, and the next, four times slower, as many as it needs.
    let d = 3.0;
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = d;
    probe.slowed = vec![frame() * 5, frame() * 5];
    let focus = search(&mut probe, &tetera(d, Mode::Fast), TRAVEL).unwrap();
    assert!((focus.z_um.unwrap() - 1_006.0).abs() < d / 4.0, "{focus:?}");
    let sweeps = seen(&focus);
    assert_eq!(sweeps.len(), 3, "{sweeps:?}");
    assert_eq!(sweeps[0].0, Pass::Coarse);
    assert!(too_few(sweeps[0].2, 16), "{sweeps:?}");
    // Paced by what it saw: 16 planned over 3 or 4 seen, at most four times slower.
    let slower = focus.sweeps[1].pace_s / focus.sweeps[0].pace_s;
    let expected = (16.0 / sweeps[0].2 as f64).clamp(2.0, SLOWER);
    assert!((slower - expected).abs() < 1e-9, "{slower} {sweeps:?}");
    assert_eq!(sweeps[1].0, Pass::Coarse);
    assert!(!too_few(sweeps[1].2, 16), "{sweeps:?}");
    // The pass's samples are its last sweep's. The fine pass begins at the pace timed before
    // the search, and sees its frames as they come at it again.
    assert_eq!(focus.of(Pass::Coarse).len(), sweeps[1].2);
    assert_eq!(sweeps[2], (Pass::Fine, 8, 8), "{sweeps:?}");
    assert!((focus.sweeps[2].pace_s - focus.sweeps[0].pace_s).abs() < 1e-12);
    // The stage kept to each speed asked, each sweep taking as long as it planned: none
    // stepped.
    assert!(
        (focus.sweeps.iter()).all(|s| (s.took_s - s.planned_s).abs() < 1e-9),
        "{:?}",
        focus.sweeps
    );
    assert!(focus.stepped.is_empty());
    // Each sweep from below, and the sweep again said.
    let again: Vec<&str> = (probe.steps.iter())
        .map(|(_, said)| said.as_str())
        .filter(|said| said.contains("sweeping again"))
        .collect();
    assert_eq!(again.len(), 1, "{:?}", probe.steps);
    assert!(
        again[0].starts_with(&format!("{} of 16 frames came", sweeps[0].2)),
        "{again:?}"
    );
    let up = probe.moves.iter().filter(|(from, to)| to > from).count();
    let down = probe.moves.iter().filter(|(from, to)| to < from).count();
    // Down by the take-up and up before each of the three sweeps, and the focus.
    assert_eq!((up, down), (7, 4), "{:?}", probe.moves);
}

#[test]
fn a_slowing_that_lasts_sweeps_the_fine_pass_again_too() {
    // Each frame measured for five frame times from after the pace is timed to the end: the
    // fine pass, begun at the pace timed before the search, is swept again as the coarse was.
    let d = 3.0;
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = d;
    probe.slowed = vec![frame() * 5; 4];
    let focus = search(&mut probe, &tetera(d, Mode::Fast), TRAVEL).unwrap();
    assert!((focus.z_um.unwrap() - 1_006.0).abs() < d / 4.0, "{focus:?}");
    let sweeps = seen(&focus);
    let passes: Vec<Pass> = sweeps.iter().map(|s| s.0).collect();
    assert_eq!(
        passes,
        [Pass::Coarse, Pass::Coarse, Pass::Fine, Pass::Fine],
        "{sweeps:?}"
    );
    assert!(too_few(sweeps[2].2, sweeps[2].1), "{sweeps:?}");
    assert!(!too_few(sweeps[3].2, sweeps[3].1), "{sweeps:?}");
    let paces: Vec<f64> = focus.sweeps.iter().map(|s| s.pace_s).collect();
    assert!((paces[2] - paces[0]).abs() < 1e-12, "{paces:?}");
    assert!(paces[3] / paces[2] >= 2.0, "{paces:?}");
    assert_eq!(focus.of(Pass::Fine).len(), sweeps[3].2);
}

#[test]
fn a_pass_that_keeps_seeing_too_few_frames_finds_no_focus_and_says_why() {
    // Each sweep's frames measured four times as slowly as the last's, six frame times first:
    // each sweep again, paced by what the last saw, still sees too few.
    let d = 3.0;
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = d;
    probe.slowed = vec![frame() * 6, frame() * 24, frame() * 96];
    let focus = search(&mut probe, &tetera(d, Mode::Fast), TRAVEL).unwrap();
    assert_eq!(focus.z_um, None, "{focus:?}");
    let sweeps = seen(&focus);
    assert_eq!(sweeps.len(), SWEEPS, "{sweeps:?}");
    assert!(
        sweeps
            .iter()
            .all(|&(pass, planned, seen)| pass == Pass::Coarse && too_few(seen, planned)),
        "{sweeps:?}"
    );
    let why = focus.why_not.clone().unwrap();
    let last = sweeps[SWEEPS - 1].2;
    assert!(
        why.starts_with(&format!(
            "too few frames came as the stage swept through the range: {last} of the 16"
        )) && why.contains("the last of 3 sweeps"),
        "{why}"
    );
    assert_eq!(focus.found().unwrap_err().kind(), ErrorKind::NotFound);
    // Back at the start, from below, and no fine pass.
    assert_eq!(probe.z().unwrap(), 1_000.0);
    assert!(
        probe.moves.last().is_some_and(|(from, to)| to > from),
        "from below"
    );
    assert!(focus.of(Pass::Fine).is_empty());
    assert!(focus.stepped.is_empty(), "the stage kept to each speed");
    // Each slower than the last, at most four times.
    let paces: Vec<f64> = focus.sweeps.iter().map(|s| s.pace_s).collect();
    assert!(
        paces
            .windows(2)
            .all(|w| w[1] / w[0] >= 2.0 && w[1] / w[0] <= SLOWER + 1e-9),
        "{paces:?}"
    );
}

#[test]
fn a_cancel_as_a_pass_sweeps_again_ends_the_search_without_another_sweep() {
    // Too few frames seen, and cancelled as the pass says it sweeps again.
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = 3.0;
    probe.slowed = vec![frame() * 5];
    probe.fail_at = Some(2);
    let e = search(&mut probe, &tetera(3.0, Mode::Fast), TRAVEL).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Cancelled);
    assert!(
        probe.steps[1].1.contains("sweeping again"),
        "{:?}",
        probe.steps
    );
    assert_eq!(probe.speeds.len(), 1, "one sweep, and not another");
}

#[test]
fn faster_is_in_under_two_thirds_of_the_time_planned() {
    assert!(faster(1.0, 1.51) && !faster(1.0, 1.5));
    // A stage that keeps to the speed asked takes the time planned, or longer.
    assert!(!faster(2.0, 2.0) && !faster(3.0, 2.0));
}

/// The search on its defaults, at the synthetic camera's 15 frames a second, on a stage that
/// sweeps no slower than `slowest` µm/s, about a focus 5 µm wide at 1,006 µm, from 1,000 µm.
fn unslowed(slowest: f64) -> (Focus, Synthetic) {
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = 5.0;
    probe.slowest = slowest;
    let focus = search(&mut probe, &AutofocusSettings::default(), TRAVEL).unwrap();
    (focus, probe)
}

/// What `probe`'s steps said, and how far each said the search had got, from the one that
/// says it steps instead on.
fn stepping_from(probe: &Synthetic, n: usize) -> Vec<(f64, &str)> {
    let said: Vec<(f64, &str)> = (probe.steps.iter())
        .map(|(done, s)| (*done, s.as_str()))
        .collect();
    let instead: Vec<usize> = (said.iter().enumerate())
        .filter(|(_, (_, s))| s.ends_with(": stepping instead"))
        .map(|(i, _)| i)
        .collect();
    said[instead[n]..].to_vec()
}

#[test]
fn a_fine_pass_whose_stage_sweeps_faster_than_asked_steps_instead() {
    // A stage that sweeps no slower than 100 µm/s, as grblHAL's simulator goes no slower than
    // about 120. Asked for 60 µm/s through the range, as 15 frames a second ask for on the
    // defaults, it sees 18 of its 30 frames, enough. Asked for 15 about the coarse focus, it
    // sees 4 of its 24, in 0.25 s of the 1.67 s planned: the fine pass steps instead, as no
    // slower sweep would be slower.
    let (focus, probe) = unslowed(100.0);
    assert!((focus.z_um.unwrap() - 1_006.0).abs() < 0.25, "{focus:?}");
    assert_eq!(seen(&focus), [(Pass::Coarse, 30, 18), (Pass::Fine, 24, 4)]);
    assert_eq!(probe.speeds.len(), 2, "no sweep again: {:?}", probe.speeds);
    let fine = focus.sweeps[1];
    assert!(faster(fine.took_s, fine.planned_s), "{fine:?}");
    let (took, planned) = (fine.took_s, fine.planned_s);
    assert!(
        (took - 0.25).abs() < 1e-6 && (planned - 25.0 / 15.0).abs() < 1e-6,
        "{fine:?}"
    );
    assert_eq!(focus.stepped, [Pass::Fine]);
    // Its samples are its steps', 25 a micrometre apart about the coarse focus, each still.
    let steps = focus.of(Pass::Fine);
    assert_eq!(steps.len(), 25, "{steps:?}");
    assert!(
        steps
            .windows(2)
            .all(|w| (w[1].0 - w[0].0 - 1.0).abs() < 1e-9),
        "{steps:?}"
    );
    assert_eq!(focus.of(Pass::Coarse).len(), 18, "the coarse sweep's");
    // Said, then each step, the progress rising through the fine pass's share.
    let said = stepping_from(&probe, 0);
    assert_eq!(
        said[0],
        (
            COARSE_SHARE,
            "4 of 24 frames came, the stage taking 0.25 s where asked to take 1.67 s: stepping \
             instead"
        )
    );
    assert!(said[1].1.starts_with("Fine steps: 1 of 25 at"), "{said:?}");
    assert!(
        said[25].1.starts_with("Fine steps: 25 of 25 at"),
        "{said:?}"
    );
    let progress: Vec<f64> = said[1..=25].iter().map(|s| s.0).collect();
    let expected = |i: usize| COARSE_SHARE + FINE_SHARE * i as f64 / 25.0;
    assert!(
        (progress.iter().enumerate()).all(|(i, &p)| (p - expected(i)).abs() < 1e-12),
        "{progress:?}"
    );
}

#[test]
fn both_passes_step_where_the_stage_sweeps_too_fast_for_either() {
    // No slower than 240 µm/s: the coarse sweep sees 8 of its 30 frames in a quarter of the
    // time it planned, and steps, a still frame every 4 µm through the range; the fine pass
    // then steps too.
    let (focus, probe) = unslowed(240.0);
    assert!((focus.z_um.unwrap() - 1_006.0).abs() < 0.25, "{focus:?}");
    assert_eq!(seen(&focus), [(Pass::Coarse, 30, 8), (Pass::Fine, 24, 2)]);
    assert_eq!(focus.stepped, [Pass::Coarse, Pass::Fine]);
    assert!(
        (focus.sweeps.iter()).all(|s| faster(s.took_s, s.planned_s)),
        "{:?}",
        focus.sweeps
    );
    let coarse = focus.of(Pass::Coarse);
    assert_eq!(coarse.len(), 31, "{coarse:?}");
    assert_eq!((coarse[0].0, coarse[30].0), (940.0, 1_060.0));
    assert_eq!(focus.of(Pass::Fine).len(), 25);
    // The coarse steps' progress, through the coarse pass's share.
    let said = stepping_from(&probe, 0);
    assert!(said[0].1.starts_with("8 of 30 frames came"), "{said:?}");
    assert_eq!(said[0].0, 0.0);
    assert!(
        said[31].1.starts_with("Coarse steps: 31 of 31 at"),
        "{said:?}"
    );
    assert!(
        (said[31].0 - COARSE_SHARE * 30.0 / 31.0).abs() < 1e-12,
        "{said:?}"
    );
    assert!(
        stepping_from(&probe, 1)[0]
            .1
            .starts_with("2 of 24 frames came")
    );
}

#[test]
fn a_focus_written_before_its_sweeps_were_still_reads() {
    // As a search wrote it before P4.10, without its sweeps and the passes it stepped: read
    // with none.
    let before = serde_json::json!({
        "z_um": 1_006.0, "why_not": null, "start_um": 1_000.0, "mode": "fast", "rise": 3.1,
        "curve": [{"z_um": 1_004.0, "sharpness": 2.0, "pass": "coarse"}],
    });
    let focus: Focus = serde_json::from_value(before).unwrap();
    assert!(
        focus.sweeps.is_empty() && focus.stepped.is_empty(),
        "{focus:?}"
    );
    assert_eq!((focus.z_um, focus.curve.len()), (Some(1_006.0), 1));
    // One written with them reads as it was.
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = 3.0;
    probe.slowest = 60.0;
    let found = search(&mut probe, &tetera(3.0, Mode::Fast), TRAVEL).unwrap();
    assert_eq!(found.sweeps.len(), 2, "{:?}", found.sweeps);
    assert_eq!(found.stepped, [Pass::Fine]);
    let read: Focus = serde_json::from_value(serde_json::to_value(&found).unwrap()).unwrap();
    assert_eq!(read, found);
}

#[test]
fn too_few_is_under_half_the_frames_planned_or_under_three() {
    assert!(too_few(14, 30) && !too_few(15, 30));
    assert!(too_few(11, 24) && !too_few(12, 24));
    // Three at least, of a pass that plans as many.
    assert!(too_few(2, 4) && !too_few(3, 4));
    assert!(too_few(2, 5) && !too_few(3, 5));
    // All, of one that plans fewer.
    assert!(too_few(1, 2) && !too_few(2, 2));
    assert!(too_few(0, 1) && !too_few(1, 1));
}

#[test]
fn a_fast_search_steps_where_the_camera_doesnt_stream() {
    let mut probe = Synthetic::new(1_000.0, 1_006.0, 2);
    probe.width = 3.0;
    probe.frame_time = None;
    let focus = search(&mut probe, &tetera(3.0, Mode::Fast), TRAVEL).unwrap();
    assert_eq!(focus.mode, Mode::Looping);
    assert!((focus.z_um.unwrap() - 1_006.0).abs() < 0.75);
    assert!(probe.speeds.is_empty(), "no sweep");
    assert_eq!(focus.of(Pass::Coarse).len(), 17);
}

#[test]
fn the_synthetic_stage_has_backlash_and_steps_and_its_noise_is_normal() {
    let mut p = Synthetic::new(10.0, 0.0, 9);
    p.backlash = 2.0;
    p.resolution = 0.5;
    p.move_to(13.2).unwrap();
    assert_eq!(
        (p.z().unwrap(), p.carriage()),
        (13.0, 11.0),
        "up: the carriage 2 µm behind"
    );
    p.move_to(12.4).unwrap();
    assert_eq!(
        (p.z().unwrap(), p.carriage()),
        (12.5, 11.0),
        "down, within the play: still"
    );
    p.move_to(10.0).unwrap();
    assert_eq!(p.carriage(), 10.0, "down past it: pushed");
    p.move_to(10.0).unwrap();
    assert_eq!(p.moves.len(), 4);
    let _ = p.measure().unwrap();
    // Up, then nowhere: still risen.
    p.move_to(11.0).unwrap();
    p.move_to(11.0).unwrap();
    let _ = p.measure().unwrap();
    assert_eq!(
        p.measured_rising,
        [false, true],
        "nowhere keeps the last direction"
    );
    assert_eq!(p.carriage(), 10.0, "within the play");
    // A sweep: a frame each frame time, half a frame time in, the carriage behind the screw,
    // taking its travel at its speed.
    let Swept { samples, took } = p.sweep(13.0, 15.0).unwrap();
    assert_eq!(samples.len(), 2, "{samples:?}");
    assert!((samples[0].0 - 11.5).abs() < 1e-6 && (samples[1].0 - 12.5).abs() < 1e-6);
    assert!((took.as_secs_f64() - 2.0 / 15.0).abs() < 1e-9, "{took:?}");
    assert_eq!((p.z().unwrap(), p.carriage()), (13.0, 11.0));
    assert!(p.sweep(12.0, 15.0).is_err(), "a sweep goes up");
    // No slower than its slowest, where it has one: asked for 15 µm/s, at 30, in half the
    // time, and one frame where there would have been two.
    p.slowest = 30.0;
    let Swept { samples, took } = p.sweep(15.0, 15.0).unwrap();
    assert_eq!(samples.len(), 1, "{samples:?}");
    assert!((samples[0].0 - 14.0).abs() < 1e-6, "{samples:?}");
    assert!((took.as_secs_f64() - 2.0 / 30.0).abs() < 1e-9, "{took:?}");
    assert_eq!(p.speeds.last(), Some(&15.0), "the speed as asked");
    // The sharpness: (1 + 3 · shape) at the carriage, 2 µm wide.
    let mut p = Synthetic::new(1.0, 0.0, 9);
    assert!((p.measure().unwrap() - (1.0 + 3.0 * (-0.125f64).exp())).abs() < 1e-12);
    p.shape = Shape::Lorentzian;
    assert!((p.measure().unwrap() - (1.0 + 3.0 / 1.25)).abs() < 1e-12);
    p.shape = Shape::Flat;
    assert_eq!(p.measure().unwrap(), 1.0);
    assert_eq!(p.measured_rising, [false, false, false]);
    // SplitMix64: its first output from a seed of 0 is 0xE220A8397B1DCDAF; the noise is Box
    // and Muller's from the two that follow it.
    let mut q = Synthetic::new(0.0, 0.0, 0);
    let first = (0xE220_A839_7B1D_CDAFu64 >> 11) as f64 / (1u64 << 53) as f64;
    assert_eq!(q.uniform(), first);
    let mut r = q.clone();
    let (u, v) = (r.uniform(), r.uniform());
    q.noise = 1.0;
    q.shape = Shape::Flat;
    let n = (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos();
    assert!((q.measure().unwrap() - (1.0 + n)).abs() < 1e-12);
    // Its noise: mean 0, standard deviation 1, from numbers in [0, 1).
    p.noise = 1.0;
    let n = 20_000;
    let draws: Vec<f64> = (0..n).map(|_| p.measure().unwrap() - 1.0).collect();
    let mean = draws.iter().sum::<f64>() / n as f64;
    let sd = (draws.iter().map(|d| (d - mean).powi(2)).sum::<f64>() / n as f64).sqrt();
    assert!(mean.abs() < 0.03 && (sd - 1.0).abs() < 0.03, "{mean} {sd}");
    let u: Vec<f64> = (0..n).map(|_| p.uniform()).collect();
    assert!(u.iter().all(|&x| (0.0..1.0).contains(&x)));
    let below = u.iter().filter(|&&x| x < 0.25).count() as f64 / n as f64;
    assert!((below - 0.25).abs() < 0.02, "{below}");
}
