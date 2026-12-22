//! The fake camera (ADR-0008), with faults on demand: a small colour sensor whose frames
//! are a moving test pattern, from a pool of its own, on a thread of its own, paced and
//! timestamped by the [`Clock`] it is given, so a [`ManualClock`](tetera_core::ManualClock)
//! drives it frame by frame.

use crate::camera::{
    Auto, BinningMode, Camera, CameraCapabilities, CameraConfig, CameraEvent, CameraMode,
    DropReason, Feature, FeatureKind, FrameSink, ModeField, ModeFormat, RoiSteps, Stamps, Stepped,
    Trigger, WhiteBalance, WhiteBalanceRange,
};
use crate::event::Events;
use crate::span::Span;
use serde_json::{Value, json};
use std::any::Any;
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::frame::{BayerPattern, Binning, Device, HostAllocator, PixelFormat};
use tetera_core::{
    Cancel, Clock, Error, ErrorKind, Frame, FrameMut, FramePool, Id, MonoTime, Result, Timestamp,
};

/// A fault the fake camera shows when asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraFault {
    /// The next `configure` it would take fails, as a hardware error, and changes nothing.
    RefuseConfigure,
    /// The next `count` frames are lost, each said as [`DropReason::Missed`].
    DropFrames(u64),
    /// The stream fails: an error event, and it stops.
    FailStream,
    /// Gone: every call that needs it fails as a hardware error, and a stream delivers
    /// nothing, until it is back. Said as [`CameraEvent::Disconnected`].
    Disconnect,
    /// Back: a stream that ran delivers again. Said as [`CameraEvent::Reconnected`].
    Reconnect,
}

/// Buffers in the fake camera's pool.
pub const POOL: usize = 4;

/// Frames an automatic run `Once` takes to settle.
pub const SETTLE_FRAMES: u32 = 3;

/// The exposure its automatic exposure settles on, before rounding: what its scene needs.
pub const SCENE_EXPOSURE: Duration = Duration::from_millis(25);

/// The white balance its automatic white balance settles on, before rounding.
pub const SCENE_BALANCE: WhiteBalance = WhiteBalance {
    red: 1.6,
    green: 1.0,
    blue: 1.4,
};

/// The fake camera's state, shared with its stream's thread.
struct State {
    config: CameraConfig,
    seq: u64,
    to_drop: u64,
    refuse_configure: bool,
    fail_stream: bool,
    disconnected: bool,
    pool: Option<FramePool>,
    /// An automatic run `Once` under way: the frames it has left, and the token it cancels
    /// when it settles, which waits listen to.
    settling: Option<(u32, Cancel)>,
    features: BTreeMap<String, Value>,
}

struct Shared {
    caps: CameraCapabilities,
    features: Vec<Feature>,
    device: Id<Device>,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
    events: Events<CameraEvent>,
}

struct Stream {
    stop: Cancel,
    triggers: Option<Sender<()>>,
    thread: JoinHandle<()>,
}

/// A fake camera: the capabilities of a small 12-bit RGGB sensor with a binned mode and a
/// grey one, frames of a moving test pattern, and a few vendor features.
pub struct FakeCamera {
    shared: Arc<Shared>,
    stream: Mutex<Option<Stream>>,
}

impl std::fmt::Debug for FakeCamera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeCamera")
            .field("model", &self.shared.caps.model)
            .field("device", &self.shared.device)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stepped(min: f64, max: f64, step: Option<f64>) -> Stepped {
    Stepped {
        span: Span { min, max },
        step,
    }
}

/// What [`FakeCamera::new`] can do: a 640 × 480 12-bit RGGB sensor, its full mode at up to
/// `max_fps` frames a second and a binned mode at twice that, whose exposures come in
/// steps half as long, as a sensor read out in rows has them. Each setting the HAL models
/// is there: binning both ways, an ROI, a gain, a white balance, every automatic setting, a
/// frame rate and a software trigger. Change them, and give them to
/// [`FakeCamera::with_capabilities`], for a camera shaped as another is.
pub fn capabilities(max_fps: f64) -> CameraCapabilities {
    let rggb = BayerPattern::Rggb;
    let full = stepped(0.01, 2_000.0, Some(0.01));
    let binned = stepped(0.005, 1_000.0, Some(0.005));
    let format = |format, max_fps, exposure_ms| ModeFormat {
        format,
        max_fps,
        exposure_ms,
    };
    let raw12 = PixelFormat::Bayer16 {
        pattern: rggb,
        significant_bits: 12,
    };
    CameraCapabilities {
        model: "Tetera fake camera".into(),
        serial: Some("FAKE-0001".into()),
        modes: vec![
            CameraMode {
                id: 0,
                name: "full".into(),
                width: 640,
                height: 480,
                field: ModeField::Full,
                formats: vec![
                    format(raw12, max_fps, full),
                    format(PixelFormat::Bayer8 { pattern: rggb }, max_fps, full),
                ],
                pixel_um: Some(2.4),
            },
            CameraMode {
                id: 1,
                name: "binned".into(),
                width: 320,
                height: 240,
                field: ModeField::Binned {
                    binning: Binning { x: 2, y: 2 },
                },
                formats: vec![
                    format(raw12, max_fps * 2.0, binned),
                    format(PixelFormat::Mono8, max_fps * 2.0, binned),
                ],
                pixel_um: Some(4.8),
            },
        ],
        binnings: vec![Binning { x: 2, y: 2 }],
        binning_modes: vec![BinningMode::Sum, BinningMode::Average],
        roi: Some(RoiSteps {
            offset: (2, 2),
            size: (4, 2),
            min: (16, 8),
        }),
        exposure_auto: vec![Auto::Off, Auto::Once, Auto::Continuous],
        gain: Some(stepped(1.0, 16.0, Some(0.1))),
        white_balance: Some(WhiteBalanceRange {
            ratio: stepped(0.25, 4.0, Some(0.01)),
            auto: vec![Auto::Off, Auto::Once, Auto::Continuous],
        }),
        frame_rate: Some(stepped(0.1, max_fps * 2.0, None)),
        triggers: vec![Trigger::FreeRun, Trigger::Software],
        stamps: Stamps::Camera,
    }
}

fn features() -> Vec<(Feature, Value)> {
    let feature = |name: &str, label: &str, kind, writable, while_streaming| Feature {
        name: name.into(),
        label: label.into(),
        help: None,
        kind,
        writable,
        while_streaming,
    };
    vec![
        (
            feature(
                "TestPattern",
                "Test pattern",
                FeatureKind::Choice {
                    choices: vec!["Ramp".into(), "Flat".into()],
                },
                true,
                true,
            ),
            json!("Ramp"),
        ),
        (
            feature(
                "Gamma",
                "Gamma",
                FeatureKind::Number {
                    span: Span {
                        min: 0.25,
                        max: 4.0,
                    },
                    unit: None,
                },
                true,
                true,
            ),
            json!(1.0),
        ),
        (
            feature(
                "BlackLevel",
                "Black level",
                FeatureKind::Integer {
                    min: 0,
                    max: 255,
                    step: 1,
                },
                true,
                false,
            ),
            json!(0),
        ),
        (
            feature("Denoise", "Denoise", FeatureKind::Bool, true, true),
            json!(false),
        ),
        (
            feature(
                "DeviceUserID",
                "Its name",
                FeatureKind::Text { max_len: 32 },
                true,
                true,
            ),
            json!(""),
        ),
        (
            feature(
                "DeviceTemperature",
                "Sensor temperature",
                FeatureKind::Number {
                    span: Span {
                        min: -40.0,
                        max: 100.0,
                    },
                    unit: Some("°C".into()),
                },
                false,
                true,
            ),
            json!(21.5),
        ),
    ]
}

impl FakeCamera {
    /// A fake camera on `clock`, as [`capabilities`] gives it: its full mode at up to
    /// `max_fps` frames a second and its binned mode at twice that.
    pub fn new(clock: Arc<dyn Clock>, max_fps: f64) -> Self {
        Self::made(clock, capabilities(max_fps))
    }

    /// A fake camera on `clock` that can do what `caps` say, such as one without a gain or
    /// a trigger, as a driver's camera may be. It draws its test pattern in any of the
    /// formats; its automatic exposure settles on [`SCENE_EXPOSURE`] and its white balance
    /// on [`SCENE_BALANCE`], each rounded as `caps` round them. An
    /// [`ErrorKind::InvalidArgument`] error if the default configuration of `caps` is one
    /// they refuse, or lays out no frame.
    pub fn with_capabilities(clock: Arc<dyn Clock>, caps: CameraCapabilities) -> Result<Self> {
        let config = caps.default_config();
        caps.layout(&config)
            .map_err(|e| e.context("the fake camera's capabilities refuse their own default"))?;
        Ok(Self::made(clock, caps))
    }

    fn made(clock: Arc<dyn Clock>, caps: CameraCapabilities) -> Self {
        let (features, values): (Vec<_>, Vec<_>) = features().into_iter().unzip();
        let values = features
            .iter()
            .map(|f| f.name.clone())
            .zip(values)
            .collect();
        let state = State {
            config: caps.default_config(),
            seq: 0,
            to_drop: 0,
            refuse_configure: false,
            fail_stream: false,
            disconnected: false,
            pool: None,
            settling: None,
            features: values,
        };
        Self {
            shared: Arc::new(Shared {
                caps,
                features,
                device: Id::new(),
                clock,
                state: Mutex::new(state),
                events: Events::default(),
            }),
            stream: Mutex::new(None),
        }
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
            CameraFault::RefuseConfigure => s.refuse_configure = true,
            CameraFault::DropFrames(n) => s.to_drop += n,
            CameraFault::FailStream => s.fail_stream = true,
            CameraFault::Disconnect => s.disconnected = true,
            CameraFault::Reconnect => s.disconnected = false,
        }
        let now = s.disconnected;
        drop(s);
        let at = shared.clock.stamp();
        match (was, now) {
            (false, true) => shared.events.emit(CameraEvent::Disconnected {
                at,
                message: "the fake camera was disconnected".into(),
            }),
            (true, false) => shared.events.emit(CameraEvent::Reconnected { at }),
            _ => {}
        }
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

impl Shared {
    /// The frame exposed from `start` to `end`: drawn, and its metadata filled; then the
    /// automatic settings move on by a frame.
    fn finish(&self, mut frame: FrameMut, config: &CameraConfig, at: Exposure) -> Frame {
        let (seq, flat) = {
            let mut s = lock(&self.state);
            s.seq += 1;
            (s.seq - 1, s.features["TestPattern"] == "Flat")
        };
        let layout = *frame.layout();
        let bits = layout.format.significant_bits().unwrap_or(8);
        let max = (1u32 << bits) - 1;
        let wide = layout.format.bytes_per_sample() == 2;
        let data = frame.data_mut();
        for y in 0..layout.height {
            let row = &mut data[y as usize * layout.stride..][..layout.row_bytes()];
            for x in 0..layout.width {
                let v = if flat {
                    max / 2
                } else {
                    (x + y).wrapping_add(seq as u32).wrapping_mul(16) & max
                };
                if wide {
                    row[x as usize * 2..][..2].copy_from_slice(&(v as u16).to_le_bytes());
                } else {
                    row[x as usize] = v as u8;
                }
            }
        }
        let meta = frame.meta_mut();
        meta.seq = seq;
        meta.device = Some(self.device);
        meta.exposure_start = at.start;
        meta.exposure_end = at.end;
        meta.exposure = config.exposure;
        meta.gain = config.frame_gain();
        meta.roi = self.caps.sensor_region(config).unwrap_or_default();
        meta.binning = config.binning;
        meta.dropped_before = at.dropped;
        self.adjust();
        frame.freeze()
    }

    /// One frame's worth of the automatic settings: continuous ones take the scene's values;
    /// a run `Once` settles after [`SETTLE_FRAMES`], and says so.
    fn adjust(&self) {
        let mut s = lock(&self.state);
        let caps = &self.caps;
        let scene = caps.rounded(&CameraConfig {
            exposure: SCENE_EXPOSURE,
            white_balance: Some(SCENE_BALANCE),
            ..s.config.clone()
        });
        if s.config.exposure_auto == Auto::Continuous {
            s.config.exposure = scene.exposure;
        }
        if s.config.white_balance_auto == Auto::Continuous {
            s.config.white_balance = scene.white_balance;
        }
        let Some((left, done)) = s.settling.take() else {
            return;
        };
        if left > 1 {
            s.settling = Some((left - 1, done));
            return;
        }
        if s.config.exposure_auto == Auto::Once {
            s.config.exposure = scene.exposure;
            s.config.exposure_auto = Auto::Off;
        }
        if s.config.white_balance_auto == Auto::Once {
            s.config.white_balance = scene.white_balance;
            s.config.white_balance_auto = Auto::Off;
        }
        let config = s.config.clone();
        drop(s);
        self.events.emit(CameraEvent::Settled { config });
        done.cancel();
    }
}

/// When a frame was exposed, and what was lost before it.
struct Exposure {
    start: Timestamp,
    end: MonoTime,
    dropped: u64,
}

/// The exposure from `start` to `start + exposure`, its UTC reckoned from the clock now.
fn exposed(clock: &dyn Clock, start: MonoTime, exposure: Duration, dropped: u64) -> Exposure {
    let now = clock.stamp();
    Exposure {
        start: Timestamp {
            mono: start,
            utc: now.utc_at(start),
        },
        end: start.saturating_add(exposure),
        dropped,
    }
}

/// A stream's thread: a frame at each period, or at each trigger, until `stop` is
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
        let config = lock(&shared.state).config.clone();
        let start = match &triggers {
            Some(triggers) => match triggers.recv() {
                Ok(()) => clock.now(),
                Err(_) => break,
            },
            None => {
                let start = next;
                let period = shared.caps.frame_time(&config).unwrap_or(config.exposure);
                next = start.saturating_add(period.max(Duration::from_nanos(1)));
                start
            }
        };
        let end = start.saturating_add(config.exposure);
        if clock.wait_until(end, &stop).is_err() {
            break;
        }
        let (skip, lose, fail) = {
            let mut s = lock(&shared.state);
            let lose = !s.disconnected && s.to_drop > 0;
            if lose {
                s.to_drop -= 1;
                s.seq += 1;
            }
            let fail = !s.disconnected && std::mem::take(&mut s.fail_stream);
            (s.disconnected, lose, fail)
        };
        if fail {
            shared.events.emit(CameraEvent::Error {
                kind: ErrorKind::Hardware,
                message: "the camera's stream failed".into(),
            });
            break;
        }
        if skip {
            continue;
        }
        let taken = if lose { None } else { pool.take().ok() };
        let Some(buffer) = taken else {
            dropped += 1;
            let reason = if lose {
                DropReason::Missed
            } else {
                lock(&shared.state).seq += 1;
                DropReason::NoBuffer
            };
            shared
                .events
                .emit(CameraEvent::Dropped { count: 1, reason });
            continue;
        };
        let frame = shared.finish(
            buffer,
            &config,
            exposed(clock, start, config.exposure, dropped),
        );
        dropped = 0;
        // Looked at again, so that no frame is delivered once `stop` has returned.
        if stop.is_cancelled() {
            break;
        }
        sink.deliver(frame);
    }
    shared.events.emit(CameraEvent::Stopped);
}

impl Camera for FakeCamera {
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
            if std::mem::take(&mut s.refuse_configure) {
                return Err(Error::hardware("the camera refused its configuration"));
            }
            if !s.config.same_stream(&applied) {
                s.pool = None;
            }
            let once =
                applied.exposure_auto == Auto::Once || applied.white_balance_auto == Auto::Once;
            s.settling = match (once, s.settling.take()) {
                (true, Some((_, done))) => Some((SETTLE_FRAMES, done)),
                (true, None) => Some((SETTLE_FRAMES, Cancel::new())),
                (false, Some((_, done))) => {
                    done.cancel();
                    None
                }
                (false, None) => None,
            };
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
        };
        let (shared, until) = (self.shared.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("fake camera".into())
            .spawn(move || run(shared, sink, pool, until, wanted))
            .map_err(|e| Error::internal(format!("the fake camera's thread didn't start: {e}")))?;
        *stream = Some(Stream {
            stop,
            triggers,
            thread,
        });
        self.shared.events.emit(CameraEvent::Started);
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
            .map_err(|_| Error::internal("the fake camera's thread panicked"))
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
        let clock = &*self.shared.clock;
        let start = clock.now();
        let end = start.saturating_add(config.exposure);
        let deadline = start.saturating_add(timeout);
        if end > deadline {
            clock.wait_until(deadline, cancel)?;
            return Err(Error::timeout(format!(
                "a {:?} exposure doesn't fit in a timeout of {timeout:?}",
                config.exposure
            )));
        }
        clock.wait_until(end, cancel)?;
        self.connected()?;
        let at = exposed(clock, start, config.exposure, 0);
        Ok(self.shared.finish(buffer, &config, at))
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

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<CameraConfig> {
        self.connected()?;
        let settling = lock(&self.shared.state).settling.clone();
        let Some((_, done)) = settling else {
            return Ok(self.config());
        };
        let wake = Cancel::new();
        let woken = wake.clone();
        let _done = done.on_cancel(move || woken.cancel());
        let woken = wake.clone();
        let _cancelled = cancel.on_cancel(move || woken.cancel());
        let clock = &*self.shared.clock;
        let _ = clock.wait_until(clock.now().saturating_add(timeout), &wake);
        if done.is_cancelled() {
            Ok(self.config())
        } else if cancel.is_cancelled() {
            Err(Error::cancelled("the wait for the camera was cancelled"))
        } else {
            Err(Error::timeout(format!(
                "the camera's automatic settings didn't settle in {timeout:?}"
            )))
        }
    }

    fn features(&self) -> Vec<Feature> {
        self.shared.features.clone()
    }

    fn feature(&self, name: &str) -> Result<Value> {
        Feature::find(&self.shared.features, name)?;
        Ok(lock(&self.shared.state).features[name].clone())
    }

    fn set_feature(&self, name: &str, value: &Value) -> Result<()> {
        let feature = Feature::find(&self.shared.features, name)?;
        if !feature.writable {
            return Err(Error::invalid_argument(format!("{name} is read only")));
        }
        feature.check(value)?;
        self.connected()?;
        if !feature.while_streaming && self.is_streaming() {
            return Err(Error::busy(format!(
                "{name} can't be set while the camera streams"
            )));
        }
        let mut s = lock(&self.shared.state);
        s.features.insert(name.into(), value.clone());
        drop(s);
        let (name, value) = (name.into(), value.clone());
        self.shared
            .events
            .emit(CameraEvent::FeatureSet { name, value });
        Ok(())
    }

    fn subscribe(&self) -> Receiver<CameraEvent> {
        self.shared.events.subscribe()
    }

    /// Itself, so that a test reaches [`FakeCamera::inject`] through the trait object.
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

impl Drop for FakeCamera {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
