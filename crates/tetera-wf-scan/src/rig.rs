//! The instrument as a scan drives it, ported from Tetera's stop-and-go engine
//! (`scan/engine.rs`, its ADR-0022) and P3.03's `Scope`:
//!
//! - **A move to a site** reaches it moving up on each axis: where the stage would come to
//!   it from above, or from less than the take-up below, it goes first to the take-up below
//!   it, then up to it, so that its play is taken up on the same side at every site. Each
//!   leg waits until the stage is still, and checks that it ended where it was sent: a stage
//!   stopped short of it, as a halt stops one, fails the scan and is left where it stopped.
//! - **A frame** is one exposed from when the stage was last seen still: the preview's
//!   newest while the camera streams, or one snapped while it doesn't.
//! - **A frame's record** gives where the stage stood as it was exposed, read once the frame
//!   has come, and checked against where the stage stood still before it: a stage that moved
//!   meanwhile fails the scan, as the frame would be recorded where it wasn't taken.
//! - **The stage is put back** where the scan began, however it ends, from below, on a token
//!   of its own, as the job's may be cancelled. Not after a move stopped short.

use std::sync::Arc;
use std::time::Duration;
use tetera_calibration::Setup;
use tetera_ext_api::core::frame::HostAllocator;
use tetera_ext_api::core::{Cancel, Error, ErrorKind, Frame, FramePool, Result, StagePos, Um};
use tetera_ext_api::data::Place;
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::stage::{Axis, Stage, StageCapabilities, StageReading};
use tetera_ext_api::workflow::Context;
use tetera_wf_autofocus::scope::{self, Taken};

use crate::plan::{Bounds, Travel};

/// How long past what a frame or a move should take a wait lasts before it gives up.
pub const SLACK: Duration = Duration::from_secs(10);

/// How long the stage may take to come still before it is put back, once a scan has ended.
const PUT_BACK: Duration = Duration::from_secs(60);

/// What a stop short says, in P3.03's words, so that [`scope::stopped_short`] knows it.
const SHORT: &str = "short of its target";

/// The instrument, for one scan.
pub struct Rig<'c, 'a> {
    ctx: &'c Context<'a>,
    stage: Arc<dyn Stage>,
    camera: Arc<dyn Camera>,
    caps: StageCapabilities,
    /// How near its target a move ends, µm: the stage's step.
    tolerance: f64,
    /// How far below each site the stage goes first, µm.
    take_up: f64,
    /// Where the stage was last seen still, and when.
    still: Option<StageReading>,
    /// Whether a move stopped short of its target, so that the stage is left where it is.
    stopped_short: bool,
}

impl<'c, 'a> Rig<'c, 'a> {
    /// The instrument `ctx` runs on, taking each site up from `take_up` µm below: its stage
    /// and camera, or [`ErrorKind::NotFound`] without either.
    pub fn new(ctx: &'c Context<'a>, take_up: f64) -> Result<Self> {
        let stage = ctx.stage()?.clone();
        let camera = ctx.camera()?.clone();
        let caps = stage.capabilities();
        Ok(Self {
            ctx,
            tolerance: caps.resolution.um().max(1e-3) + 1e-6,
            caps,
            stage,
            camera,
            take_up,
            still: None,
            stopped_short: false,
        })
    }

    /// The camera as it is set now, with the objective in place: what the calibrations are
    /// found by.
    pub fn setup(&self) -> Result<Setup> {
        Setup::of(&*self.camera, objective(self.ctx)?.as_deref())
    }

    /// The travel the plan keeps its sites within: each axis's, in the workflows' frame, its
    /// lower end raised by the take-up, so that the move to each site from below stays
    /// within the stage's.
    pub fn travel(&self) -> Result<Travel> {
        let bounds = |axis: Axis| -> Result<Bounds> {
            let span = self.caps.axis(axis)?.travel;
            let low = (span.min + self.take_up).min(span.max);
            Bounds::new(Um(low), Um(span.max))
        };
        Ok(Travel {
            x: bounds(Axis::X)?,
            y: bounds(Axis::Y)?,
            z: bounds(Axis::Z)?,
        })
    }

    /// Where the stage is, once it is still: within [`SLACK`], unless the job is cancelled.
    pub fn here(&mut self) -> Result<StageReading> {
        let reading = waited(self.ctx, self.stage.wait(SLACK, self.ctx.cancel()))?;
        self.still = Some(reading);
        Ok(reading)
    }

    /// Moves the stage to `to`, up to it from below on each axis that must, and waits until
    /// it is still there, unless the job is cancelled: where it stands.
    pub fn go(&mut self, to: StagePos) -> Result<StageReading> {
        self.ctx.check()?;
        let cancel = self.ctx.cancel().clone();
        self.go_on(to, &cancel)
    }

    /// [`Rig::go`], unless `cancel` is cancelled.
    fn go_on(&mut self, to: StagePos, cancel: &Cancel) -> Result<StageReading> {
        let from = self.stage.reading()?.position;
        let mut at = from;
        if let Some(via) = self.below(&from, &to) {
            self.leg(&at, via, cancel)?;
            at = via;
        }
        self.leg(&at, to, cancel)
    }

    /// The point the take-up below `to` puts the stage at first, coming from `from`: none
    /// if it reaches `to` moving up by the take-up or more on each axis that moves, or if
    /// there is no take-up. Kept within the stage's travel.
    pub fn below(&self, from: &StagePos, to: &StagePos) -> Option<StagePos> {
        if self.take_up <= 0.0 {
            return None;
        }
        let mut via = *to;
        for axis in Axis::ALL {
            let rise = (axis.of(to) - axis.of(from)).um();
            if rise >= self.take_up {
                continue;
            }
            let Ok(a) = self.caps.axis(axis) else {
                continue;
            };
            let low = (axis.of(to).um() - self.take_up).clamp(a.travel.min, a.travel.max);
            via = axis.with(via, Um(low));
        }
        (via != *to).then_some(via)
    }

    /// One leg of a move, from `from` to `to`, waited for until the stage is still, unless
    /// `cancel` is cancelled: a hardware error, and the stage left there, if it stopped
    /// short.
    fn leg(&mut self, from: &StagePos, to: StagePos, cancel: &Cancel) -> Result<StageReading> {
        self.stage.move_to(to, None)?;
        let wait = self.patience(from, &to);
        let reading = waited(self.ctx, self.stage.wait(wait, cancel))?;
        self.still = Some(reading);
        self.arrived(&reading, &to)?;
        Ok(reading)
    }

    /// Whether `reading` is at `to`, on every axis within the stage's step.
    fn arrived(&mut self, reading: &StageReading, to: &StagePos) -> Result<()> {
        let at = reading.position;
        if Axis::ALL
            .iter()
            .all(|axis| (axis.of(&at) - axis.of(to)).um().abs() <= self.tolerance)
        {
            return Ok(());
        }
        self.stopped_short = true;
        Err(Error::hardware(format!(
            "the stage stopped at {}, {SHORT}, {}",
            said(&at),
            said(to)
        )))
    }

    /// How long a move from `from` to `to` should take, twice over, and [`SLACK`]: its
    /// slowest axis's length at that axis's fastest.
    fn patience(&self, from: &StagePos, to: &StagePos) -> Duration {
        let secs = (Axis::ALL.iter())
            .filter_map(|&axis| {
                let a = self.caps.axis(axis).ok()?;
                let length = (axis.of(to) - axis.of(from)).um().abs();
                Some(length / a.max_speed.max(1e-3))
            })
            .fold(0.0, f64::max);
        let secs = (secs * 2.0).min(3_600.0);
        Duration::from_secs_f64(secs).saturating_add(SLACK)
    }

    /// How long to wait for a frame: two of the camera's frame times, and [`SLACK`].
    fn frame_wait(&self) -> Duration {
        let frame_time = (self.camera.capabilities())
            .frame_time(&self.camera.config())
            .unwrap_or(Duration::from_secs(1));
        frame_time.saturating_mul(2).saturating_add(SLACK)
    }

    /// The stage as it was last seen still: a move, or [`Rig::here`], sees it.
    fn last_still(&mut self) -> Result<StageReading> {
        match self.still {
            Some(reading) => Ok(reading),
            None => self.here(),
        }
    }

    /// A frame exposed from when the stage was last seen still: the preview's newest while
    /// the camera streams, or one snapped.
    pub fn frame(&mut self) -> Result<Frame> {
        self.ctx.check()?;
        let still = self.last_still()?;
        let wait = self.frame_wait();
        match self.camera.is_streaming() {
            true => self.ctx.latest_frame(still.at.mono, wait),
            false => self.ctx.snap(wait),
        }
    }

    /// A frame, as [`Rig::frame`] takes it, recorded at `place` where the stage stood, and
    /// copied out of the camera's pool: refused as a hardware error if the stage moved
    /// between its being still and the frame's record.
    pub fn take(&mut self, place: Place) -> Result<Taken> {
        let frame = self.frame()?;
        let still = self.last_still()?;
        let record = self.ctx.record(&frame, place)?;
        let stood = record.stage.unwrap_or(still.position);
        self.unmoved(&still.position, &stood)?;
        Ok(Taken {
            frame: copied(&frame)?,
            record,
        })
    }

    /// Whether the stage stood at `was`, where it was still, when its position was recorded
    /// at `recorded`.
    fn unmoved(&self, was: &StagePos, recorded: &StagePos) -> Result<()> {
        let moved = (Axis::ALL.iter())
            .any(|axis| (axis.of(recorded) - axis.of(was)).um().abs() > self.tolerance);
        match moved {
            false => Ok(()),
            true => Err(Error::hardware(format!(
                "the stage moved from {} to {} as a frame was taken there, so the frame \
                 isn't kept where it wasn't taken",
                said(was),
                said(recorded)
            ))),
        }
    }

    /// Puts the stage back at `start`, from below, once the scan has ended, `why` if it
    /// failed or was cancelled: on a token of its own, halting whatever moves first. Not if
    /// a move stopped short, as a halt stops one, here or in a run within the scan: the stage
    /// is left where it stopped. Where it stands after, or why it isn't back.
    pub fn put_back(&mut self, start: StagePos, why: Option<&Error>) -> Result<StageReading> {
        if self.stopped_short || why.is_some_and(scope::stopped_short) {
            return Err(Error::hardware(
                "the stage stopped short of where it was sent, so it is left where it stopped",
            ));
        }
        let own = Cancel::new();
        let now = self.stage.reading()?;
        if !now.state.is_still() {
            self.stage.halt()?;
        }
        let still = waited(self.ctx, self.stage.wait(PUT_BACK, &own))?;
        self.still = Some(still);
        self.go_on(start, &own)
    }
}

/// The objective in place, by its name: none if the instrument has no turret, or it says
/// none is in place (P3.04's).
fn objective(ctx: &Context) -> Result<Option<String>> {
    match ctx.objective() {
        Ok(turret) => Ok(turret.reading()?.objective.map(|o| o.name)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// `result`, as a wait given the run's cancel gave it: if the cancel ended it, the run's
/// error, saying why.
fn waited<T>(ctx: &Context, result: Result<T>) -> Result<T> {
    match result {
        Err(e) if e.kind() == ErrorKind::Cancelled => Err(ctx.check().err().unwrap_or(e)),
        result => result,
    }
}

/// `frame`'s pixels and metadata in a buffer of their own, out of the pool it came from, so
/// that a frame held until it is written holds none of the preview's buffers (P3.03's).
fn copied(frame: &Frame) -> Result<Frame> {
    let pool = FramePool::new(*frame.layout(), 1, &HostAllocator)?;
    let mut copy = pool.take()?;
    copy.data_mut().copy_from_slice(frame.data());
    *copy.meta_mut() = frame.meta().clone();
    Ok(copy.freeze())
}

/// `p` as a message says it: `(1234.5, −67.25, 10) µm`, to the nanometre.
pub fn said(p: &StagePos) -> String {
    format!(
        "({}, {}, {}) µm",
        number(p.x.um()),
        number(p.y.um()),
        number(p.z.um())
    )
}

/// `v` to the nanometre, without trailing zeros.
pub fn number(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    match s {
        "-0" => "0".to_owned(),
        s => s.to_owned(),
    }
}
