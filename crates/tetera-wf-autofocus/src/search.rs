//! Autofocus's search (ADR-0042): a coarse pass through its range, then a fine one about the
//! coarse pass's focus, every position reached from below, so that the stage's play is taken
//! up the same way each time.
//!
//! - **Fast,** the default: each pass is a sweep, the stage moving up at a steady speed while
//!   frames stream, each frame put against where the stage was as it was exposed
//!   ([`Probe::sweep`]). The coarse sweep's frames come `step_um` apart, the fine one's
//!   `fine_step_um`, the stage moving a step for each frame as they come ([`Probe::pace`]),
//!   which is slower than the camera's frame time where frames are lost. A sweep goes a frame's step past its pass's top, as the frame exposed
//!   at the top comes only after, and a frame that comes once the stage has stopped is left
//!   out; it keeps the frames up to the top.
//! - **Looping:** each pass is steps, a still frame at each: Tetera's search (P1.16a).
//!
//! The coarse pass's focus is its curve's centroid ([`centroid`]); the fine pass's, the vertex
//! of a parabola through its top's logarithm ([`vertex`]). A coarse curve that rises by less
//! than [`MIN_RISE`] has nothing to focus on, and one whose sharpest sample is at the range's
//! end may have its focus beyond it: either way there is no focus, and the stage goes back
//! where it started, from below. The stage never ends outside the range, and every position
//! lies within it but the take-up below its bottom and a sweep's step past its top.

use crate::curve::{MIN_RISE, centroid, highest_of, positions, rise, vertex};
use crate::settings::{AutofocusSettings, Mode};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tetera_ext_api::core::{Error, Result};

/// What a search, or a stack, drives: the stage's z, and the sharpness of the frames there.
pub trait Probe {
    /// A frame as a stack keeps it: the frame itself, on the instrument.
    type Frame;

    /// The stage's z, µm, once it is still.
    fn z(&mut self) -> Result<f64>;

    /// Moves the stage to `z`, µm, and returns once it is still there.
    fn move_to(&mut self, z: f64) -> Result<()>;

    /// A frame exposed wholly since the stage last stopped, and its sharpness.
    fn shoot(&mut self) -> Result<(f64, Self::Frame)>;

    /// The sharpness of a frame exposed wholly since the stage last stopped.
    fn measure(&mut self) -> Result<f64> {
        Ok(self.shoot()?.0)
    }

    /// Moves the stage from where it is, still, up to `to`, µm, at `speed` µm/s or as near it
    /// as the stage goes, and gives each frame that streamed meanwhile as `(z, sharpness)`:
    /// the z where the stage was as the frame was exposed, the frames in the order they came.
    /// Returns once the stage is still at `to`.
    fn sweep(&mut self, to: f64, speed: f64) -> Result<Vec<(f64, f64)>>;

    /// The camera's own frame time while it streams; None if it doesn't stream, so that no
    /// sweep can be made.
    fn frame_time(&self) -> Option<Duration>;

    /// How long a frame takes to come now while the camera streams: `nominal`, its own frame
    /// time, or longer where frames are lost, as when they can't be made as fast. A sweep
    /// moves a step for each frame as they come.
    fn pace(&mut self, nominal: Duration) -> Result<Duration>;

    /// Says how far the work has got, `done` from 0 to 1, and what it is doing: an error, as
    /// when the run is cancelled, stops it where it is.
    fn step(&mut self, done: f64, message: &str) -> Result<()>;
}

/// Which pass a sample was taken in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Pass {
    /// The coarse pass, through the whole range.
    Coarse,
    /// The fine pass, about the coarse pass's focus.
    Fine,
}

/// A sample of the curve: the sharpness at a z.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Point {
    /// The stage's z, µm, as it was for the frame.
    pub z_um: f64,
    /// The frame's sharpness.
    pub sharpness: f64,
    /// Its pass.
    pub pass: Pass,
}

/// What a search found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Focus {
    /// The focus, µm, where the stage is now; None if it found none, and the stage is back
    /// at `start_um`.
    pub z_um: Option<f64>,
    /// Why it found none.
    pub why_not: Option<String>,
    /// Where it started, µm.
    pub start_um: f64,
    /// How it searched: as its settings said, or by steps where the camera doesn't stream.
    pub mode: Mode,
    /// How much sharper the coarse pass's sharpest sample was than its least sharp, as a
    /// share.
    pub rise: f64,
    /// Each sample, in the order taken.
    pub curve: Vec<Point>,
}

impl Focus {
    /// The focus, or a [`NotFound`](tetera_ext_api::core::ErrorKind::NotFound) error saying
    /// why there is none.
    pub fn found(&self) -> Result<f64> {
        self.z_um.ok_or_else(|| {
            Error::not_found(format!(
                "no focus: {}",
                self.why_not.as_deref().unwrap_or("none found")
            ))
        })
    }

    /// The samples of `pass`, as `(z, sharpness)`.
    pub fn of(&self, pass: Pass) -> Vec<(f64, f64)> {
        (self.curve.iter())
            .filter(|p| p.pass == pass)
            .map(|p| (p.z_um, p.sharpness))
            .collect()
    }
}

/// The share of a fast search's progress its coarse sweep makes, and the fine one's.
const COARSE_SHARE: f64 = 0.55;
const FINE_SHARE: f64 = 0.4;

/// Searches through z for the focus, from where `probe`'s stage is, as `settings` say, within
/// `travel`, the stage's z travel, µm: refused before any move if the search would reach
/// beyond it. The stage ends at the focus, or back where it started without one.
pub fn search<P: Probe>(
    probe: &mut P,
    settings: &AutofocusSettings,
    travel: (f64, f64),
) -> Result<Focus> {
    settings.check()?;
    let start = probe.z()?;
    let frame_time = probe.frame_time();
    let mode = match (settings.mode, frame_time) {
        (Mode::Fast, None) => Mode::Looping,
        (mode, _) => mode,
    };
    let half = settings.range_um / 2.0;
    let coarse = positions(start, half, settings.step_um);
    let (lo, hi) = match mode {
        Mode::Fast => (start - half, start + half),
        Mode::Looping => (coarse[0], coarse[coarse.len() - 1]),
    };
    // A sweep goes a step past its pass's top: see `Run::sweep`.
    let beyond = match mode {
        Mode::Fast => settings.step_um.max(settings.fine_step_um),
        Mode::Looping => 0.0,
    };
    let (lowest, highest) = (lo - settings.take_up_um, hi + beyond);
    if lowest < travel.0 || highest > travel.1 {
        return Err(Error::invalid_argument(format!(
            "a search from {lowest:.1} to {highest:.1} µm, beyond the stage's z travel, {:.1} \
             to {:.1} µm",
            travel.0, travel.1
        )));
    }
    // A sweep's pace, a step for each frame as frames come now, timed before any move.
    let frame_time = match (mode, frame_time) {
        (Mode::Fast, Some(nominal)) => Some(probe.pace(nominal)?),
        (_, frame_time) => frame_time,
    };
    let mut run = Run {
        probe,
        take_up: settings.take_up_um,
        curve: Vec::new(),
    };
    let fine_reach = settings.fine_range_um / 2.0;
    let fine_count = positions(0.0, fine_reach, settings.fine_step_um).len();
    let total = (coarse.len() + fine_count) as f64;
    match (mode, frame_time) {
        (Mode::Fast, Some(frame_time)) => {
            let speed = settings.step_um / secs(frame_time);
            run.probe.step(0.0, "Sweeping up through the range")?;
            run.sweep(lo, hi, speed, settings.step_um, Pass::Coarse)?;
        }
        _ => run.steps(&coarse, Pass::Coarse, 0.0, total)?,
    }
    let samples: Vec<(f64, f64)> = run.samples(Pass::Coarse);
    if samples.is_empty() {
        return Err(Error::timeout(
            "no frame came while the stage swept through the range",
        ));
    }
    let risen = rise(&samples);
    let values: Vec<f64> = samples.iter().map(|s| s.1).collect();
    let (peak, _) = highest_of(&values);
    let why_not = if risen < MIN_RISE {
        Some(format!(
            "nothing to focus on: the sharpness rose by {:.1} % through the range, under {:.0} %",
            risen * 100.0,
            MIN_RISE * 100.0
        ))
    } else if peak == 0 || peak == values.len() - 1 {
        Some(format!(
            "the sharpest frame is at the range's end, at {:.1} µm: the focus may lie beyond \
             ±{half:.1} µm of {start:.1} µm",
            samples[peak].0
        ))
    } else {
        None
    };
    let mut focus = Focus {
        z_um: None,
        why_not: None,
        start_um: start,
        mode,
        rise: risen,
        curve: Vec::new(),
    };
    if let Some(why) = why_not {
        run.probe.step(1.0, "No focus: back to the start")?;
        run.approach(start)?;
        focus.why_not = Some(why);
        focus.curve = run.curve;
        return Ok(focus);
    }
    let coarse_focus = centroid(&samples).unwrap_or(samples[peak].0);
    let (fine_lo, fine_hi) = (
        (coarse_focus - fine_reach).max(lo),
        (coarse_focus + fine_reach).min(hi),
    );
    match (mode, frame_time) {
        (Mode::Fast, Some(frame_time)) => {
            let speed = settings.fine_step_um / secs(frame_time);
            let said = format!("Sweeping finely about {coarse_focus:.1} µm");
            run.probe.step(COARSE_SHARE, &said)?;
            run.sweep(fine_lo, fine_hi, speed, settings.fine_step_um, Pass::Fine)?;
        }
        _ => {
            let fine: Vec<f64> = positions(coarse_focus, fine_reach, settings.fine_step_um)
                .into_iter()
                .filter(|z| (lo..=hi).contains(z))
                .collect();
            run.steps(&fine, Pass::Fine, coarse.len() as f64, total)?;
        }
    }
    let fine = run.samples(Pass::Fine);
    let z = match fine.is_empty() {
        true => coarse_focus,
        false => vertex(&fine),
    }
    .clamp(lo, hi);
    let done = match mode {
        Mode::Fast => COARSE_SHARE + FINE_SHARE,
        Mode::Looping => 1.0,
    };
    run.probe.step(done, &format!("To the focus, {z:.2} µm"))?;
    run.approach(z)?;
    focus.z_um = Some(z);
    focus.curve = run.curve;
    Ok(focus)
}

/// A search under way.
struct Run<'p, P: Probe> {
    probe: &'p mut P,
    take_up: f64,
    curve: Vec<Point>,
}

impl<P: Probe> Run<'_, P> {
    /// To `z` from below: down past it by the take-up, then up.
    fn approach(&mut self, z: f64) -> Result<()> {
        approach(self.probe, z, self.take_up)
    }

    /// Each of `zs`, rising, measured still: the first reached from below, the rest moved up
    /// to. Progress counts on from `done` of `total` positions.
    fn steps(&mut self, zs: &[f64], pass: Pass, done: f64, total: f64) -> Result<()> {
        let name = match pass {
            Pass::Coarse => "Coarse",
            Pass::Fine => "Fine",
        };
        for (i, &z) in zs.iter().enumerate() {
            let said = format!("{name} steps: {} of {} at {z:.2} µm", i + 1, zs.len());
            self.probe.step((done + i as f64) / total, &said)?;
            if i == 0 {
                self.approach(z)?;
            } else {
                self.probe.move_to(z)?;
            }
            let at = self.probe.z()?;
            let sharpness = self.probe.measure()?;
            self.curve.push(Point {
                z_um: at,
                sharpness,
                pass,
            });
        }
        Ok(())
    }

    /// A sweep from `from`, reached from below, through `to` at `speed`: on past it by
    /// `step`, the stage's travel from one frame to the next, as a frame comes only after it was exposed
    /// and one that comes once the stage has stopped is left out ([`Probe::sweep`]), so that
    /// the frame exposed at `to` is kept. The samples are those up to `to`.
    fn sweep(&mut self, from: f64, to: f64, speed: f64, step: f64, pass: Pass) -> Result<()> {
        self.approach(from)?;
        let samples = self.probe.sweep(to + step, speed)?;
        self.curve.extend(
            (samples.into_iter())
                .filter(|&(z, _)| z <= to)
                .map(|(z, sharpness)| Point {
                    z_um: z,
                    sharpness,
                    pass,
                }),
        );
        Ok(())
    }

    /// The samples of `pass` so far.
    fn samples(&self, pass: Pass) -> Vec<(f64, f64)> {
        (self.curve.iter())
            .filter(|p| p.pass == pass)
            .map(|p| (p.z_um, p.sharpness))
            .collect()
    }
}

/// `probe`'s stage to `z` from below: down past it by `take_up`, then up.
pub(crate) fn approach<P: Probe + ?Sized>(probe: &mut P, z: f64, take_up: f64) -> Result<()> {
    if take_up > 0.0 {
        probe.move_to(z - take_up)?;
    }
    probe.move_to(z)
}

/// `d` in seconds.
fn secs(d: Duration) -> f64 {
    d.as_secs_f64()
}

#[cfg(test)]
mod tests;
