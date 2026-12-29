//! The virtual camera (ADR-0016): a [`Camera`] that draws what lies under its objective.
//!
//! - **What it images:** the specimen at the stage's place as each frame begins and again
//!   once its last row has read out: where a simulated stage's carriage truly is
//!   ([`VirtualStage::truth`]), through its play and its conditions (P3.08), or any other
//!   stage's [`Stage::reading`]. A frame taken while the stage moves is smeared along its
//!   way, row by row as a rolling shutter reads them, though no further than a frame's own
//!   size. It images through the objective the turret says is
//!   in place, or its own where there is no turret, and nothing but its own noise while none
//!   is, or the turret turns; it is lit by the illumination's channel, as it is set, or by its
//!   own light where there is none. A device that can't be read is taken as last seen.
//! - **Its focus:** the focal plane lies at the stage's z less
//!   [`SimCameraSettings::focus_z_um`], above the slide's plane at the specimen's pivot, and
//!   is flat: on a tilted or bowed slide each part of a frame is as far from focus as its own
//!   height says.
//! - **Its sensor:** the settings' sites, read whole, binned 2 × 2 or 4 × 4 on the chip, or
//!   cut to an ROI, and binned 2 × 2 on top, summed or averaged; an RGGB mosaic in 12 bits of
//!   16, 16 or 8 ([`crate::sensor`]).
//! - **Its frames:** paced on its clock, free-running a frame each frame time or one for each
//!   software trigger, from a pool of [`POOL`] buffers. A frame the pool has no buffer for, as
//!   the sink keeps its frames longer than they come, is lost as [`DropReason::NoBuffer`];
//!   frames it falls behind by whole, drawing slower than they come or held up by its sink,
//!   as [`DropReason::Missed`]. Each loss is said, counted in the next frame's metadata, and
//!   in [`VirtualCamera::lost`].
//! - **Faults on demand:** [`CameraFault`].
//! - **Conditions for calibration to find** ([`Conditions`], P3.08), each off by default: the
//!   camera turned and mirrored on its mount, every objective's true magnification against
//!   its nominal, its sensor's fixed pattern and crosstalk, dust on the optics, fixed in the
//!   image, and on the slide, moving with it, and the focus drifting on the clock from when
//!   the camera was made.
//! - **Its truth:** [`VirtualCamera::truth`], what a frame truly sees.
//!
//! Ported from Tetera's simulator (`camera.rs`: the timing, the stream, the stall and the
//! render), on the HAL's fake camera's pattern (P0.08).

use crate::dust::Speck;
use crate::field::{Framing, Motion, Mount, Scene};
use crate::light::Light;
use crate::optics::Optics;
use crate::provider::SimCameraSettings;
use crate::render::{Renderer, Shot, drawn};
use crate::sensor::{Exposure, FixedPattern, IDENTITY, SensorModel};
use rayon::prelude::*;
use serde_json::Value;
use std::any::Any;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::frame::{BayerPattern, Binning, Device, HostAllocator, PixelFormat};
use tetera_core::{
    Cancel, Clock, Error, Frame, FrameLayout, FrameMut, FramePool, Id, MonoTime, PointUm, Rect,
    Result, StagePos, Timestamp,
};
use tetera_hal::camera::{
    Auto, BinningMode, Camera, CameraCapabilities, CameraConfig, CameraEvent, CameraMode,
    DropReason, Feature, FrameSink, ModeField, ModeFormat, RoiSteps, Stamps, Stepped, Trigger,
};
use tetera_hal::event::Events;
use tetera_hal::illumination::{Illumination, LightState};
use tetera_hal::objective::{Objective, ObjectiveTurret};
use tetera_hal::span::Span;
use tetera_hal::stage::Stage;
use tetera_sim_sample::{Area, Dusted, Nucleus, SlideDust, Specimen, View};
use tetera_sim_stage::VirtualStage;

/// Buffers in the camera's pool.
pub const POOL: usize = 4;

/// The most noise its sensor takes, as a share of the model's.
pub const MOST_NOISE: f32 = 10.0;

/// A fault the camera shows when asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraFault {
    /// Its stream stalls, as a camera whose link has hung: it gives nothing, loses nothing
    /// and says nothing, until it goes on. A frame not yet read out is not given either.
    Stall,
    /// Its stream goes on from a stall, from when it is told.
    Resume,
    /// The next `count` frames its stream would give are lost, each said as
    /// [`DropReason::Missed`].
    DropFrames(u64),
    /// Gone: every call that needs it fails as a hardware error, and a stream delivers
    /// nothing, until it is back. Said as [`CameraEvent::Disconnected`].
    Disconnect,
    /// Back: a stream that ran delivers again. Said as [`CameraEvent::Reconnected`].
    Reconnect,
}

/// The devices the camera images through.
#[derive(Clone)]
pub struct Rig {
    /// The stage the slide lies on.
    pub stage: Arc<dyn Stage>,
    /// The objective turret, if there is one: it says which objective is in place.
    pub turret: Option<Arc<dyn ObjectiveTurret>>,
    /// The light, if there is one, and its channel that lights the slide.
    pub light: Option<(Arc<dyn Illumination>, String)>,
}

impl Rig {
    /// The stage alone: the camera images through its own objective, in its own light.
    pub fn stage(stage: Arc<dyn Stage>) -> Self {
        Self {
            stage,
            turret: None,
            light: None,
        }
    }
}

impl std::fmt::Debug for Rig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rig")
            .field("turret", &self.turret.is_some())
            .field("light", &self.light.as_ref().map(|(_, channel)| channel))
            .finish_non_exhaustive()
    }
}

/// When a frame's rows expose, as the camera is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// Each row's exposure.
    pub exposure: Duration,
    /// From one row's start to the next's: the mode's fastest frame over its rows, for each
    /// of the mode's rows a frame's row takes.
    pub line_time: Duration,
    /// The frame's rows.
    pub rows: u32,
    /// From one frame's start to the next's, free-running: the HAL's frame time.
    pub interval: Duration,
}

impl Timing {
    /// The timing of `config`'s frames on a camera that can do what `caps` say. Its mode's
    /// rows read out in its fastest frame, so a frame binned on top takes a row for each of
    /// its binning's, and one of a region only the time its rows take.
    pub fn of(caps: &CameraCapabilities, config: &CameraConfig) -> Result<Self> {
        let layout = caps.layout(config)?;
        let mode = caps.mode(config.mode)?;
        let fastest = caps
            .mode_format(config)
            .map_or(f64::INFINITY, |f| f.max_fps);
        let readout = Duration::try_from_secs_f64(1.0 / fastest).unwrap_or(Duration::ZERO);
        let per_row = readout / mode.height.max(1);
        Ok(Self {
            exposure: config.exposure,
            line_time: per_row * u32::from(config.binning.y.max(1)),
            rows: layout.height,
            interval: caps.frame_time(config)?.max(Duration::from_nanos(1)),
        })
    }

    /// From the first row's start to the last row's end: the frame is there then.
    pub fn span(&self) -> Duration {
        self.line_time * self.rows.saturating_sub(1) + self.exposure
    }
}

/// The conditions a real instrument has, which the camera draws for calibration to find
/// (P3.08): each off by default, as [`Conditions::NONE`] is.
#[derive(Debug, Clone, PartialEq)]
pub struct Conditions {
    /// How it sits on its mount against the stage.
    pub mount: Mount,
    /// Every objective's true magnification, as a share of its nominal.
    pub magnification_factor: f64,
    /// Its sensor's fixed pattern.
    pub fixed: FixedPattern,
    /// Each colour of the mosaic's row: the light's red, green and blue it sees.
    pub crosstalk: [[f32; 3]; 3],
    /// The dust on the optics, fixed on the sensor.
    pub optics_dust: Vec<Speck>,
    /// The dust on the slide, moving with it.
    pub slide_dust: SlideDust,
    /// How fast the focus drifts, µm a minute: the stage's z in focus rises by it.
    pub focus_drift_um_min: f64,
}

impl Conditions {
    /// None of them: P1.13's camera.
    pub const NONE: Conditions = Conditions {
        mount: Mount::UPRIGHT,
        magnification_factor: 1.0,
        fixed: FixedPattern::NONE,
        crosstalk: IDENTITY,
        optics_dust: Vec::new(),
        slide_dust: SlideDust::NONE,
        focus_drift_um_min: 0.0,
    };

    /// Whether each is off: the camera draws as P1.13's, whatever the settings of a condition
    /// that is off, such as a hot site's dark current where none is hot, say.
    pub fn is_none(&self) -> bool {
        self.mount.is_upright()
            && self.magnification_factor == 1.0
            && self.fixed.is_none()
            && self.crosstalk == IDENTITY
            && self.optics_dust.is_empty()
            && self.slide_dust.is_none()
            && self.focus_drift_um_min == 0.0
    }

    /// `optics` at their true magnification.
    pub fn true_optics(&self, optics: Optics) -> Optics {
        Optics {
            magnification: optics.magnification * self.magnification_factor,
            ..optics
        }
    }
}

impl Default for Conditions {
    fn default() -> Self {
        Self::NONE
    }
}

/// What a frame truly sees: the ground truth to measure against.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldTruth {
    /// Where the stage is: the sensor's middle looks at its x and y. A simulated stage's is
    /// where its carriage truly is, which its reading may not say (P3.08).
    pub stage: StagePos,
    /// The frame on the slide, as the specimen draws it, at the frame's pixel. Turned on its
    /// mount, the frame runs from the view's origin, its first pixel's corner, along the
    /// mount's axes.
    pub view: View,
    /// How the camera sits on its mount.
    pub mount: Mount,
    /// The objective in place, at its true magnification: none while there is none, or the
    /// turret turns.
    pub optics: Option<Optics>,
    /// The focal plane's height, µm above the slide's plane at the specimen's pivot.
    pub focal_plane: f64,
    /// The stage's z that puts the specimen in focus at the sensor's middle, halfway through
    /// its thickness there.
    pub in_focus_z: f64,
    /// How far the focus has drifted since the camera was made, µm: the in-focus z's rise.
    pub focus_drift: f64,
    /// The nuclei the frame holds: a section's; none of another specimen, or of none.
    pub nuclei: Vec<Nucleus>,
}

/// What a camera made with `settings` can do: its sensor's sites read whole, binned 2 × 2 and
/// 4 × 4 on the chip at twice and four times the frame rate, each an RGGB mosaic in 12 bits
/// of 16, 16 or 8, exposing for 10 µs to 10 s; a binning of 2 × 2 on top, summed or
/// averaged; an ROI in steps of 2; a gain of 1 to 16; a frame rate it can be held to; and a
/// software trigger. Nothing automatic, no white balance and no vendor features.
pub fn capabilities(settings: &SimCameraSettings) -> CameraCapabilities {
    let rggb = BayerPattern::Rggb;
    let exposure_ms = Stepped {
        span: Span {
            min: 0.01,
            max: 10_000.0,
        },
        step: Some(0.01),
    };
    let formats = |max_fps: f64| {
        [
            PixelFormat::Bayer16 {
                pattern: rggb,
                significant_bits: 12,
            },
            PixelFormat::Bayer16 {
                pattern: rggb,
                significant_bits: 16,
            },
            PixelFormat::Bayer8 { pattern: rggb },
        ]
        .map(|format| ModeFormat {
            format,
            max_fps,
            exposure_ms,
        })
        .to_vec()
    };
    let mode = |id: u32, name: &str, b: u8| CameraMode {
        id,
        name: name.into(),
        width: settings.width / u32::from(b),
        height: settings.height / u32::from(b),
        field: match b {
            1 => ModeField::Full,
            _ => ModeField::Binned {
                binning: Binning { x: b, y: b },
            },
        },
        formats: formats(settings.max_fps * f64::from(b)),
        pixel_um: Some(settings.pixel_um * f64::from(b)),
    };
    CameraCapabilities {
        model: "Tetera simulated camera".into(),
        serial: None,
        modes: vec![
            mode(0, "full", 1),
            mode(1, "binned 2 × 2", 2),
            mode(2, "binned 4 × 4", 4),
        ],
        binnings: vec![Binning { x: 2, y: 2 }],
        binning_modes: vec![BinningMode::Sum, BinningMode::Average],
        roi: Some(RoiSteps {
            offset: (2, 2),
            size: (2, 2),
            min: (16, 16),
        }),
        exposure_auto: vec![Auto::Off],
        gain: Some(Stepped {
            span: Span {
                min: 1.0,
                max: 16.0,
            },
            step: Some(0.01),
        }),
        white_balance: None,
        frame_rate: Some(Stepped {
            span: Span {
                min: 0.1,
                max: settings.max_fps * 4.0,
            },
            step: None,
        }),
        triggers: vec![Trigger::FreeRun, Trigger::Software],
        stamps: Stamps::Camera,
    }
}

/// What the simulation is, which can change as the camera runs.
#[derive(Clone)]
struct Sim {
    specimen: Option<Arc<dyn Specimen>>,
    optics: Optics,
    light: Light,
    noise: f32,
    focus_z: f64,
}

impl Sim {
    /// The sensor, its read noise and dark current the model's times the noise.
    fn model(&self) -> SensorModel {
        let model = SensorModel::default();
        SensorModel {
            read_noise: model.read_noise * self.noise,
            dark_current: model.dark_current * self.noise,
            ..model
        }
    }
}

/// The devices' readings last seen, taken for those that can't be read.
#[derive(Default)]
struct Seen {
    stage: Option<StagePos>,
    objective: Option<Option<Objective>>,
    light: Option<LightState>,
}

/// The camera's state, shared with its stream's thread.
struct State {
    config: CameraConfig,
    seq: u64,
    pool: Option<FramePool>,
    sim: Sim,
    seen: Seen,
    to_drop: u64,
    disconnected: bool,
    /// While its stream is to stall: the token cancelled when it goes on.
    stall: Option<Cancel>,
    /// Whether its stream has stalled: it has seen `stall`, and gives nothing.
    stalled: bool,
    lost: u64,
}

struct Shared {
    caps: CameraCapabilities,
    sensor: (u32, u32),
    pitch: f64,
    seed: u64,
    conditions: Conditions,
    /// When it was made: its focus drifts from then.
    made: MonoTime,
    device: Id<Device>,
    clock: Arc<dyn Clock>,
    rig: Rig,
    renderer: Option<Arc<dyn Renderer>>,
    state: Mutex<State>,
    events: Events<CameraEvent>,
}

struct Stream {
    stop: Cancel,
    triggers: Option<Sender<()>>,
    thread: JoinHandle<()>,
}

/// The simulated camera: the specimen under the stage, through the objective and the light,
/// onto a Bayer sensor, on a thread of its own, paced by its clock.
pub struct VirtualCamera {
    shared: Arc<Shared>,
    stream: Mutex<Option<Stream>>,
}

impl std::fmt::Debug for VirtualCamera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VirtualCamera")
            .field("sensor", &self.shared.sensor)
            .field("device", &self.shared.device)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// When a frame was taken: its number, when its first row began, where the stage was then
/// and once its last row had read out, each with when it was read, and what was lost before
/// it.
struct Taken {
    seq: u64,
    start: MonoTime,
    first: (StagePos, MonoTime),
    last: (StagePos, MonoTime),
    dropped: u64,
}

impl Shared {
    /// Where the stage is, and when it was read: where a simulated stage's carriage truly is,
    /// connected or not; any other stage's reading; where it was last seen, now, if it can't
    /// be read.
    fn locate(&self) -> (StagePos, MonoTime) {
        let simulated = (self.rig.stage.as_any()).and_then(|a| a.downcast_ref::<VirtualStage>());
        if let Some(stage) = simulated {
            let truth = stage.truth();
            lock(&self.state).seen.stage = Some(truth.position);
            return (truth.position, truth.at.mono);
        }
        match self.rig.stage.reading() {
            Ok(reading) => {
                lock(&self.state).seen.stage = Some(reading.position);
                (reading.position, reading.at.mono)
            }
            Err(_) => {
                let seen = lock(&self.state).seen.stage;
                (seen.unwrap_or_default(), self.clock.now())
            }
        }
    }

    /// The objective in place, at its true magnification, as optics with `own`'s vignetting:
    /// the turret's, or `own` where there is no turret. None while none is in place, or the
    /// turret turns.
    fn optics(&self, own: Optics) -> Option<Optics> {
        let Some(turret) = &self.rig.turret else {
            return Some(self.conditions.true_optics(own));
        };
        let objective = match turret.reading() {
            Ok(reading) => {
                let objective = reading.objective.filter(|_| reading.turning_to.is_none());
                lock(&self.state).seen.objective = Some(objective.clone());
                objective
            }
            Err(_) => lock(&self.state).seen.objective.clone().flatten(),
        };
        objective.map(|o| {
            self.conditions.true_optics(Optics {
                vignetting: own.vignetting,
                ..Optics::of(&o)
            })
        })
    }

    /// How far the focus has drifted by `at`, µm: the in-focus z's rise since the camera was
    /// made.
    fn drift(&self, at: MonoTime) -> f64 {
        let minutes = at.saturating_since(self.made).as_secs_f64() / 60.0;
        self.conditions.focus_drift_um_min * minutes
    }

    /// `specimen`, with the slide's dust over it where there is any.
    fn dusted(&self, specimen: Option<Arc<dyn Specimen>>) -> Result<Option<Arc<dyn Specimen>>> {
        let dust = self.conditions.slide_dust;
        match specimen {
            Some(s) if !dust.is_none() => Ok(Some(Arc::new(Dusted::new(s, dust)?))),
            other => Ok(other),
        }
    }

    /// The light on the slide: `own`, as the illumination's channel is set where there is
    /// one.
    fn light(&self, own: Light) -> Light {
        let Some((light, channel)) = &self.rig.light else {
            return own;
        };
        let state = match light.state(channel) {
            Ok(state) => {
                lock(&self.state).seen.light = Some(state);
                Some(state)
            }
            Err(_) => lock(&self.state).seen.light,
        };
        state.map_or(own, |s| own.as_set(&s))
    }

    /// Where `config`'s frames of `layout` lie on the sensor, its middle looking at `centre`.
    fn framing(
        &self,
        config: &CameraConfig,
        layout: &FrameLayout,
        centre: PointUm,
    ) -> Result<Framing> {
        let mode = self.caps.mode(config.mode)?;
        let roi = config
            .roi
            .unwrap_or(Rect::new(0, 0, mode.width, mode.height));
        let (first, sites) = match mode.field {
            ModeField::Full => ((roi.x, roi.y), 1),
            ModeField::Binned { binning } => {
                let b = u32::from(binning.x);
                ((roi.x * b, roi.y * b), b)
            }
            ModeField::Cropped { region } => ((region.x + roi.x, region.y + roi.y), 1),
        };
        Ok(Framing {
            centre,
            sensor: self.sensor,
            pitch: self.pitch,
            first,
            binning: sites * u32::from(config.binning.x.max(1)),
            width: layout.width,
            height: layout.height,
            mount: self.conditions.mount,
        })
    }

    /// How `config` exposes a frame laid out on the sensor as `framing` says.
    fn exposure(&self, config: &CameraConfig, framing: &Framing) -> Exposure {
        let b = u32::from(config.binning.x.max(1));
        let averaged =
            config.binning != Binning::NONE && config.binning_mode == BinningMode::Average;
        Exposure {
            time: config.exposure,
            gain: config.frame_gain() as f32,
            bits: match config.format {
                PixelFormat::Bayer16 {
                    significant_bits, ..
                } => significant_bits,
                _ => 8,
            },
            binning: (framing.binning, framing.binning),
            averaged: if averaged { b * b } else { 1 },
        }
    }

    /// The frame `taken`, as `config` and `timing` say, drawn into `frame`.
    fn render(
        &self,
        config: &CameraConfig,
        timing: &Timing,
        mut frame: FrameMut,
        taken: &Taken,
    ) -> Result<Frame> {
        let layout = *frame.layout();
        let sim = lock(&self.state).sim.clone();
        let in_place = self.optics(sim.optics);
        let light = match in_place {
            Some(_) => self.light(sim.light),
            None => Light::DARK,
        };
        let optics = in_place.unwrap_or(sim.optics);
        let ((p0, t0), (p1, t1)) = (taken.first, taken.last);
        let framing = self.framing(config, &layout, p0.xy())?;
        let motion = motion(&framing, &optics, timing, (p0, t0), (p1, t1));
        let specimen = self.dusted(sim.specimen.clone())?;
        let scene = Scene {
            specimen: specimen.as_deref(),
            optics,
            light,
            focus: (p0.z.um() + p1.z.um()) / 2.0 - sim.focus_z - self.drift(taken.start),
            motion,
            dust: &self.conditions.optics_dust,
        };
        let model = SensorModel {
            fixed: self.conditions.fixed,
            crosstalk: self.conditions.crosstalk,
            ..sim.model()
        };
        let shot = Shot {
            model: &model,
            exposure: self.exposure(config, &framing),
            pattern: layout.format.bayer_pattern().unwrap_or(BayerPattern::Rggb),
            seed: self.seed,
            frame: taken.seq,
        };
        let raw = drawn(self.renderer.as_deref(), &scene, &framing, &shot)?;
        write(&mut frame, &layout, &raw);
        let roi = self.caps.sensor_region(config)?;
        let now = self.clock.stamp();
        let meta = frame.meta_mut();
        meta.seq = taken.seq;
        meta.device = Some(self.device);
        meta.exposure_start = Timestamp {
            mono: taken.start,
            utc: now.utc_at(taken.start),
        };
        meta.exposure_end = taken.start.saturating_add(config.exposure);
        meta.exposure = config.exposure;
        meta.line_time = Some(timing.line_time);
        meta.gain = config.frame_gain();
        meta.roi = roi;
        meta.binning = config.binning;
        meta.dropped_before = taken.dropped;
        Ok(frame.freeze())
    }

    /// The next frame's number.
    fn next_seq(&self) -> u64 {
        let mut s = lock(&self.state);
        s.seq += 1;
        s.seq - 1
    }

    /// Frames lost, `count` of them, for `reason`: numbered, counted and said.
    fn lose(&self, count: u64, reason: DropReason) {
        {
            let mut s = lock(&self.state);
            s.seq += count;
            s.lost += count;
        }
        self.events.emit(CameraEvent::Dropped { count, reason });
    }

    /// While the stream is to stall: says it has, and waits until it goes on or `stop` is
    /// cancelled. When it goes on: the time it did, read before it says so, as whoever waits
    /// on [`VirtualCamera::is_stalled`] may step the clock straight after.
    fn stalled(&self, wake: &Cancel, stop: &Cancel) -> Option<MonoTime> {
        lock(&self.state).stalled = true;
        let either = Cancel::new();
        let (a, b) = (either.clone(), either.clone());
        let _woken = wake.on_cancel(move || a.cancel());
        let _stopped = stop.on_cancel(move || b.cancel());
        let _ = self.clock.wait_until(MonoTime::MAX, &either);
        let resumed = (!stop.is_cancelled()).then(|| self.clock.now());
        lock(&self.state).stalled = false;
        resumed
    }
}

/// The stage's motion over a frame `framing` lays out through `optics`, taken as `timing`
/// says, from where it was read first to where it was read last: as if steady between them,
/// and smearing the frame no further than its own size.
fn motion(
    framing: &Framing,
    optics: &Optics,
    timing: &Timing,
    (p0, t0): (StagePos, MonoTime),
    (p1, t1): (StagePos, MonoTime),
) -> Motion {
    let secs = t1.saturating_since(t0).as_secs_f64();
    let mut velocity = if secs > 0.0 {
        (
            (p1.x.um() - p0.x.um()) / secs,
            (p1.y.um() - p0.y.um()) / secs,
        )
    } else {
        (0.0, 0.0)
    };
    let mut m = Motion {
        velocity,
        exposure: timing.exposure.as_secs_f64(),
        line_time: timing.line_time.as_secs_f64(),
    };
    let (tx, ty) = m.travel(framing.height);
    let p = framing.pixel(optics);
    let (most_x, most_y) = (f64::from(framing.width) * p, f64::from(framing.height) * p);
    let k = [(tx, most_x), (ty, most_y)]
        .iter()
        .filter(|(t, _)| t.abs() > 0.0)
        .map(|(t, most)| most / t.abs())
        .fold(1.0f64, f64::min);
    if k < 1.0 {
        velocity = (velocity.0 * k, velocity.1 * k);
        m.velocity = velocity;
    }
    m
}

/// `raw`, row by row, into `frame`'s rows as `layout` lays them out: little-endian words of
/// 16 bits, or bytes.
fn write(frame: &mut FrameMut, layout: &FrameLayout, raw: &[u16]) {
    let wide = layout.format.bytes_per_sample() == 2;
    let (w, stride) = (layout.width as usize, layout.stride);
    (frame.data_mut().par_chunks_mut(stride))
        .zip(raw.par_chunks(w))
        .for_each(|(row, values)| {
            if wide {
                for (pair, v) in row.as_chunks_mut::<2>().0.iter_mut().zip(values) {
                    *pair = v.to_le_bytes();
                }
            } else {
                for (byte, v) in row.iter_mut().zip(values) {
                    *byte = *v as u8;
                }
            }
        });
}

/// A stream's thread: a frame at each frame time, or at each trigger, until `stop` is
/// cancelled, a trigger's channel closes, or the stream fails.
fn run(
    shared: Arc<Shared>,
    sink: Arc<dyn FrameSink>,
    pool: FramePool,
    stop: Cancel,
    triggers: Option<Receiver<()>>,
) {
    let clock = &*shared.clock;
    let mut next = clock.now();
    let mut dropped = 0;
    loop {
        let stall = lock(&shared.state).stall.clone();
        if let Some(wake) = stall {
            match shared.stalled(&wake, &stop) {
                // The stream takes up again from then, and loses nothing for the stall.
                Some(resumed) => next = resumed,
                None => break,
            }
            continue;
        }
        let config = lock(&shared.state).config.clone();
        let timing = match Timing::of(&shared.caps, &config) {
            Ok(timing) => timing,
            Err(e) => {
                fail(&shared, &e);
                break;
            }
        };
        let start = match &triggers {
            Some(triggers) => match triggers.recv() {
                Ok(()) if lock(&shared.state).stall.is_some() => continue,
                Ok(()) => clock.now(),
                Err(_) => break,
            },
            None => next,
        };
        // Told to stall before a frame has read out, it gives that frame no more than the
        // rest: a frame under way is not given either.
        let stalling = || lock(&shared.state).stall.is_some();
        if clock.wait_until(start, &stop).is_err() {
            break;
        }
        if stalling() {
            continue;
        }
        let first = shared.locate();
        if clock
            .wait_until(start.saturating_add(timing.span()), &stop)
            .is_err()
        {
            break;
        }
        if stalling() {
            continue;
        }
        let last = shared.locate();
        let (skip, lose) = {
            let mut s = lock(&shared.state);
            let lose = !s.disconnected && s.to_drop > 0;
            if lose {
                s.to_drop -= 1;
            }
            (s.disconnected, lose)
        };
        if !skip {
            let taken = if lose { None } else { pool.take().ok() };
            match taken {
                None => {
                    dropped += 1;
                    let reason = if lose {
                        DropReason::Missed
                    } else {
                        DropReason::NoBuffer
                    };
                    shared.lose(1, reason);
                }
                Some(buffer) => {
                    let taken = Taken {
                        seq: shared.next_seq(),
                        start,
                        first,
                        last,
                        dropped,
                    };
                    match shared.render(&config, &timing, buffer, &taken) {
                        Ok(frame) => {
                            dropped = 0;
                            // No frame reaches the sink once `stop` has returned, as it waits
                            // for this thread to end.
                            sink.deliver(frame);
                        }
                        Err(e) => {
                            fail(&shared, &e);
                            break;
                        }
                    }
                }
            }
        }
        if triggers.is_none() {
            next = start.saturating_add(timing.interval);
            // Fallen behind by whole frames: those frames are lost, and said to be.
            let late = clock
                .now()
                .saturating_since(next.saturating_add(timing.span()));
            let missed = (late.as_nanos() / timing.interval.as_nanos().max(1)) as u64;
            if missed > 0 && !skip {
                let behind = u32::try_from(missed).unwrap_or(u32::MAX);
                next = next.saturating_add(timing.interval.saturating_mul(behind));
                dropped += missed;
                shared.lose(missed, DropReason::Missed);
            }
        }
    }
    shared.events.emit(CameraEvent::Stopped);
}

/// The stream failed with `e`: said as an error.
fn fail(shared: &Shared, e: &Error) {
    shared.events.emit(CameraEvent::Error {
        kind: e.kind(),
        message: e.message().into(),
    });
}

impl VirtualCamera {
    /// A camera on `clock`, imaging through `rig`, as `settings` say. An
    /// [`InvalidArgument`](tetera_core::ErrorKind::InvalidArgument) error if they are settings
    /// it can't take, [`NotFound`](tetera_core::ErrorKind::NotFound) if the rig's light hasn't
    /// the channel it names, and the specimen's own errors if it can't be made.
    pub fn new(clock: Arc<dyn Clock>, rig: Rig, settings: &SimCameraSettings) -> Result<Self> {
        settings.check()?;
        if let Some((light, channel)) = &rig.light {
            light.capabilities().channel(channel)?;
        }
        let specimen = (settings.specimen.build())
            .map_err(|e| e.context("the simulated camera's specimen"))?;
        let caps = capabilities(settings);
        let config = caps.default_config();
        caps.layout(&config).map_err(|e| {
            e.context("the simulated camera's capabilities refuse their own default")
        })?;
        let state = State {
            config,
            seq: 0,
            pool: None,
            sim: Sim {
                specimen: Some(specimen),
                optics: settings.optics(),
                light: settings.light(),
                noise: settings.noise,
                focus_z: settings.focus_z_um,
            },
            seen: Seen::default(),
            to_drop: 0,
            disconnected: false,
            stall: None,
            stalled: false,
            lost: 0,
        };
        let made = clock.now();
        Ok(Self {
            shared: Arc::new(Shared {
                caps,
                sensor: (settings.width, settings.height),
                pitch: settings.pixel_um,
                seed: settings.seed,
                conditions: settings.conditions(),
                made,
                device: Id::new(),
                clock,
                rig,
                renderer: crate::gpu::renderer(),
                state: Mutex::new(state),
                events: Events::default(),
            }),
            stream: Mutex::new(None),
        })
    }

    /// The ID its frames carry.
    pub fn device(&self) -> Id<Device> {
        self.shared.device
    }

    /// Shows `fault`. A disconnection, or a return, is said once, as it changes.
    pub fn inject(&self, fault: CameraFault) {
        let shared = &self.shared;
        let mut s = lock(&shared.state);
        let was = s.disconnected;
        match fault {
            CameraFault::Stall => {
                s.stall.get_or_insert_with(Cancel::new);
            }
            CameraFault::Resume => {
                if let Some(wake) = s.stall.take() {
                    wake.cancel();
                }
            }
            CameraFault::DropFrames(n) => s.to_drop += n,
            CameraFault::Disconnect => s.disconnected = true,
            CameraFault::Reconnect => s.disconnected = false,
        }
        let now = s.disconnected;
        drop(s);
        let at = shared.clock.stamp();
        match (was, now) {
            (false, true) => shared.events.emit(CameraEvent::Disconnected {
                at,
                message: "the simulated camera was disconnected".into(),
            }),
            (true, false) => shared.events.emit(CameraEvent::Reconnected { at }),
            _ => {}
        }
    }

    /// Whether its stream has stalled: told to, it has stopped giving frames.
    pub fn is_stalled(&self) -> bool {
        lock(&self.shared.state).stalled
    }

    /// The frames its streams have lost since it was made.
    pub fn lost(&self) -> u64 {
        lock(&self.shared.state).lost
    }

    /// The specimen on the slide: none when the slide is off the stage.
    pub fn specimen(&self) -> Option<Arc<dyn Specimen>> {
        lock(&self.shared.state).sim.specimen.clone()
    }

    /// Puts `specimen` on the stage, or takes the slide off it, from the next frame.
    pub fn set_specimen(&self, specimen: Option<Arc<dyn Specimen>>) {
        lock(&self.shared.state).sim.specimen = specimen;
    }

    /// How noisy its sensor is, as a share of the model's read noise and dark current.
    pub fn noise(&self) -> f32 {
        lock(&self.shared.state).sim.noise
    }

    /// Makes its sensor `noise` as noisy as the model, from the next frame: from 0, for none
    /// but the light's own, to [`MOST_NOISE`].
    pub fn set_noise(&self, noise: f32) -> Result<()> {
        if !(0.0..=MOST_NOISE).contains(&noise) {
            return Err(Error::invalid_argument(format!(
                "a noise of {noise}: from 0 to {MOST_NOISE}"
            )));
        }
        lock(&self.shared.state).sim.noise = noise;
        Ok(())
    }

    /// When its frames' rows expose, as it is set.
    pub fn timing(&self) -> Result<Timing> {
        Timing::of(&self.shared.caps, &self.config())
    }

    /// The conditions it draws for calibration to find.
    pub fn conditions(&self) -> &Conditions {
        &self.shared.conditions
    }

    /// Its own objective and light, as its settings give them: what it images through and
    /// by where the instrument has none.
    pub fn own(&self) -> (Optics, Light) {
        let s = lock(&self.shared.state);
        (s.sim.optics, s.sim.light)
    }

    /// What a frame would truly see now, as it is set, where the stage is.
    pub fn truth(&self) -> Result<FieldTruth> {
        let shared = &self.shared;
        let config = self.config();
        let layout = shared.caps.layout(&config)?;
        let (stage, _) = shared.locate();
        let sim = lock(&shared.state).sim.clone();
        let optics = shared.optics(sim.optics);
        let centre = stage.xy();
        let framing = shared.framing(&config, &layout, centre)?;
        let through = optics.unwrap_or(sim.optics);
        let view = framing.view(&through);
        let (under, thickness, nuclei) = match &sim.specimen {
            Some(s) => {
                let nuclei = if framing.mount.is_upright() {
                    s.nuclei(&view.area())?
                } else {
                    // Those within the box the turned frame covers, and then within the frame.
                    let (x0, y0, x1, y1) = framing.bounds(&through);
                    let area = Area::new(PointUm::new(x0, y0), PointUm::new(x1, y1));
                    (s.nuclei(&area)?.into_iter())
                        .filter(|n| framing.holds(&through, n.centre.x, n.centre.y))
                        .collect()
                };
                (s.lower_face(centre), f64::from(s.thickness(centre)), nuclei)
            }
            None => (0.0, 0.0, Vec::new()),
        };
        let drift = shared.drift(shared.clock.now());
        Ok(FieldTruth {
            stage,
            view,
            mount: shared.conditions.mount,
            optics,
            focal_plane: stage.z.um() - sim.focus_z - drift,
            in_focus_z: sim.focus_z + drift + under + thickness / 2.0,
            focus_drift: drift,
            nuclei,
        })
    }

    fn connected(&self) -> Result<()> {
        if lock(&self.shared.state).disconnected {
            Err(Error::hardware("the camera is disconnected"))
        } else {
            Ok(())
        }
    }

    /// The pool for the current configuration, made on first use after the layout changes.
    fn pool(&self) -> Result<FramePool> {
        let mut s = lock(&self.shared.state);
        if s.pool.is_none() {
            let layout = self.shared.caps.layout(&s.config)?;
            s.pool = Some(FramePool::new(layout, POOL, &HostAllocator)?);
        }
        Ok(s.pool.clone().expect("made above"))
    }
}

impl Camera for VirtualCamera {
    fn capabilities(&self) -> CameraCapabilities {
        self.shared.caps.clone()
    }

    fn config(&self) -> CameraConfig {
        lock(&self.shared.state).config.clone()
    }

    fn configure(&self, config: &CameraConfig) -> Result<()> {
        let shared = &self.shared;
        shared.caps.check(config)?;
        self.connected()?;
        let applied = shared.caps.rounded(config);
        let streaming = self.is_streaming();
        {
            let mut s = lock(&shared.state);
            if streaming && !s.config.same_stream(&applied) {
                return Err(Error::busy(
                    "the camera is streaming; stop it to change its frames",
                ));
            }
            if !s.config.same_stream(&applied) {
                s.pool = None;
            }
            s.config = applied.clone();
        }
        shared
            .events
            .emit(CameraEvent::Configured { config: applied });
        Ok(())
    }

    fn start(&self, sink: Arc<dyn FrameSink>) -> Result<()> {
        self.connected()?;
        let mut stream = lock(&self.stream);
        if let Some(s) = stream.as_ref()
            && !s.thread.is_finished()
        {
            return Err(Error::busy("the camera is streaming already"));
        }
        if let Some(ended) = stream.take() {
            let _ = ended.thread.join();
        }
        let pool = self.pool()?;
        let stop = Cancel::new();
        let (triggers, wanted) = match self.config().trigger {
            Trigger::Software => {
                let (tx, rx) = channel();
                (Some(tx), Some(rx))
            }
            Trigger::FreeRun => (None, None),
            other => {
                return Err(Error::invalid_argument(format!(
                    "the simulated camera has no trigger {other:?}"
                )));
            }
        };
        // Said before the thread can say anything, so that a stream's events begin with it.
        self.shared.events.emit(CameraEvent::Started);
        let (shared, until) = (self.shared.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("simulated camera".into())
            .spawn(move || run(shared, sink, pool, until, wanted))
            .map_err(|e| {
                self.shared.events.emit(CameraEvent::Stopped);
                Error::internal(format!("the simulated camera's thread didn't start: {e}"))
            })?;
        *stream = Some(Stream {
            stop,
            triggers,
            thread,
        });
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        let Some(Stream {
            stop,
            triggers,
            thread,
        }) = lock(&self.stream).take()
        else {
            return Ok(());
        };
        stop.cancel();
        drop(triggers);
        thread
            .join()
            .map_err(|_| Error::internal("the simulated camera's thread panicked"))
    }

    fn is_streaming(&self) -> bool {
        lock(&self.stream)
            .as_ref()
            .is_some_and(|s| !s.thread.is_finished())
    }

    fn snap(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        self.connected()?;
        if self.is_streaming() {
            return Err(Error::busy("the camera is streaming; stop it to snap"));
        }
        let pool = self.pool()?;
        let buffer = pool.take()?;
        let config = self.config();
        let timing = Timing::of(&self.shared.caps, &config)?;
        let clock = &*self.shared.clock;
        let start = clock.now();
        let done = start.saturating_add(timing.span());
        let deadline = start.saturating_add(timeout);
        if done > deadline {
            clock.wait_until(deadline, cancel)?;
            return Err(Error::timeout(format!(
                "a frame that takes {:?} to expose and read out doesn't fit in a timeout of \
                 {timeout:?}",
                timing.span()
            )));
        }
        let first = self.shared.locate();
        clock.wait_until(done, cancel)?;
        let last = self.shared.locate();
        self.connected()?;
        let taken = Taken {
            seq: self.shared.next_seq(),
            start,
            first,
            last,
            dropped: 0,
        };
        self.shared.render(&config, &timing, buffer, &taken)
    }

    fn trigger(&self) -> Result<()> {
        self.connected()?;
        let stream = lock(&self.stream);
        let running = stream.as_ref().filter(|s| !s.thread.is_finished());
        match running.map(|s| &s.triggers) {
            Some(Some(triggers)) => triggers
                .send(())
                .map_err(|_| Error::hardware("the camera's stream has ended")),
            Some(None) => Err(Error::invalid_argument(
                "the camera isn't set to a software trigger",
            )),
            None => Err(Error::invalid_argument("the camera isn't streaming")),
        }
    }

    fn wait(&self, _timeout: Duration, _cancel: &Cancel) -> Result<CameraConfig> {
        self.connected()?;
        Ok(self.config())
    }

    fn features(&self) -> Vec<Feature> {
        Vec::new()
    }

    fn feature(&self, name: &str) -> Result<Value> {
        Feature::find(&[], name).map(|_| Value::Null)
    }

    fn set_feature(&self, name: &str, _value: &Value) -> Result<()> {
        Feature::find(&[], name).map(drop)
    }

    fn subscribe(&self) -> Receiver<CameraEvent> {
        self.shared.events.subscribe()
    }

    /// Itself, so that the simulation reaches [`VirtualCamera::inject`],
    /// [`VirtualCamera::truth`] and the specimen through the trait object.
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

impl Drop for VirtualCamera {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests;
