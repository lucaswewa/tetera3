//! A smart stack's judging (microscope's P36): whether the latest planes of a stack, its
//! window, have found focus by their sharpness, and which planes to keep. The rules are The
//! behaviour's, in P3.03's notes, with microscope's two from its tests: a window that rises
//! by less than [`MIN_RISE`] is noise, and a parabola need only curve down.

use crate::curve::{MIN_RISE, parabola};
use std::ops::Range;

/// The fewest planes a window judges.
pub const MIN_WINDOW: u32 = 3;

/// The most planes a window judges.
pub const MAX_WINDOW: u32 = 9;

/// How many planes in from either end of the window the peak must be.
const EDGE: usize = 2;

/// How a window of planes was judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The plane at this index of the window is in focus.
    Focused(usize),
    /// The peak is above: take another plane, higher up.
    Continue,
    /// The peak is below: start again.
    Restart,
}

/// A smart stack's counts, odd and consistent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    /// How many planes a window judges.
    pub window: usize,
    /// How many planes are kept.
    pub keep: usize,
}

impl Counts {
    /// `window` within 3 to 9, and `keep` at least 1 and no more than `window`, each raised by
    /// one if it's even.
    pub fn new(window: u32, keep: u32) -> Counts {
        let odd = |n: u32| n + u32::from(n.is_multiple_of(2));
        let window = odd(window.clamp(MIN_WINDOW, MAX_WINDOW));
        Counts {
            window: window as usize,
            keep: odd(keep.max(1)).min(window) as usize,
        }
    }

    /// How many planes are kept either side of the one in focus.
    pub fn each_side(self) -> usize {
        (self.keep - 1) / 2
    }

    /// Which of a stack's `len` planes to keep, the one in focus at `focus`: as many as there
    /// are, centred on it.
    pub fn to_keep(self, focus: usize, len: usize) -> Range<usize> {
        let side = self.each_side();
        focus.saturating_sub(side)..(focus + side + 1).min(len)
    }
}

/// The index of the sharpest plane, the lowest of any tied; 0 if none.
pub fn sharpest(sharpness: &[f64]) -> usize {
    (0..sharpness.len())
        .max_by(|&a, &b| sharpness[a].total_cmp(&sharpness[b]).then(b.cmp(&a)))
        .unwrap_or(0)
}

/// Judges a window's sharpness, its lowest plane first.
pub fn judge(sharpness: &[f64]) -> Verdict {
    let (n, sharpest) = (sharpness.len(), sharpest(sharpness));
    if n < 2 {
        return Verdict::Focused(0);
    }
    let least = sharpness.iter().copied().fold(f64::INFINITY, f64::min);
    if sharpness[sharpest] < least * (1.0 + MIN_RISE) {
        return Verdict::Continue;
    }
    if n == 3 {
        return match sharpest {
            1 => Verdict::Focused(1),
            0 => Verdict::Restart,
            _ => Verdict::Continue,
        };
    }
    if sharpness.windows(2).all(|pair| pair[0] <= pair[1]) {
        return Verdict::Continue;
    }
    if sharpness.windows(2).all(|pair| pair[0] >= pair[1]) {
        return Verdict::Restart;
    }
    let Some(peak) = peak(sharpness) else {
        return Verdict::Continue;
    };
    if peak < EDGE as f64 - 0.5 || sharpest < EDGE {
        return Verdict::Restart;
    }
    if peak > (n - EDGE) as f64 - 0.5 || sharpest >= n - EDGE {
        return Verdict::Continue;
    }
    if turning_points(sharpness) > 1 {
        return Verdict::Continue;
    }
    Verdict::Focused(sharpest)
}

/// Where a parabola fitted to the sharpness peaks, by index, if it curves downwards.
fn peak(y: &[f64]) -> Option<f64> {
    let [_, b, c] = parabola(y.iter().enumerate().map(|(i, &v)| (i as f64, v)))?;
    (c < 0.0).then(|| -b / (2.0 * c))
}

/// How often the sharpness turns, counting only steps more than half the mean step, so that
/// noise doesn't count.
fn turning_points(y: &[f64]) -> usize {
    let steps: Vec<f64> = y.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let mean = steps.iter().map(|d| d.abs()).sum::<f64>() / steps.len().max(1) as f64;
    if mean == 0.0 {
        return 0;
    }
    let prominent: Vec<f64> = (steps.into_iter())
        .filter(|d| d.abs() / mean > 0.5)
        .collect();
    (prominent.windows(2))
        .filter(|pair| pair[0] * pair[1] < 0.0)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// microscope's simulator's sharpness, its preview frames' JPEG sizes, every 50 steps from
    /// 500 below focus to 500 above, on a dense sample of blobs.
    const DENSE: [f64; 21] = [
        5750.0, 5738.0, 5724.0, 5749.0, 6291.0, 7279.0, 8691.0, 10230.0, 11892.0, 14051.0, 20394.0,
        14074.0, 11914.0, 10246.0, 8682.0, 7288.0, 6298.0, 5726.0, 5724.0, 5726.0, 5763.0,
    ];

    /// The same, from 700 below focus to 400 above, on its default sample.
    const DEFAULT: [f64; 23] = [
        4556.0, 4552.0, 4567.0, 4541.0, 4545.0, 4565.0, 4552.0, 4557.0, 4810.0, 5220.0, 5699.0,
        6201.0, 6471.0, 6604.0, 7699.0, 6616.0, 6468.0, 6187.0, 5710.0, 5228.0, 4809.0, 4553.0,
        4546.0,
    ];

    #[test]
    fn a_parabola_peaks_where_it_should_and_a_valley_has_no_peak() {
        let y: Vec<f64> = (0..9).map(|i| 100.0 - (i as f64 - 4.3).powi(2)).collect();
        assert!((peak(&y).expect("a peak") - 4.3).abs() < 1e-6);
        let valley: Vec<f64> = (0..9).map(|i| (i as f64 - 4.0).powi(2)).collect();
        assert_eq!(peak(&valley), None);
    }

    #[test]
    fn only_prominent_turns_count() {
        assert_eq!(turning_points(&[1.0, 2.0, 3.0, 2.0, 1.0]), 1);
        assert_eq!(turning_points(&[1.0, 3.0, 1.0, 3.0, 1.0]), 3);
        // A tiny wobble on the way up doesn't count.
        assert_eq!(turning_points(&[1.0, 2.0, 1.99, 3.0, 4.0, 3.0]), 1);
        assert_eq!(turning_points(&[2.0, 2.0, 2.0]), 0);
    }

    #[test]
    fn counts_are_odd_and_no_more_are_kept_than_judged() {
        let counts = |window, keep| {
            let Counts { window, keep } = Counts::new(window, keep);
            (window, keep)
        };
        assert_eq!(counts(9, 1), (9, 1));
        assert_eq!(counts(8, 4), (9, 5));
        assert_eq!(counts(5, 7), (5, 5));
        assert_eq!(counts(6, 9), (7, 7));
        // Within 3 to 9 judged, and at least 1 kept.
        assert_eq!(counts(1, 0), (3, 1));
        assert_eq!(counts(12, 12), (9, 9));
    }

    #[test]
    fn the_planes_kept_are_centred_on_the_one_in_focus() {
        let five = Counts::new(9, 5);
        assert_eq!(five.each_side(), 2);
        assert_eq!(five.to_keep(6, 13), 4..9);
        // Fewer, where the stack is too short.
        assert_eq!(five.to_keep(1, 13), 0..4);
        assert_eq!(five.to_keep(11, 13), 9..13);
        assert_eq!(Counts::new(9, 1).to_keep(3, 9), 3..4);
    }

    #[test]
    fn three_planes_succeed_only_with_the_middle_sharpest() {
        assert_eq!(judge(&[1.0, 3.0, 2.0]), Verdict::Focused(1));
        assert_eq!(judge(&[3.0, 2.0, 1.0]), Verdict::Restart);
        assert_eq!(judge(&[1.0, 2.0, 3.0]), Verdict::Continue);
        // A tie goes to the lower plane.
        assert_eq!(judge(&[3.0, 3.0, 1.0]), Verdict::Restart);
        // One plane is its own focus.
        assert_eq!(judge(&[2.0]), Verdict::Focused(0));
    }

    #[test]
    fn a_window_climbing_or_falling_throughout_has_its_peak_beyond_it() {
        assert_eq!(judge(&[1.0, 2.0, 2.0, 4.0, 5.0]), Verdict::Continue);
        assert_eq!(judge(&[5.0, 4.0, 4.0, 2.0, 1.0]), Verdict::Restart);
        // Falling ever more slowly, so no parabola peaks.
        assert_eq!(judge(&[9.0, 5.0, 3.0, 2.0, 1.5]), Verdict::Restart);
        // Levelling off isn't a peak either: it may rise again above.
        let level = [0.0, 5.0, 8.0, 9.5, 10.0, 10.0, 10.0, 10.0, 10.0];
        assert_eq!(judge(&level), Verdict::Continue);
    }

    #[test]
    fn a_peak_must_rise_enough_and_be_away_from_the_edges() {
        let dome = |centre: f64| -> Vec<f64> {
            (0..9)
                .map(|i| 100.0 - (i as f64 - centre).powi(2))
                .collect()
        };
        assert_eq!(judge(&dome(4.0)), Verdict::Focused(4));
        assert_eq!(judge(&dome(2.2)), Verdict::Focused(2));
        assert_eq!(judge(&dome(6.2)), Verdict::Focused(6));
        // Rising by less than 3 % is noise.
        let faint: Vec<f64> = dome(4.0).iter().map(|y| y + 1000.0).collect();
        assert_eq!(judge(&faint), Verdict::Continue);
        // In the first two places, or the last two.
        assert_eq!(judge(&dome(1.2)), Verdict::Restart);
        assert_eq!(judge(&dome(6.8)), Verdict::Continue);
        // The fit peaks inside, but the sharpest plane is at an edge.
        let mut late = dome(5.0);
        late[7] = 100.5;
        assert_eq!(judge(&late), Verdict::Continue);
        let mut early = dome(3.0);
        early[1] = 100.5;
        assert_eq!(judge(&early), Verdict::Restart);
        // A valley isn't a peak.
        let valley: Vec<f64> = (0..9).map(|i| (i as f64 - 4.0).powi(2)).collect();
        assert_eq!(judge(&valley), Verdict::Continue);
    }

    #[test]
    fn two_peaks_are_no_focus_but_noise_is_ignored() {
        let twin = [1.0, 5.0, 3.0, 6.0, 9.0, 6.0, 3.0, 5.0, 1.0];
        assert_eq!(judge(&twin), Verdict::Continue);
        let wobble = [1.0, 4.0, 6.0, 8.0, 9.0, 8.02, 8.0, 6.0, 4.0];
        assert_eq!(judge(&wobble), Verdict::Focused(4));
    }

    #[test]
    fn climbing_measured_curves_from_far_below_succeeds_first_at_focus() {
        for (curve, focus) in [(&DENSE[..], 10), (&DEFAULT[..], 14)] {
            for window in [3, 5, 7, 9] {
                let found = (0..=curve.len() - window).find_map(|start| {
                    match judge(&curve[start..start + window]) {
                        Verdict::Focused(i) => Some(start + i),
                        Verdict::Continue => None,
                        Verdict::Restart => panic!("{window} planes restarted at {start}"),
                    }
                });
                assert_eq!(found, Some(focus), "{window} planes");
            }
        }
    }

    #[test]
    fn noise_far_from_focus_is_no_peak() {
        // Frames far from focus on microscope's default sample, at one z. Some windows have
        // the middle plane sharpest, under a parabola curving down.
        let noise = [
            4869.0, 4887.0, 4890.0, 4900.0, 4864.0, 4886.0, 4879.0, 4896.0, 4872.0, 4892.0, 4895.0,
            4880.0, 4867.0, 4903.0, 4891.0, 4880.0,
        ];
        for window in [3, 5, 7, 9] {
            for planes in noise.windows(window) {
                assert_eq!(judge(planes), Verdict::Continue, "{planes:?}");
            }
        }
    }
}
