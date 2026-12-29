//! A smart stack's climb (microscope's P36 and P54): planes taken a step apart, upwards, each
//! still, the latest window of them judged ([`judge`]) until one is in focus, then enough
//! above it to keep those either side. When the peak is below the window, or out of reach,
//! the attempt fails: the stage goes back to where the attempt began, autofocus runs there,
//! and the next attempt starts below the focus it found, three attempts in all.
//!
//! **The plane in focus** is the one nearest the peak of the stack's curve, the vertex of a
//! parabola through its top's logarithm ([`vertex`]), as autofocus's fine pass finds its
//! focus: within half a step of it.

use crate::curve::vertex;
use crate::judge::{Counts, Verdict, judge, sharpest};
use crate::search::{Probe, approach};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use tetera_ext_api::core::{Error, Result};

/// How many steps below the window's middle an attempt starts.
pub const START_BELOW: usize = 5;

/// How many planes beyond a window an attempt takes before it gives up.
pub const MAX_EXTRA: usize = 15;

/// How many attempts a smart stack makes.
pub const ATTEMPTS: u32 = 3;

/// A plane taken: where, how sharp, and its frame.
#[derive(Debug, Clone)]
pub struct Shot<F> {
    /// The stage's z, µm.
    pub z_um: f64,
    /// Its sharpness.
    pub sharpness: f64,
    /// Its frame.
    pub frame: F,
}

/// How an attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    /// A plane was in focus.
    Focused,
    /// The peak was below the window: start again.
    Below,
    /// It took as many planes as it may without finding the peak.
    OutOfReach,
}

/// A plane as an attempt's record keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Tried {
    /// The stage's z, µm.
    pub z_um: f64,
    /// Its sharpness.
    pub sharpness: f64,
}

/// What an attempt did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Attempt {
    /// Its first plane's z, µm.
    pub from_um: f64,
    /// Each plane it took, in order.
    pub planes: Vec<Tried>,
    /// How it ended.
    pub ended: Ended,
    /// Where autofocus found the focus after it failed, µm, for the next attempt; None if it
    /// found none, or none ran.
    pub refocused_um: Option<f64>,
}

/// What a smart stack found.
#[derive(Debug, Clone)]
pub struct Smart<F> {
    /// Whether a plane was in focus.
    pub focused: bool,
    /// The peak of the last attempt's curve, µm, if it was in focus.
    pub focus_um: Option<f64>,
    /// The planes to keep, lowest first: centred on the one in focus, or on the sharpest
    /// without a focus.
    pub kept: Vec<Shot<F>>,
    /// Which of `kept` is the one in focus, or the sharpest.
    pub centre: usize,
    /// Each attempt, in order.
    pub attempts: Vec<Attempt>,
}

/// How a smart stack climbs: its planes' step, µm, how many it judges and keeps, the take-up
/// below each attempt's first plane, µm, and the stage's z travel, µm, which no attempt may
/// leave.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Climb {
    /// How many planes it judges together, and keeps.
    pub counts: Counts,
    /// The step between planes, µm.
    pub step: f64,
    /// How far below each attempt's first plane the stage goes first, µm.
    pub take_up: f64,
    /// The stage's z travel, µm.
    pub travel: (f64, f64),
}

/// A smart stack from where `probe`'s stage is, as `climb` says. `refocus` runs autofocus
/// from where the stage is, after a failed attempt: the focus it found, where it left the
/// stage, or None if it found none, which ends the stack. The stage ends at the last plane
/// taken. An attempt that would leave the travel is refused before it moves.
pub fn smart_stack<P: Probe>(
    probe: &mut P,
    climb: Climb,
    refocus: &mut dyn FnMut(&mut P) -> Result<Option<f64>>,
) -> Result<Smart<P::Frame>> {
    let Climb {
        counts, take_up, ..
    } = climb;
    let mut attempts = Vec::new();
    loop {
        let number = attempts.len() as u32 + 1;
        let (record, shots, focus) = attempt(probe, climb, number)?;
        let from = record.from_um;
        attempts.push(record);
        if let Some((centre, focus_um)) = focus {
            return Ok(finished(shots, counts, centre, Some(focus_um), attempts));
        }
        let sharpness: Vec<f64> = shots.iter().map(|s| s.sharpness).collect();
        let best = sharpest(&sharpness);
        if number == ATTEMPTS {
            return Ok(finished(shots, counts, best, None, attempts));
        }
        let said = format!("Attempt {number} found no focus: autofocus from {from:.1} µm");
        probe.step(f64::from(number) / f64::from(ATTEMPTS), &said)?;
        approach(probe, from, take_up)?;
        let refocused = refocus(probe)?;
        if let Some(last) = attempts.last_mut() {
            last.refocused_um = refocused;
        }
        if refocused.is_none() {
            return Ok(finished(shots, counts, best, None, attempts));
        }
    }
}

/// The planes kept of `shots`, about `centre`.
fn finished<F>(
    shots: VecDeque<Shot<F>>,
    counts: Counts,
    centre: usize,
    focus_um: Option<f64>,
    attempts: Vec<Attempt>,
) -> Smart<F> {
    let keep = counts.to_keep(centre, shots.len());
    let first = keep.start;
    let kept: Vec<Shot<F>> = (shots.into_iter().enumerate())
        .filter(|(i, _)| keep.contains(i))
        .map(|(_, s)| s)
        .collect();
    Smart {
        focused: focus_um.is_some(),
        focus_um,
        centre: centre - first,
        kept,
        attempts,
    }
}

/// One attempt, from below where the stage is: its record, the planes it kept, and the one
/// in focus with the curve's peak, if it found it.
#[allow(clippy::type_complexity)]
fn attempt<P: Probe>(
    probe: &mut P,
    climb: Climb,
    number: u32,
) -> Result<(Attempt, VecDeque<Shot<P::Frame>>, Option<(usize, f64)>)> {
    let Climb {
        counts,
        step,
        take_up,
        travel,
    } = climb;
    let (n, side) = (counts.window, counts.each_side());
    let here = probe.z()?;
    let below = (START_BELOW as f64 + (n - 1) as f64 / 2.0) * step;
    let from = here - below;
    let most = n + MAX_EXTRA;
    let (lowest, highest) = (from - take_up, from + (most - 1 + side) as f64 * step);
    if lowest < travel.0 || highest > travel.1 {
        return Err(Error::invalid_argument(format!(
            "a smart stack's attempt from {lowest:.1} to {highest:.1} µm, beyond the stage's z \
             travel, {:.1} to {:.1} µm",
            travel.0, travel.1
        )));
    }
    let mut record = Attempt {
        from_um: from,
        planes: Vec::new(),
        ended: Ended::OutOfReach,
        refocused_um: None,
    };
    let mut shots: VecDeque<Shot<P::Frame>> = VecDeque::new();
    let base = f64::from(number - 1) / f64::from(ATTEMPTS);
    let take = |probe: &mut P, record: &mut Attempt, k: usize| -> Result<Shot<P::Frame>> {
        let z = from + k as f64 * step;
        let said = format!("Attempt {number}: plane {} at {z:.1} µm", k + 1);
        let share = (k as f64 / most as f64).min(1.0) / f64::from(ATTEMPTS);
        probe.step(base + share, &said)?;
        match k {
            0 => approach(probe, z, take_up)?,
            _ => probe.move_to(z)?,
        }
        let z_um = probe.z()?;
        let (sharpness, frame) = probe.shoot()?;
        record.planes.push(Tried { z_um, sharpness });
        Ok(Shot {
            z_um,
            sharpness,
            frame,
        })
    };
    let mut focus = None;
    for k in 0..most {
        let shot = take(probe, &mut record, k)?;
        shots.push_back(shot);
        // Only the planes it might keep: the window, and those below it.
        if shots.len() > n + side {
            shots.pop_front();
        }
        if k + 1 < n {
            continue;
        }
        let window: Vec<f64> = (shots.range(shots.len() - n..))
            .map(|s| s.sharpness)
            .collect();
        match judge(&window) {
            Verdict::Continue => continue,
            Verdict::Restart => {
                record.ended = Ended::Below;
                break;
            }
            Verdict::Focused(i) => {
                // The plane nearest the curve's peak, which can be between planes.
                let curve: Vec<(f64, f64)> = shots.iter().map(|s| (s.z_um, s.sharpness)).collect();
                let peak = vertex(&curve);
                let nearest = (0..shots.len())
                    .min_by(|&a, &b| {
                        let off = |j: usize| (shots[j].z_um - peak).abs();
                        off(a).total_cmp(&off(b))
                    })
                    .unwrap_or(shots.len() - n + i);
                // Enough above it to keep.
                let mut k = k;
                while shots.len() - 1 - nearest < side {
                    k += 1;
                    let shot = take(probe, &mut record, k)?;
                    shots.push_back(shot);
                }
                record.ended = Ended::Focused;
                focus = Some((nearest, peak));
                break;
            }
        }
    }
    Ok((record, shots, focus))
}

#[cfg(test)]
mod tests;
