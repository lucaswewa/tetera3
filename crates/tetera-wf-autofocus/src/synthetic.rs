//! A synthetic [`Probe`], for the search's and the smart stack's tests: Tetera's (P1.16a), a
//! stage whose carriage lags its screw by its backlash and moves in whole steps, over a focus
//! curve of a known shape, peak and width, with noise; and here also its sweeps, a frame every
//! frame time as the screw rises at a steady speed, each frame taken as a sweep takes them, the
//! newest once the last has been measured, and the stage going no slower than its slowest, if
//! it has one.

use crate::scope::PACED;
use crate::search::{Probe, Swept};
use std::time::Duration;
use tetera_ext_api::core::{Error, Result};

/// A focus curve's shape around its peak, in units of its width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// `exp(−t² / 2)`.
    Gaussian,
    /// `1 / (1 + t²)`.
    Lorentzian,
    /// No peak: a blank field.
    Flat,
}

/// A stage with backlash and steps, and the sharpness where its carriage really is:
/// `(base + height · shape) · (1 + noise · n)`, n a standard normal.
#[derive(Debug, Clone)]
pub struct Synthetic {
    /// Where the controller has put the screw, which is what it reports.
    screw: f64,
    /// Where the carriage is: within the backlash below the screw.
    carriage: f64,
    /// The play between screw and carriage, µm.
    pub backlash: f64,
    /// The stage's step, µm; 0 for none.
    pub resolution: f64,
    /// The carriage's z at focus, µm.
    pub focus: f64,
    /// The curve's width, µm.
    pub width: f64,
    /// Its shape.
    pub shape: Shape,
    /// The sharpness far from focus.
    pub base: f64,
    /// Its rise at focus.
    pub height: f64,
    /// Its noise, as a share of it.
    pub noise: f64,
    /// The camera's frame time while it streams; None if it doesn't.
    pub frame_time: Option<Duration>,
    /// How often frames come while it streams, if more slowly than its frame time, as when
    /// frames are lost: None for a frame each frame time.
    pub pace: Option<Duration>,
    /// How long a sweep takes over each frame it takes, reading the stage and measuring the
    /// frame, before it looks for the next, the newest by then: where that is longer than
    /// frames take to come, those that come meanwhile are passed over. Its pace is timed
    /// taking frames so.
    pub measure: Duration,
    /// How long each sweep in turn takes over each frame instead, as when other work takes the
    /// processor once the pace was timed: `measure` again once they run out.
    pub slowed: Vec<Duration>,
    /// The slowest the stage sweeps, µm/s: a sweep asked to go more slowly goes at this, as
    /// grblHAL's simulator's does; 0 for none.
    pub slowest: f64,
    rng: u64,
    rose: bool,
    /// Each move, from and to, as the screw went; a sweep's as one.
    pub moves: Vec<(f64, f64)>,
    /// Each sweep's speed, µm/s, as asked.
    pub speeds: Vec<f64>,
    /// For each still measure, whether the move before it rose.
    pub measured_rising: Vec<bool>,
    /// Each step said, how far and what.
    pub steps: Vec<(f64, String)>,
    /// The step at which to fail, as a cancel does: the first is 1.
    pub fail_at: Option<usize>,
}

impl Synthetic {
    /// A stage at `start`, its carriage there too, over a Gaussian curve 2 µm wide peaking at
    /// `focus`, from 1 to 4, without noise, backlash or steps, streaming a frame every 1/15 s;
    /// its noise from `seed`.
    pub fn new(start: f64, focus: f64, seed: u64) -> Self {
        Self {
            screw: start,
            carriage: start,
            backlash: 0.0,
            resolution: 0.0,
            focus,
            width: 2.0,
            shape: Shape::Gaussian,
            base: 1.0,
            height: 3.0,
            noise: 0.0,
            frame_time: Some(Duration::from_secs(1) / 15),
            pace: None,
            measure: Duration::ZERO,
            slowed: Vec::new(),
            slowest: 0.0,
            rng: seed,
            rose: false,
            moves: Vec::new(),
            speeds: Vec::new(),
            measured_rising: Vec::new(),
            steps: Vec::new(),
            fail_at: None,
        }
    }

    /// Where the carriage really is, µm.
    pub fn carriage(&self) -> f64 {
        self.carriage
    }

    /// A number in [0, 1), from its seed (SplitMix64).
    pub fn uniform(&mut self) -> f64 {
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A standard normal, by Box and Muller.
    fn normal(&mut self) -> f64 {
        let u = self.uniform().max(f64::MIN_POSITIVE);
        let v = self.uniform();
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }

    /// `z` on the stage's steps.
    fn stepped(&self, z: f64) -> f64 {
        match self.resolution > 0.0 {
            true => (z / self.resolution).round() * self.resolution,
            false => z,
        }
    }

    /// The screw to `target`, the carriage following through the play.
    fn screw_to(&mut self, target: f64) {
        if target > self.screw {
            self.carriage = self.carriage.max(target - self.backlash);
            self.rose = true;
        } else if target < self.screw {
            self.carriage = self.carriage.min(target);
            self.rose = false;
        }
        self.screw = target;
    }

    /// How often frames come while it streams, at its frame time `nominal` or more slowly.
    fn every(&self, nominal: Duration) -> Duration {
        self.pace.map_or(nominal, |pace| pace.max(nominal))
    }

    /// The sharpness where the carriage is.
    fn sharpness(&mut self) -> f64 {
        let t = (self.carriage - self.focus) / self.width;
        let peak = match self.shape {
            Shape::Gaussian => (-t * t / 2.0).exp(),
            Shape::Lorentzian => 1.0 / (1.0 + t * t),
            Shape::Flat => 0.0,
        };
        let n = self.normal();
        (self.base + self.height * peak) * (1.0 + self.noise * n)
    }
}

impl Probe for Synthetic {
    type Frame = ();

    fn z(&mut self) -> Result<f64> {
        Ok(self.screw)
    }

    fn move_to(&mut self, z: f64) -> Result<()> {
        let target = self.stepped(z);
        self.moves.push((self.screw, target));
        self.screw_to(target);
        Ok(())
    }

    fn shoot(&mut self) -> Result<(f64, ())> {
        self.measured_rising.push(self.rose);
        Ok((self.sharpness(), ()))
    }

    fn sweep(&mut self, to: f64, speed: f64) -> Result<Swept> {
        let Some(frame_time) = self.frame_time else {
            return Err(Error::not_found("the camera isn't streaming"));
        };
        let (from, to) = (self.screw, self.stepped(to));
        if to < from {
            return Err(Error::invalid_argument("a sweep goes up"));
        }
        let measure = (self.slowed.get(self.speeds.len()).copied()).unwrap_or(self.measure);
        self.moves.push((from, to));
        self.speeds.push(speed);
        // At the speed asked, or at its slowest where asked to go more slowly.
        let speed = speed.max(self.slowest);
        // Each frame taken until the screw reaches the top, where it was as the frame was seen.
        let until = (to - from) / speed;
        let mut samples = Vec::new();
        for seen in taken(self.every(frame_time), measure, until, usize::MAX) {
            let z = from + speed * seen;
            self.screw_to(z);
            samples.push((z, self.sharpness()));
        }
        self.screw_to(to);
        Ok(Swept {
            samples,
            took: Duration::from_secs_f64(until),
        })
    }

    fn frame_time(&self) -> Option<Duration> {
        self.frame_time
    }

    /// As the instrument's: the middle of [`PACED`] intervals between frames taken as a sweep
    /// takes them, at least `nominal`.
    fn pace(&mut self, nominal: Duration) -> Result<Duration> {
        let seen = taken(self.every(nominal), self.measure, f64::INFINITY, PACED + 1);
        let mut gaps: Vec<f64> = seen.windows(2).map(|w| w[1] - w[0]).collect();
        gaps.sort_by(f64::total_cmp);
        Ok(Duration::from_secs_f64(gaps[gaps.len() / 2]).max(nominal))
    }

    fn step(&mut self, done: f64, message: &str) -> Result<()> {
        self.steps.push((done, message.to_owned()));
        match self.fail_at == Some(self.steps.len()) {
            true => Err(Error::cancelled("stopped")),
            false => Ok(()),
        }
    }
}

/// When each frame a sweep takes was seen, s from its start, before `until` and `most` of them:
/// frames seen every `every`, the first half of it in; each taken as it comes, or once the
/// last has been measured for `measure`, the newest seen by then.
fn taken(every: Duration, measure: Duration, until: f64, most: usize) -> Vec<f64> {
    let (every, measure) = (every.as_secs_f64(), measure.as_secs_f64());
    let seen_at = |frame: u64| (frame as f64 + 0.5) * every;
    let (mut frame, mut now, mut times) = (0u64, seen_at(0), Vec::new());
    while seen_at(frame) < until && times.len() < most {
        times.push(seen_at(frame));
        now = now.max(seen_at(frame)) + measure;
        // The newest seen by now, newer than the last, one seen just as it looks among them;
        // else the next, waited for.
        let newest = (now / every - 0.5 + 1e-9).floor().max(0.0) as u64;
        frame = (frame + 1).max(newest);
        now = now.max(seen_at(frame));
    }
    times
}
