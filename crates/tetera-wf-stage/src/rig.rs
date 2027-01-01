//! What the stage's measurements drive: the stage, moved within its limits and waited for;
//! the camera's frames, each exposed after the stage came to rest; registration, and the
//! image's motion in the stage's µm; and `autofocus`, by its ID.

use crate::AUTOFOCUS;
use std::sync::Arc;
use std::time::Duration;
use tetera_calibration::Setup;
use tetera_calibration::stage::Found;
use tetera_ext_api::core::{Error, ErrorKind, Frame, Result, StagePos, Um};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::stage::{Axis, Stage, StageCapabilities, StageReading};
use tetera_ext_api::ui::Values;
use tetera_ext_api::workflow::Context;
use tetera_imaging::register::{Options, Shift, register};

/// How long a wait for a frame or a move allows beyond what it should take: a net, for a
/// loaded machine and a stage that answers over a serial line.
pub(crate) const SLACK: Duration = Duration::from_secs(30);

/// The instrument as a measurement drives it.
pub(crate) struct Rig<'a> {
    /// The run's context.
    pub(crate) ctx: &'a Context<'a>,
    /// The stage, in the `stage` Thing's frame.
    pub(crate) stage: Arc<dyn Stage>,
    /// The camera.
    pub(crate) camera: Arc<dyn Camera>,
    /// The stage's capabilities, in its frame.
    pub(crate) caps: StageCapabilities,
    /// Where each of x and y may go.
    pub(crate) limits: [Limit; 2],
    /// Whether it focuses, where `autofocus` is registered.
    focusing: bool,
}

impl<'a> Rig<'a> {
    /// The instrument `ctx` runs on, its stage held within its travel along x and y,
    /// focusing where `autofocus` is registered if `focusing`.
    pub(crate) fn new(ctx: &'a Context<'a>, focusing: bool) -> Result<Self> {
        let stage = ctx.stage()?.clone();
        let camera = ctx.camera()?.clone();
        let caps = stage.capabilities();
        let limits = [Axis::X, Axis::Y].map(|axis| Limit::of(&caps, axis, None));
        Ok(Self {
            ctx,
            stage,
            camera,
            caps,
            limits,
            focusing,
        })
    }

    /// The same, held within `bound` µm of `from` along x and y as well as the travel.
    pub(crate) fn bounded(mut self, from: StagePos, bound: f64) -> Self {
        self.limits = [Axis::X, Axis::Y]
            .map(|axis| Limit::of(&self.caps, axis, Some((axis.of(&from).0, bound))));
        self
    }

    /// Its limits along `axis`, x or y.
    pub(crate) fn limit(&self, axis: Axis) -> &Limit {
        match axis {
            Axis::Y => &self.limits[1],
            _ => &self.limits[0],
        }
    }

    /// The stage's step, µm.
    pub(crate) fn step_um(&self) -> f64 {
        self.caps.resolution.0
    }

    /// Where the stage is, as it reads.
    pub(crate) fn reading(&self) -> Result<StageReading> {
        self.stage.reading()
    }

    /// Moves the stage to `target`, x and y kept within their limits, and waits until it is
    /// still: its reading then. A move the stage refuses as beyond its reach is left
    /// unmade, as microscope's search left it, for the image to decide.
    pub(crate) fn move_to(&self, target: StagePos) -> Result<StageReading> {
        self.ctx.check()?;
        let mut target = target;
        for axis in [Axis::X, Axis::Y] {
            target = axis.with(target, Um(self.limit(axis).clamp(axis.of(&target).0)));
        }
        let here = self.reading()?;
        match self.stage.move_to(target, None) {
            Err(e) if e.kind() == ErrorKind::InvalidArgument => {
                self.ctx
                    .warn(format!("the stage refused a move to {target:?}: {e}"));
            }
            moved => moved?,
        }
        let patience = patience(&self.caps, &here.position, &target);
        self.stage.wait(patience, self.ctx.cancel())
    }

    /// Moves the stage by `by` µm along `axis`, as [`Rig::move_to`].
    pub(crate) fn move_by(&self, axis: Axis, by: f64) -> Result<StageReading> {
        let here = self.reading()?.position;
        self.move_to(axis.with(here, Um(axis.of(&here).0 + by)))
    }

    /// A frame exposed from now on, with the camera as it is set: a snap while the camera
    /// doesn't stream, the preview's first exposed from now while it does (after P3.04's
    /// `take::frame`).
    pub(crate) fn frame(&self) -> Result<Frame> {
        let config = self.camera.config();
        let frame_time = self.camera.capabilities().frame_time(&config)?;
        let patience = (frame_time.saturating_mul(2))
            .saturating_add(config.exposure)
            .saturating_add(SLACK);
        let since = self.ctx.now();
        if !self.camera.is_streaming() {
            match self.ctx.snap(patience) {
                // The preview started meanwhile: its frames, then.
                Err(e) if e.kind() == ErrorKind::Busy && self.camera.is_streaming() => {}
                taken => return taken,
            }
        }
        self.ctx.latest_frame(since, patience)
    }

    /// How far `second`'s content moved from `first`'s, in the frames' own pixels (P3.01).
    pub(crate) fn shift(&self, first: &Frame, second: &Frame) -> Result<Shift> {
        register(first, second, &Options::default())
    }

    /// Focuses, where `autofocus` is registered and the run focuses: `autofocus` run by its
    /// ID within this job, as it is set, and the stage's z after it. None where it isn't
    /// registered, or the run doesn't focus. A focus that fails is said to the log, and is
    /// none: the image decides what follows.
    pub(crate) fn focus(&self) -> Result<Option<f64>> {
        Ok(match self.focused()? {
            Focused::At(z) => Some(z),
            Focused::Untried | Focused::Failed => None,
        })
    }

    /// The same, as what it came to: in focus, not tried, or failed, as a summary says it.
    pub(crate) fn focused(&self) -> Result<Focused> {
        if !self.focusing {
            return Ok(Focused::Untried);
        }
        match self.ctx.run(AUTOFOCUS, Values::new()) {
            Ok(_) => Ok(Focused::At(self.reading()?.position.z.0)),
            Err(e) if not_registered(&e) => Ok(Focused::Untried),
            Err(e) if e.kind() == ErrorKind::Cancelled => Err(e),
            Err(e) => {
                self.ctx.warn(format!("`{AUTOFOCUS}` failed: {e}"));
                Ok(Focused::Failed)
            }
        }
    }

    /// What the record measured now is measured with: the camera as it is set, and the
    /// objective in place, where the instrument has a turret that says.
    pub(crate) fn setup(&self) -> Result<Setup> {
        let objective = match self.ctx.objective() {
            Ok(turret) => turret.reading()?.objective.map(|o| o.name),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        Setup::of(&*self.camera, objective.as_deref())
    }
}

/// What a focus came to ([`Rig::focused`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Focused {
    /// In focus: the stage's z then, µm.
    At(f64),
    /// Not tried: the run doesn't focus, or no `autofocus` is registered.
    Untried,
    /// Tried, and it failed, as the log says.
    Failed,
}

/// How long a move of a stage of `caps` from `from` to `to` may take: each axis's distance
/// at its fastest, with time to reach it and to stop, twice over, and [`SLACK`].
pub(crate) fn patience(caps: &StageCapabilities, from: &StagePos, to: &StagePos) -> Duration {
    let seconds: f64 = (caps.axes.iter())
        .map(|a| {
            let distance = (a.axis.of(to).0 - a.axis.of(from).0).abs();
            let speed = a.max_speed.max(1e-9);
            let starting = if a.acceleration > 0.0 {
                2.0 * speed / a.acceleration
            } else {
                0.0
            };
            distance / speed + starting
        })
        .sum();
    Duration::try_from_secs_f64(2.0 * seconds)
        .unwrap_or(Duration::from_secs(3_600))
        .saturating_add(SLACK)
}

/// Whether `e` is [`Context::run`]'s refusal of `autofocus` before it runs, as no workflow
/// of that ID is registered: by its kind and its words, which the frozen workflow API gives
/// it (as P3.04's `steps::not_registered`). Its own `NotFound`, given back from its run, says
/// something else.
pub(crate) fn not_registered(e: &Error) -> bool {
    e.kind() == ErrorKind::NotFound
        && e.contexts().next().is_none()
        && e.message() == format!("no workflow `{AUTOFOCUS}` is registered")
}

/// Where the stage may go along one axis: the tighter of its travel and the run's bound
/// about where it started, each end saying which it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Limit {
    /// The least, µm.
    pub(crate) min: f64,
    /// What holds it there.
    pub(crate) min_is: Found,
    /// The most, µm.
    pub(crate) max: f64,
    /// What holds it there.
    pub(crate) max_is: Found,
}

impl Limit {
    /// Along `axis` of a stage of `caps`: its travel, where its capabilities give a finite
    /// one, and within `bound.1` µm of `bound.0`, if given.
    fn of(caps: &StageCapabilities, axis: Axis, bound: Option<(f64, f64)>) -> Limit {
        let travel = caps.axis(axis).map(|a| a.travel).ok();
        let (mut min, mut min_is) = match travel {
            Some(t) if t.min.is_finite() => (t.min, Found::Travel),
            _ => (f64::NEG_INFINITY, Found::Travel),
        };
        let (mut max, mut max_is) = match travel {
            Some(t) if t.max.is_finite() => (t.max, Found::Travel),
            _ => (f64::INFINITY, Found::Travel),
        };
        if let Some((from, bound)) = bound {
            if from - bound > min {
                (min, min_is) = (from - bound, Found::Bound);
            }
            if from + bound < max {
                (max, max_is) = (from + bound, Found::Bound);
            }
        }
        Limit {
            min,
            min_is,
            max,
            max_is,
        }
    }

    /// `p`, kept within it.
    pub(crate) fn clamp(&self, p: f64) -> f64 {
        p.max(self.min).min(self.max)
    }

    /// Its end in `direction`, up the axis for 1 and down it for −1, and what it is.
    pub(crate) fn end(&self, direction: f64) -> (f64, Found) {
        if direction > 0.0 {
            (self.max, self.max_is)
        } else {
            (self.min, self.min_is)
        }
    }
}

/// How the image moves for a move of the stage along one axis, as a probe measured it: so
/// that a registration's shift says how far the stage went, in its µm, along the axis and
/// across it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Scale {
    /// The image's pixels for a µm of the stage along the axis.
    pub(crate) px_per_um: f64,
    /// The way the image's content moves for a move up the axis: a unit vector, in the
    /// image's x and y.
    pub(crate) way: (f64, f64),
}

impl Scale {
    /// How far `shift` says the stage went along the axis, µm, up it above 0.
    pub(crate) fn along(&self, shift: &Shift) -> f64 {
        (shift.x * self.way.0 + shift.y * self.way.1) / self.px_per_um
    }

    /// How far `shift` says the stage went across the axis, µm.
    pub(crate) fn across(&self, shift: &Shift) -> f64 {
        (shift.y * self.way.0 - shift.x * self.way.1) / self.px_per_um
    }

    /// `px` of the image, in the stage's µm.
    pub(crate) fn um(&self, px: f64) -> f64 {
        px / self.px_per_um
    }
}

/// The other of x and y.
pub(crate) fn across(axis: Axis) -> Axis {
    match axis {
        Axis::X => Axis::Y,
        _ => Axis::X,
    }
}

/// The shorter side of `frame`, in its pixels.
pub(crate) fn shorter_side(frame: &Frame) -> f64 {
    let layout = frame.layout();
    f64::from(layout.width.min(layout.height))
}

/// `v` µm as a message says it: to a tenth of a µm, and one that rounds to nothing as
/// `0.0 µm`, never `-0.0 µm`, whichever side of nothing it was.
pub(crate) fn um(v: f64) -> String {
    let shown = format!("{v:.1}");
    if shown == "-0.0" {
        "0.0 µm".to_owned()
    } else {
        format!("{shown} µm")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_is_said_to_a_tenth_and_one_that_rounds_to_nothing_without_a_sign() {
        assert_eq!(um(4.04), "4.0 µm");
        assert_eq!(um(-2.56), "-2.6 µm");
        assert_eq!(um(-0.06), "-0.1 µm");
        // A backlash measured on a stage with no play, a hair either side of nothing.
        assert_eq!(um(-0.04), "0.0 µm");
        assert_eq!(um(-0.0), "0.0 µm");
        assert_eq!(um(0.04), "0.0 µm");
    }
}
