//! Autofocus's search (ADR-0042): a coarse pass through its range, then a fine one about the
//! coarse pass's focus, every position reached from below, so that the stage's play is taken
//! up the same way each time.
//!
//! - **Fast,** the default: each pass is a sweep, the stage moving up at a steady speed while
//!   frames stream, each frame put against where the stage was as it was exposed
//!   ([`Probe::sweep`]). The coarse sweep's frames come `step_um` apart, the fine one's
//!   `fine_step_um`, the stage moving a step for each frame as the sweep takes them
//!   ([`Probe::pace`]), which is slower than the camera's frame time where frames are lost at
//!   the camera or passed over while one is measured. A sweep goes a frame's step past its
//!   pass's top, as the frame exposed at the top comes only after, and a frame that comes once
//!   the stage has stopped is left out; it keeps the frames up to the top. A sweep that sees
//!   too few of its frames to judge ([`too_few`]), as when frames slow after the pace was
//!   timed, is swept again, more slowly, paced by what it saw, up to [`SWEEPS`] sweeps a pass:
//!   a pass whose last sweep still sees too few finds no focus. But where the stage swept
//!   faster than it was asked to ([`faster`]), as a stage that goes no slower than some speed
//!   does, a slower sweep would see no more: the pass steps instead, a still frame at each of
//!   its positions, as a search by steps does.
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
    /// as the stage goes, and gives each frame that streamed meanwhile, and how long the stage
    /// took ([`Swept`]). Returns once the stage is still at `to`.
    fn sweep(&mut self, to: f64, speed: f64) -> Result<Swept>;

    /// The camera's own frame time while it streams; None if it doesn't stream, so that no
    /// sweep can be made.
    fn frame_time(&self) -> Option<Duration>;

    /// How long a frame takes to come now while the camera streams, as a sweep takes them,
    /// each measured before the next is looked for, the newest since: `nominal`, its own frame
    /// time, or longer where frames are lost, as when they can't be made as fast, or are
    /// passed over while one is measured. A sweep moves a step for each frame as it takes them.
    fn pace(&mut self, nominal: Duration) -> Result<Duration>;

    /// Says how far the work has got, `done` from 0 to 1, and what it is doing: an error, as
    /// when the run is cancelled, stops it where it is.
    fn step(&mut self, done: f64, message: &str) -> Result<()>;
}

/// What a sweep saw ([`Probe::sweep`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Swept {
    /// Each frame that streamed meanwhile, as `(z, sharpness)`: the z where the stage was as
    /// the frame was exposed, the frames in the order they came.
    pub samples: Vec<(f64, f64)>,
    /// How long the stage took: from a reading just before it was sent to the one that saw
    /// it still at the top.
    pub took: Duration,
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
    /// Each sample, in the order taken: of a pass swept more than once, its last sweep's, and
    /// of one stepped after a sweep, its steps'.
    pub curve: Vec<Point>,
    /// Each sweep a fast search made, in the order made: one a pass, or more where a pass
    /// was swept again as too few frames came; none for a search by steps.
    #[serde(default)]
    pub sweeps: Vec<Sweep>,
    /// The passes of a fast search that stepped after a sweep, a still frame at each of their
    /// positions, as too few frames came with the stage sweeping faster than it was asked to
    /// ([`faster`]); none where each pass swept.
    #[serde(default)]
    pub stepped: Vec<Pass>,
}

/// A sweep of a fast search's: its pass, the frames it planned and those it saw, its pace, and
/// how long it planned to take and took.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sweep {
    /// Its pass.
    pub pass: Pass,
    /// The frames it planned, one a step: its pass's steps.
    pub planned: usize,
    /// The frames it saw within its pass.
    pub seen: usize,
    /// How long it planned each frame to take to come, s, the stage moving a step meanwhile.
    pub pace_s: f64,
    /// How long it planned to take, s: its travel, a step past its pass's top, at the speed it
    /// asked.
    pub planned_s: f64,
    /// How long the stage took, s ([`Swept::took`]).
    pub took_s: f64,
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

/// The sweeps a fast pass makes at most: the first, and two more, each while the last saw too
/// few frames. The first again is paced by what the first saw, so it sees its frames unless
/// they slow again; the second allows for their pace changing once more, as when the work
/// that slowed the first ends during the next. Frames that keep coming more slowly than the
/// last sweep saw come at no pace a sweep can plan for, and each sweep again is slower than
/// the last: the pass says so instead.
pub const SWEEPS: usize = 3;

/// How many times more slowly a sweep again goes than the last did, at most: as the last's
/// frames came, planned over seen, but no more than four times, so that a sweep that saw one
/// frame or none, as when the stream stalled a moment, isn't followed by one thirty times as
/// long. Three sweeps then take at most 21 times the first's time.
pub const SLOWER: f64 = 4.0;

/// Whether `seen` frames are too few to judge a pass that planned `planned`, one a step: fewer
/// than half of them, so that they lie more than two steps apart on the whole, or than three,
/// the fewest whose sharpest can have a frame either side; of a pass that planned fewer than
/// three, fewer than all.
pub fn too_few(seen: usize, planned: usize) -> bool {
    seen < planned.div_ceil(2).max(3).min(planned)
}

/// How many times as fast as it asked a sweep must have gone, at least, for its stage to be
/// taken to go no slower ([`faster`]).
pub const FASTER: f64 = 1.5;

/// Whether a sweep that took `took`, s, went faster than it asked, planning `planned`: in
/// under two-thirds of the time, as a stage goes that goes no slower than some speed when
/// asked to go more slowly, grblHAL's simulator among them. A stage that keeps to the speed
/// asked takes at least the time planned, as a sweep's time runs from a reading before the
/// stage was sent to one once it was still, so it is never taken to have gone faster; the
/// margin is for a stage a little faster than asked, which a slower sweep still slows.
pub fn faster(took: f64, planned: f64) -> bool {
    took * FASTER < planned
}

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
    // A sweep's pace, a step for each frame as a sweep takes them now, timed before any move.
    // Each pass begins at it: frames that came more slowly through one pass's sweeps may not
    // through the next's, which is swept again if they do.
    let frame_time = match (mode, frame_time) {
        (Mode::Fast, Some(nominal)) => Some(probe.pace(nominal)?),
        (_, frame_time) => frame_time,
    };
    let mut run = Run {
        probe,
        take_up: settings.take_up_um,
        curve: Vec::new(),
        sweeps: Vec::new(),
        stepped: Vec::new(),
    };
    let fine_reach = settings.fine_range_um / 2.0;
    let fine_count = positions(0.0, fine_reach, settings.fine_step_um).len();
    let total = (coarse.len() + fine_count) as f64;
    let mut too_few_came = None;
    match (mode, frame_time) {
        (Mode::Fast, Some(pace)) => {
            run.probe.step(0.0, "Sweeping up through the range")?;
            let (reach, step) = ((lo, hi), settings.step_um);
            too_few_came = run.swept(Pass::Coarse, reach, step, pace, &coarse)?;
        }
        _ => run.steps(&coarse, Pass::Coarse, |i| i as f64 / total)?,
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
    let why_not = if let Some(why) = too_few_came {
        Some(why)
    } else if risen < MIN_RISE {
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
        sweeps: Vec::new(),
        stepped: Vec::new(),
    };
    if let Some(why) = why_not {
        return run.unfocused(focus, why);
    }
    let coarse_focus = centroid(&samples).unwrap_or(samples[peak].0);
    let (fine_lo, fine_hi) = (
        (coarse_focus - fine_reach).max(lo),
        (coarse_focus + fine_reach).min(hi),
    );
    // The fine pass's positions, where it steps.
    let fine_zs: Vec<f64> = positions(coarse_focus, fine_reach, settings.fine_step_um)
        .into_iter()
        .filter(|z| (lo..=hi).contains(z))
        .collect();
    match (mode, frame_time) {
        (Mode::Fast, Some(pace)) => {
            let said = format!("Sweeping finely about {coarse_focus:.1} µm");
            run.probe.step(COARSE_SHARE, &said)?;
            let (reach, step) = ((fine_lo, fine_hi), settings.fine_step_um);
            if let Some(why) = run.swept(Pass::Fine, reach, step, pace, &fine_zs)? {
                return run.unfocused(focus, why);
            }
        }
        _ => {
            let before = coarse.len();
            run.steps(&fine_zs, Pass::Fine, |i| (before + i) as f64 / total)?;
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
    Ok(run.ended(focus))
}

/// A search under way.
struct Run<'p, P: Probe> {
    probe: &'p mut P,
    take_up: f64,
    curve: Vec<Point>,
    sweeps: Vec<Sweep>,
    stepped: Vec<Pass>,
}

impl<P: Probe> Run<'_, P> {
    /// To `z` from below: down past it by the take-up, then up.
    fn approach(&mut self, z: f64) -> Result<()> {
        approach(self.probe, z, self.take_up)
    }

    /// Each of `zs`, rising, measured still: the first reached from below, the rest moved up
    /// to. Progress is `progress` of each position's index as it is reached.
    fn steps(&mut self, zs: &[f64], pass: Pass, progress: impl Fn(usize) -> f64) -> Result<()> {
        let name = match pass {
            Pass::Coarse => "Coarse",
            Pass::Fine => "Fine",
        };
        for (i, &z) in zs.iter().enumerate() {
            let said = format!("{name} steps: {} of {} at {z:.2} µm", i + 1, zs.len());
            self.probe.step(progress(i), &said)?;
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

    /// A fast pass from `from`, reached from below, up through `to`, the stage moving `step`
    /// for each frame at `pace` ([`Run::sweep`]), and swept again while a sweep sees too few
    /// frames to judge ([`too_few`]), up to [`SWEEPS`] sweeps: each again paced by what the last
    /// saw, its frames having come as many times more slowly than paced as it planned more
    /// than it saw, from twice to [`SLOWER`] times. But a sweep that sees too few as the stage
    /// goes faster than it asked ([`faster`]) isn't followed by a slower one, which the stage
    /// wouldn't slow for: the pass steps through `zs` instead, as a search by steps does. The
    /// pass's samples are its last sweep's or its steps', and its result why they were too few
    /// to judge, if they were; progress stays at the pass's start while it sweeps, and rises
    /// through its share as it steps.
    fn swept(
        &mut self,
        pass: Pass,
        (from, to): (f64, f64),
        step: f64,
        pace: Duration,
        zs: &[f64],
    ) -> Result<Option<String>> {
        let (done, share) = match pass {
            Pass::Coarse => (0.0, COARSE_SHARE),
            Pass::Fine => (COARSE_SHARE, FINE_SHARE),
        };
        let planned = ((to - from) / step).round().max(1.0) as usize;
        let mut pace = pace;
        let (samples, too_few_came) = loop {
            let speed = step / secs(pace);
            let Swept { samples, took } = self.sweep(from, to, speed, step)?;
            let seen = samples.len();
            let (planned_s, took_s) = ((to + step - from) / speed, secs(took));
            self.sweeps.push(Sweep {
                pass,
                planned,
                seen,
                pace_s: secs(pace),
                planned_s,
                took_s,
            });
            if !too_few(seen, planned) {
                break (samples, None);
            }
            if faster(took_s, planned_s) {
                let said = format!(
                    "{seen} of {planned} frames came, the stage taking {took_s:.2} s where asked \
                     to take {planned_s:.2} s: stepping instead"
                );
                self.probe.step(done, &said)?;
                let count = zs.len().max(1) as f64;
                self.steps(zs, pass, |i| done + share * i as f64 / count)?;
                self.stepped.push(pass);
                return Ok(None);
            }
            let swept = self.sweeps.iter().filter(|s| s.pass == pass).count();
            if swept == SWEEPS {
                let how = match pass {
                    Pass::Coarse => "through the range",
                    Pass::Fine => "finely",
                };
                let why = format!(
                    "too few frames came as the stage swept {how}: {seen} of the {planned} it \
                     planned, in the last of {SWEEPS} sweeps, each slower than the one before"
                );
                break (samples, Some(why));
            }
            let slower = (planned as f64 / seen.max(1) as f64).clamp(2.0, SLOWER);
            pace = pace.mul_f64(slower);
            let said = format!(
                "{seen} of {planned} frames came: sweeping again, a frame every {:.2} s",
                secs(pace)
            );
            self.probe.step(done, &said)?;
        };
        self.curve
            .extend(samples.into_iter().map(|(z, sharpness)| Point {
                z_um: z,
                sharpness,
                pass,
            }));
        Ok(too_few_came)
    }

    /// A sweep from `from`, reached from below, through `to` at `speed`: on past it by
    /// `step`, the stage's travel from one frame to the next, as a frame comes only after it
    /// was exposed and one that comes once the stage has stopped is left out
    /// ([`Probe::sweep`]), so that the frame exposed at `to` is kept. Its samples are those up
    /// to `to`, and its time the whole sweep's.
    fn sweep(&mut self, from: f64, to: f64, speed: f64, step: f64) -> Result<Swept> {
        self.approach(from)?;
        let Swept { samples, took } = self.probe.sweep(to + step, speed)?;
        let samples = samples.into_iter().filter(|&(z, _)| z <= to).collect();
        Ok(Swept { samples, took })
    }

    /// No focus, for `why`: the stage back where the search started, from below, and `focus`
    /// saying why, with the run's samples and sweeps.
    fn unfocused(mut self, mut focus: Focus, why: String) -> Result<Focus> {
        self.probe.step(1.0, "No focus: back to the start")?;
        self.approach(focus.start_um)?;
        focus.why_not = Some(why);
        Ok(self.ended(focus))
    }

    /// `focus`, with the run's samples, sweeps and the passes it stepped.
    fn ended(self, mut focus: Focus) -> Focus {
        focus.curve = self.curve;
        focus.sweeps = self.sweeps;
        focus.stepped = self.stepped;
        focus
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
