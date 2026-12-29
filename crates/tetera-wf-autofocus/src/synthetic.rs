//! A synthetic [`Probe`], for the search's and the smart stack's tests: Tetera's (P1.16a), a
//! stage whose carriage lags its screw by its backlash and moves in whole steps, over a focus
//! curve of a known shape, peak and width, with noise; and here also its sweeps, a frame every
//! frame time as the screw rises at a steady speed.

use crate::search::Probe;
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
    rng: u64,
    rose: bool,
    /// Each move, from and to, as the screw went; a sweep's as one.
    pub moves: Vec<(f64, f64)>,
    /// Each sweep's speed, µm/s.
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

    fn sweep(&mut self, to: f64, speed: f64) -> Result<Vec<(f64, f64)>> {
        let Some(frame_time) = self.frame_time else {
            return Err(Error::not_found("the camera isn't streaming"));
        };
        let (from, to) = (self.screw, self.stepped(to));
        if to < from {
            return Err(Error::invalid_argument("a sweep goes up"));
        }
        self.moves.push((from, to));
        self.speeds.push(speed);
        // A frame as they come, each seen half its interval after its start.
        let per_frame = speed
            * self
                .pace
                .unwrap_or(frame_time)
                .max(frame_time)
                .as_secs_f64();
        let mut samples = Vec::new();
        let mut z = from + per_frame / 2.0;
        while z < to {
            self.screw_to(z);
            samples.push((z, self.sharpness()));
            z += per_frame;
        }
        self.screw_to(to);
        Ok(samples)
    }

    fn frame_time(&self) -> Option<Duration> {
        self.frame_time
    }

    fn pace(&mut self, nominal: Duration) -> Result<Duration> {
        Ok(self.pace.map_or(nominal, |pace| pace.max(nominal)))
    }

    fn step(&mut self, done: f64, message: &str) -> Result<()> {
        self.steps.push((done, message.to_owned()));
        match self.fail_at == Some(self.steps.len()) {
            true => Err(Error::cancelled("stopped")),
            false => Ok(()),
        }
    }
}
