//! The instrument as a search and a stack drive it ([`Probe`]): the stage's z through the HAL,
//! frames from the preview while the camera streams, snapped while it doesn't, and their
//! sharpness by P3.01's measure (ADR-0040).
//!
//! - **A still frame** is the first exposed wholly after the stage was last seen still: its
//!   exposure began then or later.
//! - **A sweep's frames** are put against z by their own time and the stage's readings
//!   ([`crate::track`]): the stage is read as each frame comes, on the same clock as the
//!   frames' stamps. A frame seen after the last reading while the stage still moved is left
//!   out, as the stage stopped somewhere between that reading and the next. Its time runs from
//!   the reading before the stage was sent to the one that sees it still at the top.
//! - **A sweep's pace** is timed taking frames as the sweep takes them, each read, the stage
//!   read and the frame measured before the next is looked for: where measuring a frame takes
//!   longer than the camera's frame time, the frames passed over meanwhile slow the stage to
//!   match, as frames lost at the camera do.
//! - **A stop short:** a move that ends away from its target, as a halt ends one, fails the
//!   run with a hardware error, and the stage is left where it stopped. Any other failure, and
//!   a cancel, put the stage back where the run found it, from below ([`Scope::put_back`]).
//! - **A stack's frames** are copied out of the preview's pool as they are taken, each with
//!   its record, so that the stage's position recorded is the plane's ([`Taken`]).

use crate::search::{Probe, Swept};
use crate::track::{Track, seen_at};
use std::sync::Arc;
use std::time::Duration;
use tetera_ext_api::core::frame::HostAllocator;
use tetera_ext_api::core::{
    Cancel, Error, ErrorKind, Frame, FramePool, MonoTime, Result, StagePos, Um,
};
use tetera_ext_api::data::{FrameRecord, Place};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::stage::{Axis, Stage, StageReading};
use tetera_ext_api::job::Progress;
use tetera_ext_api::workflow::Context;
use tetera_imaging::focus::{Measure, sharpness};

/// How long past what a frame or a move should take a wait lasts before it gives up.
pub const SLACK: Duration = Duration::from_secs(10);

/// How many intervals between frames a sweep's pace is timed over: four frames, each taken as
/// a sweep takes it.
pub const PACED: usize = 3;

/// How long putting the stage back may take, once a run has failed or been cancelled.
const PUT_BACK: Duration = Duration::from_secs(60);

/// What a stop short says, so that a run within another is known by its caller to have
/// stopped short too.
const SHORT: &str = "short of its target";

/// Whether `e` says the stage stopped short of where it was sent, as a halt stops it: then
/// it is left where it stopped.
pub fn stopped_short(e: &Error) -> bool {
    e.kind() == ErrorKind::Hardware && e.message().contains(SHORT)
}

/// A frame a stack keeps: its own copy, out of the preview's pool, and its record as it was
/// taken, while the stage stood at its plane.
#[derive(Debug, Clone)]
pub struct Taken {
    /// The frame.
    pub frame: Frame,
    /// What was recorded of it, at no place yet.
    pub record: FrameRecord,
}

/// The instrument, for one run.
pub struct Scope<'c, 'a> {
    ctx: &'c Context<'a>,
    stage: Arc<dyn Stage>,
    camera: Arc<dyn Camera>,
    measure: Measure,
    /// How near its target a move ends, µm: the stage's step.
    tolerance: f64,
    /// The stage's fastest in z, µm/s.
    fastest: f64,
    /// The stage's z travel, µm.
    travel: (f64, f64),
    /// When the stage was last seen still: frames exposed from then on show it so.
    still_at: MonoTime,
    /// Whether the camera streams, so that frames come from the preview.
    streaming: bool,
    /// How long frames take to come, once timed, if longer than the camera's frame time.
    pace: Option<Duration>,
    /// Whether a move stopped short of its target, so that the stage is left where it is.
    stopped_short: bool,
}

impl<'c, 'a> Scope<'c, 'a> {
    /// The instrument `ctx` runs on, its frames measured by `measure`: its stage and camera,
    /// or [`ErrorKind::NotFound`] without either.
    pub fn new(ctx: &'c Context<'a>, measure: Measure) -> Result<Self> {
        let stage = ctx.stage()?.clone();
        let camera = ctx.camera()?.clone();
        let caps = stage.capabilities();
        let z = caps.axis(Axis::Z)?;
        Ok(Self {
            ctx,
            tolerance: caps.resolution.um().max(1e-3) + 1e-6,
            fastest: z.max_speed,
            travel: (z.travel.min, z.travel.max),
            streaming: camera.is_streaming(),
            pace: None,
            stage,
            camera,
            measure,
            still_at: ctx.now(),
            stopped_short: false,
        })
    }

    /// The stage's z travel, µm.
    pub fn travel(&self) -> (f64, f64) {
        self.travel
    }

    /// The run's context.
    pub fn ctx(&self) -> &'c Context<'a> {
        self.ctx
    }

    /// Whether the camera streams.
    pub fn streaming(&self) -> bool {
        self.streaming
    }

    /// Where the stage is now, as it reads.
    pub fn position(&self) -> Result<StagePos> {
        Ok(self.stage.reading()?.position)
    }

    /// Puts the stage back at `z`, µm, from `take_up` µm below, after a run failed for
    /// `why` or was cancelled: on a token of its own, as the run's may be cancelled, halting
    /// whatever moves first. Not if a move stopped short, as a halt stops one, here or in a
    /// run within this one: the stage is left where it stopped. Nor if it is still at `z`
    /// already. What went wrong putting it back is said to the log.
    pub fn put_back(&mut self, z: f64, take_up: f64, why: &Error) {
        if self.stopped_short || stopped_short(why) {
            self.ctx
                .warn("the stage stopped short of where it was sent, so it is left there");
            return;
        }
        let own = Cancel::new();
        let back = (|| {
            let now = self.stage.reading()?;
            if !now.state.is_still() {
                self.stage.halt()?;
            } else if (now.position.z.um() - z).abs() <= self.tolerance {
                return Ok(());
            }
            self.still(PUT_BACK, &own)?;
            if take_up > 0.0 {
                self.go(z - take_up, None, &own)?;
            }
            self.go(z, None, &own)
        })();
        match back {
            Ok(()) => self.ctx.info(format!("the stage is back at {z:.2} µm")),
            Err(e) => self
                .ctx
                .warn(format!("the stage couldn't go back to {z:.2} µm: {e}")),
        }
    }

    /// Waits until the stage is still, within `timeout`, unless `cancel` is cancelled.
    fn still(&mut self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        let reading = waited(self.ctx, self.stage.wait(timeout, cancel))?;
        self.still_at = reading.at.mono;
        Ok(reading)
    }

    /// Moves the stage to `z`, µm, at `speed` µm/s or its fastest, and waits until it is
    /// still there, unless `cancel` is cancelled.
    fn go(&mut self, z: f64, speed: Option<f64>, cancel: &Cancel) -> Result<()> {
        let from = self.stage.reading()?.position;
        let target = StagePos { z: Um(z), ..from };
        let speed = speed.map(|s| s.min(self.fastest));
        self.stage.move_to(target, speed)?;
        let timeout = self.patience(from.z.um(), z, speed);
        let reading = self.still(timeout, cancel)?;
        self.arrived(&reading, z)
    }

    /// Whether `reading` is at `z`: a hardware error, and the stage left there, if it isn't.
    fn arrived(&mut self, reading: &StageReading, z: f64) -> Result<()> {
        let at = reading.position.z.um();
        if (at - z).abs() <= self.tolerance {
            return Ok(());
        }
        self.stopped_short = true;
        Err(Error::hardware(format!(
            "the stage stopped at {at:.2} µm, {SHORT}, {z:.2} µm"
        )))
    }

    /// How long a move from `from` to `to` µm at `speed` should take, and [`SLACK`].
    fn patience(&self, from: f64, to: f64, speed: Option<f64>) -> Duration {
        let speed = speed.unwrap_or(self.fastest).max(1e-3);
        let secs = ((to - from).abs() / speed * 2.0).min(3_600.0);
        Duration::from_secs_f64(secs).saturating_add(SLACK)
    }

    /// How long to wait for a frame: two frame times, or two of the frames' pace where that
    /// is longer, and [`SLACK`].
    fn frame_wait(&self) -> Duration {
        let frame_time = (self.camera.capabilities())
            .frame_time(&self.camera.config())
            .unwrap_or(Duration::from_secs(1));
        (frame_time.max(self.pace.unwrap_or_default()))
            .saturating_mul(2)
            .saturating_add(SLACK)
    }

    /// A frame: the preview's first exposed since the stage was last still, while the camera
    /// streams, or else one snapped.
    fn frame(&self) -> Result<Frame> {
        let wait = self.frame_wait();
        match self.streaming {
            true => self.ctx.latest_frame(self.still_at, wait),
            false => self.ctx.snap(wait),
        }
    }

    /// `frame`'s sharpness.
    fn sharpness(&self, frame: &Frame) -> Result<f64> {
        sharpness(frame, self.measure)
    }

    /// A frame as a sweep takes it: the preview's newest exposed since `since`, waiting up to
    /// `wait` for one, the stage read as it comes, and its sharpness measured. A sweep's pace
    /// is timed taking frames so, so that where this takes longer than a frame, the frames
    /// passed over meanwhile slow the stage, not thin its curve (ADR-0042, 2).
    fn take(&self, since: MonoTime, wait: Duration) -> Result<Took> {
        let frame = self.ctx.latest_frame(since, wait)?;
        let reading = self.stage.reading()?;
        let meta = frame.meta();
        Ok(Took {
            exposed: meta.exposure_start.mono,
            seen: seen_at(meta, frame.layout().height),
            sharpness: self.sharpness(&frame)?,
            reading,
        })
    }
}

/// A frame a sweep took ([`Scope::take`]).
struct Took {
    /// When its exposure began.
    exposed: MonoTime,
    /// When the stage stood for it: the middle of its middle row's exposure.
    seen: MonoTime,
    /// Its sharpness.
    sharpness: f64,
    /// The stage, read as it came.
    reading: StageReading,
}

impl Probe for Scope<'_, '_> {
    type Frame = Taken;

    fn z(&mut self) -> Result<f64> {
        let now = self.stage.reading()?;
        if now.state.is_still() {
            return Ok(now.position.z.um());
        }
        let reading = self.still(SLACK, self.ctx.cancel())?;
        Ok(reading.position.z.um())
    }

    fn move_to(&mut self, z: f64) -> Result<()> {
        self.ctx.check()?;
        self.go(z, None, self.ctx.cancel())
    }

    fn shoot(&mut self) -> Result<(f64, Taken)> {
        self.ctx.check()?;
        let frame = self.frame()?;
        let sharpness = self.sharpness(&frame)?;
        let record = self.ctx.record(&frame, Place::default())?;
        let frame = copied(&frame)?;
        Ok((sharpness, Taken { frame, record }))
    }

    fn measure(&mut self) -> Result<f64> {
        self.ctx.check()?;
        let frame = self.frame()?;
        self.sharpness(&frame)
    }

    fn sweep(&mut self, to: f64, speed: f64) -> Result<Swept> {
        self.ctx.check()?;
        let wait = self.frame_wait();
        let first = self.stage.reading()?;
        let target = StagePos {
            z: Um(to),
            ..first.position
        };
        let speed = speed.min(self.fastest);
        let mut track = Track::new();
        track.push(first.at.mono, first.position.z.um());
        self.stage.move_to(target, Some(speed))?;
        // Frames exposed from the move's start, each with the stage read as it comes.
        let (mut since, mut moving) = (first.at.mono, first.at.mono);
        let mut seen = Vec::new();
        loop {
            let took = self.take(since, wait)?;
            let reading = took.reading;
            track.push(reading.at.mono, reading.position.z.um());
            since = took.exposed.saturating_add(Duration::from_nanos(1));
            seen.push((took.seen, took.sharpness));
            if reading.state.is_still() {
                break;
            }
            moving = reading.at.mono;
        }
        let timeout = self.patience(first.position.z.um(), to, Some(speed));
        let end = self.still(timeout, self.ctx.cancel())?;
        self.arrived(&end, to)?;
        let samples = (seen.into_iter())
            .filter(|&(t, _)| t <= moving)
            .filter_map(|(t, s)| track.z_at(t).map(|z| (z, s)))
            .collect();
        Ok(Swept {
            samples,
            took: end.at.mono.saturating_since(first.at.mono),
        })
    }

    fn frame_time(&self) -> Option<Duration> {
        let caps = self.camera.capabilities();
        (self.streaming)
            .then(|| caps.frame_time(&self.camera.config()).ok())
            .flatten()
    }

    /// The middle of [`PACED`] intervals between the exposures of frames taken as a sweep
    /// takes them, each measured before the next is looked for, at least `nominal`.
    fn pace(&mut self, nominal: Duration) -> Result<Duration> {
        self.ctx.check()?;
        let wait = self.frame_wait();
        let mut since = self.ctx.now();
        let mut starts = Vec::with_capacity(PACED + 1);
        for _ in 0..=PACED {
            let start = self.take(since, wait)?.exposed;
            since = start.saturating_add(Duration::from_nanos(1));
            starts.push(start);
        }
        let mut gaps: Vec<Duration> = (starts.windows(2))
            .map(|w| w[1].saturating_since(w[0]))
            .collect();
        gaps.sort();
        let pace = gaps[gaps.len() / 2].max(nominal);
        self.pace = Some(pace);
        Ok(pace)
    }

    fn step(&mut self, done: f64, message: &str) -> Result<()> {
        self.ctx.check()?;
        self.ctx
            .progress(Progress::new(message).with_fraction(done.clamp(0.0, 1.0)));
        Ok(())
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
/// that a stack kept in memory holds none of the preview's buffers.
fn copied(frame: &Frame) -> Result<Frame> {
    let pool = FramePool::new(*frame.layout(), 1, &HostAllocator)?;
    let mut copy = pool.take()?;
    copy.data_mut().copy_from_slice(frame.data());
    *copy.meta_mut() = frame.meta().clone();
    Ok(copy.freeze())
}
