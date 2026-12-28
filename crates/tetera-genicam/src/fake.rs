//! [`FakeSdk`]: a GenICam SDK with a camera that isn't there, shaped as the cameras Tetera
//! drives show themselves, with every fault on demand, on any clock: the core's tests, and
//! the HAL's camera suite, run on it.
//!
//! Its camera has GenICam's standard features as a [`Shape`] gives them, with their ranges
//! hanging on one another as a camera's do: `Width`'s most on the binning and `OffsetX`, the
//! exposure's least on the bit depth, the frame rate's most on the exposure, and both on the
//! vendor feature `DeviceLinkThroughputLimit`, where the shape has it. The features that
//! change the stream's layout don't write while it grabs. It keeps nothing through its
//! power: what a camera would keep, it sets and runs as any other.
//!
//! Its stream is paced by its clock: frame `k` starts its exposure a frame time after frame
//! `k − 1`, and comes once it has been exposed and read out. On a
//! [`ManualClock`](tetera_core::ManualClock) a test moves time on, and each frame comes as
//! the clock reaches it.

use crate::pixels;
use crate::sdk::{
    CameraInfo, Deliver, Delivery, FeatureInfo, FeatureType, FeatureValue, GenicamDevice,
    GenicamSdk, Grabbed, Grabbing, Lost,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, MonoTime, Result};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a fake camera is like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    /// A colour camera with every standard feature: 640 × 480; `Mono8`, `Mono12`,
    /// `Mono12p`, `BayerRG8`, `BayerRG12`, `BayerRG12Packed`, `RGB8`, `BGR8` and a
    /// `YCbCr422_8` the core leaves alone; a gain in dB, a white balance, binning 1 to 4,
    /// summed or averaged, every automatic setting, a software trigger, timestamps in
    /// nanoseconds, as its SDK says, and a link throughput limit that writes while it
    /// streams.
    Full,
    /// As pylon's camera emulator: monochrome, `ExposureTimeAbs` beside `ExposureTime`, a
    /// `ResultingFrameRateAbs` that always reads 100, a frame rate held on from the start,
    /// acquisition in single frames from the start, no timestamps, and a string with no
    /// length the SDK says.
    Pylon,
    /// As Vimba X's simulated camera: colour as `BGR8` and the packed formats, no gain, no
    /// automatic settings, no binning, no white balance, an ROI in steps of 8 across and 2
    /// down, a frame rate that writes only while it is enabled, whose most hangs on the
    /// exposure, no `ResultingFrameRate`, timestamps in nanoseconds no feature says, and a
    /// link throughput limit that writes only while it doesn't stream, as an Alvium's.
    Vimba,
    /// As an older GigE Vision camera: `ExposureTimeAbs` alone, `BayerRG8`,
    /// `BayerRG12Packed` and `BGR8Packed`, a gain in its own units only, `BalanceRatioAbs`
    /// with no automatic white balance, the `Abs` frame rates, a tick of 125 MHz from
    /// `GevTimestampTickFrequency`, no binning, an acquisition-start trigger on from the
    /// start, and rows padded by two bytes.
    Old,
}

/// What goes wrong, on demand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The camera is unplugged: it leaves the SDK's list, every call to it fails, and its
    /// stream goes silent. The SDK says so if `said`.
    Unplug {
        /// Whether the SDK tells the core, as pylon's removal callback does.
        said: bool,
    },
    /// The camera is plugged in again, every feature at its default as it powers up.
    Replug,
    /// Its stream goes silent, as a stalled transport's does, until it is grabbed again.
    Silence,
    /// Its stream fails, and says so.
    FailStream,
    /// Its next grab is refused.
    RefuseGrab,
    /// Its next `n` frames come with parts missing.
    Incomplete(u32),
    /// `n` frames go missing before its next: their numbers are skipped.
    SkipIds(u64),
    /// Its next `n` frames come the wrong size.
    Malformed(u32),
    /// Its next frame comes this much late, its timestamp true.
    Late(Duration),
    /// Its frames are stamped 0 from now on, as pylon's emulator stamps its own.
    ZeroStamps,
    /// Its next `n` opens fail.
    FailOpen(u32),
    /// The next write to the feature named fails.
    FailSet(String),
    /// An automatic setting run `Once` never settles, as pylon's emulator's doesn't.
    NeverSettle,
    /// The SDK says, late, that the camera's first opening was lost: a removal callback
    /// that comes once the camera is open again.
    LateLoss,
}

/// How a shape's frames are stamped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ticks {
    /// Not at all.
    None,
    /// In ticks the SDK knows the rate of.
    Sdk(u64),
    /// In ticks `GevTimestampTickFrequency` gives the rate of.
    Feature(u64),
}

/// A vendor feature's type, its default, and whether it writes.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Int(i64, i64, i64, i64),
    Float(f64, f64, &'static str, f64),
    Choice(&'static [&'static str], &'static str),
    Bool(bool),
    Text(Option<usize>, &'static str),
    Command,
    Register,
}

#[derive(Debug, Clone, Copy)]
struct Vendor {
    name: &'static str,
    kind: Kind,
    writable: bool,
    /// Whether it doesn't write while the camera grabs.
    locked: bool,
    label: Option<&'static str>,
}

const fn vendor(name: &'static str, kind: Kind, writable: bool, locked: bool) -> Vendor {
    Vendor {
        name,
        kind,
        writable,
        locked,
        label: None,
    }
}

/// What a shape has.
#[derive(Debug)]
struct Spec {
    sdk: &'static str,
    model: &'static str,
    sensor: (i64, i64),
    min: (i64, i64),
    inc: (i64, i64),
    offset_inc: (i64, i64),
    formats: &'static [&'static str],
    format: &'static str,
    exposure: &'static str,
    alias: Option<&'static str>,
    raw_exposure: bool,
    /// The least exposure at 8 bits a sample, the most, and the step, in µs.
    exposure_us: (f64, f64, Option<f64>),
    exposure_default: f64,
    autos: &'static [&'static str],
    gain: Option<(&'static str, f64, f64)>,
    gain_raw: bool,
    balance: Option<(&'static str, f64, f64)>,
    balance_auto: bool,
    balance_raw: bool,
    binning: Option<(i64, &'static [&'static str])>,
    rate: (&'static str, f64, f64),
    rate_on: (bool, f64),
    rate_only_on: bool,
    resulting: Option<&'static str>,
    resulting_fixed: Option<f64>,
    ticks: Ticks,
    triggers: &'static [&'static str],
    start_trigger_on: bool,
    acquisition_mode: &'static str,
    padding: usize,
    readout: Option<Duration>,
    pixel_um: Option<f64>,
    reversed: bool,
    chunks: bool,
    vendor: &'static [Vendor],
}

const AUTOS: &[&str] = &["Off", "Once", "Continuous"];

static FULL: Spec = Spec {
    sdk: "the fake SDK",
    model: "Fake Full",
    sensor: (640, 480),
    min: (16, 8),
    inc: (4, 2),
    offset_inc: (4, 2),
    formats: &[
        "Mono8",
        "Mono12",
        "Mono12p",
        "BayerRG8",
        "BayerRG12",
        "BayerRG12Packed",
        "RGB8",
        "BGR8",
        "YCbCr422_8",
    ],
    format: "Mono8",
    exposure: "ExposureTime",
    alias: None,
    raw_exposure: false,
    exposure_us: (20.0, 10_000_000.0, Some(1.0)),
    exposure_default: 5_000.0,
    autos: AUTOS,
    gain: Some(("Gain", 0.0, 24.0)),
    gain_raw: false,
    balance: Some(("BalanceRatio", 0.25, 8.0)),
    balance_auto: true,
    balance_raw: false,
    binning: Some((4, &["Sum", "Average"])),
    rate: ("AcquisitionFrameRate", 0.1, 1_000.0),
    rate_on: (false, 100.0),
    rate_only_on: false,
    resulting: Some("ResultingFrameRate"),
    resulting_fixed: None,
    ticks: Ticks::Sdk(1_000_000_000),
    triggers: &["FrameStart", "AcquisitionStart"],
    start_trigger_on: false,
    acquisition_mode: "Continuous",
    padding: 0,
    readout: None,
    pixel_um: Some(3.45),
    reversed: true,
    chunks: true,
    vendor: &[
        Vendor {
            label: Some("Gamma correction"),
            ..vendor("Gamma", Kind::Float(0.25, 4.0, "", 1.0), true, false)
        },
        vendor("BlackLevel", Kind::Float(0.0, 32.0, "DN", 0.0), true, false),
        vendor(
            "DeviceTemperature",
            Kind::Float(-40.0, 120.0, "C", 41.5),
            false,
            false,
        ),
        vendor("DeviceUserID", Kind::Text(Some(16), ""), true, false),
        vendor("ImageFilename", Kind::Text(Some(64), ""), true, false),
        vendor(
            "UserSetDefault",
            Kind::Choice(&["Default", "UserSet1"], "Default"),
            true,
            false,
        ),
        vendor("DeviceLinkThroughputLimit", LINK_LIMIT, true, false),
        vendor(
            "DeviceFirmwareVersion",
            Kind::Text(None, "1.2.3"),
            false,
            false,
        ),
        vendor(
            "TestPattern",
            Kind::Choice(&["Off", "GreyDiagonalSawtooth8"], "Off"),
            true,
            true,
        ),
        vendor("LineInverter", Kind::Bool(false), true, false),
        vendor("DigitalShift", Kind::Int(0, 4, 1, 0), true, false),
        vendor("UserSetSave", Kind::Command, true, false),
        vendor("LUTValueAll", Kind::Register, true, false),
    ],
};

static PYLON: Spec = Spec {
    sdk: "the fake pylon",
    model: "Fake Pylon",
    sensor: (512, 384),
    min: (8, 8),
    inc: (8, 8),
    offset_inc: (8, 8),
    formats: &["Mono8", "Mono12", "Mono12p"],
    format: "Mono8",
    exposure: "ExposureTime",
    alias: Some("ExposureTimeAbs"),
    raw_exposure: false,
    exposure_us: (10.0, 1_000_000.0, None),
    exposure_default: 10_000.0,
    autos: AUTOS,
    gain: Some(("Gain", 0.0, 48.0)),
    gain_raw: false,
    balance: None,
    balance_auto: false,
    balance_raw: false,
    binning: Some((4, &["Sum", "Average"])),
    rate: ("AcquisitionFrameRate", 0.01, 5_000.0),
    rate_on: (true, 30.0),
    rate_only_on: false,
    resulting: Some("ResultingFrameRateAbs"),
    resulting_fixed: Some(100.0),
    ticks: Ticks::None,
    triggers: &["FrameStart", "AcquisitionStart"],
    start_trigger_on: false,
    acquisition_mode: "SingleFrame",
    padding: 0,
    readout: Some(Duration::from_millis(10)),
    pixel_um: None,
    reversed: false,
    chunks: false,
    vendor: &[
        vendor("Gamma", Kind::Float(0.0, 4.0, "", 1.0), true, false),
        vendor(
            "TestImageSelector",
            Kind::Choice(&["Off", "Testimage1", "Testimage2"], "Off"),
            true,
            true,
        ),
        vendor("DeviceUserID", Kind::Text(None, ""), true, false),
        vendor("ImageFilename", Kind::Text(None, ""), true, false),
    ],
};

static VIMBA: Spec = Spec {
    sdk: "the fake Vimba X",
    model: "Fake Vimba",
    sensor: (800, 600),
    min: (8, 8),
    inc: (8, 2),
    offset_inc: (8, 2),
    formats: &[
        "BGR8",
        "Mono8",
        "Mono10p",
        "Mono12p",
        "BayerGB8",
        "BayerGB12p",
    ],
    format: "BGR8",
    exposure: "ExposureTime",
    alias: None,
    raw_exposure: false,
    exposure_us: (30.0, 20_000_000.0, None),
    exposure_default: 15_000.0,
    autos: &[],
    gain: None,
    gain_raw: false,
    balance: None,
    balance_auto: false,
    balance_raw: false,
    binning: None,
    rate: ("AcquisitionFrameRate", 1.0, 2_000.0),
    rate_on: (false, 2_000.0),
    rate_only_on: true,
    resulting: None,
    resulting_fixed: None,
    ticks: Ticks::Sdk(1_000_000_000),
    triggers: &["FrameStart"],
    start_trigger_on: false,
    acquisition_mode: "Continuous",
    padding: 0,
    readout: None,
    pixel_um: Some(5.86),
    reversed: false,
    chunks: false,
    vendor: &[
        vendor(
            "DeviceTemperature",
            Kind::Float(-40.0, 120.0, "C", 36.0),
            false,
            false,
        ),
        vendor("DeviceUserID", Kind::Text(Some(32), "bench"), true, false),
        vendor("DeviceLinkThroughputLimit", LINK_LIMIT, true, true),
    ],
};

static OLD: Spec = Spec {
    sdk: "the fake GigE",
    model: "Fake Old",
    sensor: (656, 492),
    min: (2, 2),
    inc: (2, 2),
    offset_inc: (2, 2),
    formats: &["BayerRG8", "BayerRG12Packed", "BGR8Packed"],
    format: "BayerRG8",
    exposure: "ExposureTimeAbs",
    alias: None,
    raw_exposure: true,
    exposure_us: (35.0, 1_000_000.0, None),
    exposure_default: 3_000.0,
    autos: &["Off", "Once"],
    gain: None,
    gain_raw: true,
    balance: Some(("BalanceRatioAbs", 0.0, 3.98)),
    balance_auto: false,
    balance_raw: true,
    binning: None,
    rate: ("AcquisitionFrameRateAbs", 0.1, 500.0),
    rate_on: (false, 30.0),
    rate_only_on: false,
    resulting: Some("ResultingFrameRateAbs"),
    resulting_fixed: None,
    ticks: Ticks::Feature(125_000_000),
    triggers: &["AcquisitionStart", "FrameStart"],
    start_trigger_on: true,
    acquisition_mode: "Continuous",
    padding: 2,
    readout: None,
    pixel_um: None,
    reversed: false,
    chunks: false,
    vendor: &[
        vendor("BlackLevelRaw", Kind::Int(0, 255, 1, 32), true, false),
        vendor("DeviceUserID", Kind::Text(Some(16), "old"), true, false),
        vendor(
            "GevSCPSPacketSize",
            Kind::Int(576, 9000, 4, 1500),
            true,
            true,
        ),
    ],
};

fn spec(shape: Shape) -> &'static Spec {
    match shape {
        Shape::Full => &FULL,
        Shape::Pylon => &PYLON,
        Shape::Vimba => &VIMBA,
        Shape::Old => &OLD,
    }
}

/// The exposure a run of its automatic exposure settles on, and the white balance.
const SCENE_US: f64 = 25_000.0;
const SCENE_BALANCE: [f64; 3] = [1.6, 1.0, 1.4];
/// Frames a run `Once` takes to settle.
const SETTLES_AFTER: u32 = 3;
/// A row's readout, and the link's bytes a second.
const ROW_TIME: Duration = Duration::from_micros(5);
const LINK_BYTES: f64 = 100e6;
/// `DeviceLinkThroughputLimit`, in bytes a second: at its most, the link's own. Lower, it
/// slows each frame's readout, and so each format's fastest rate, and its least exposure
/// grows as much, as an Alvium 1800 U-507m's do (P2.26).
const LINK_LIMIT: Kind = Kind::Int(10_000_000, 100_000_000, 1_000_000, 100_000_000);
/// How far its tick counter had run when the fake was made: an hour.
const UPTIME_NS: u128 = 3_600_000_000_000;

/// Its features' values.
#[derive(Debug, Clone)]
struct Nodes {
    width: i64,
    height: i64,
    offset: (i64, i64),
    format: &'static str,
    binning: (i64, i64),
    binning_mode: (String, String),
    exposure_us: f64,
    exposure_auto: String,
    exposure_mode: String,
    gain: f64,
    gain_raw: i64,
    gain_auto: String,
    gain_selector: String,
    ratio: [f64; 3],
    selector: usize,
    balance_auto: String,
    rate: f64,
    rate_on: bool,
    trigger_selector: usize,
    trigger_on: Vec<bool>,
    trigger_source: Vec<String>,
    acquisition_mode: String,
    reverse: (bool, bool),
    chunks: bool,
    vendor: BTreeMap<&'static str, FeatureValue>,
}

impl Nodes {
    fn defaults(spec: &Spec) -> Self {
        let vendor = (spec.vendor.iter())
            .filter_map(|v| {
                let value = match v.kind {
                    Kind::Int(_, _, _, d) => FeatureValue::Integer(d),
                    Kind::Float(_, _, _, d) => FeatureValue::Float(d),
                    Kind::Choice(_, d) => FeatureValue::Enumeration(d.into()),
                    Kind::Bool(d) => FeatureValue::Boolean(d),
                    Kind::Text(_, d) => FeatureValue::Text(d.into()),
                    Kind::Command | Kind::Register => return None,
                };
                Some((v.name, value))
            })
            .collect();
        let triggers = spec.triggers.len();
        let mut trigger_on = vec![false; triggers];
        if spec.start_trigger_on
            && let Some(i) = spec.triggers.iter().position(|t| *t == "AcquisitionStart")
        {
            trigger_on[i] = true;
        }
        Self {
            width: spec.sensor.0,
            height: spec.sensor.1,
            offset: (0, 0),
            format: spec.format,
            binning: (1, 1),
            binning_mode: ("Sum".into(), "Sum".into()),
            exposure_us: spec.exposure_default,
            exposure_auto: "Off".into(),
            exposure_mode: "Timed".into(),
            gain: spec.gain.map_or(0.0, |(_, min, _)| min + 1.0),
            gain_raw: 100,
            gain_auto: "Off".into(),
            gain_selector: "All".into(),
            ratio: [1.2, 1.0, 1.5],
            selector: 0,
            balance_auto: "Off".into(),
            rate: spec.rate_on.1,
            rate_on: spec.rate_on.0,
            trigger_selector: 0,
            trigger_on,
            trigger_source: vec!["Line1".into(); triggers],
            acquisition_mode: spec.acquisition_mode.into(),
            reverse: (spec.reversed, false),
            chunks: spec.chunks,
            vendor,
        }
    }
}

/// Its faults, waiting to happen.
#[derive(Debug, Default)]
struct Faults {
    refuse_grab: bool,
    incomplete: u32,
    skip: u64,
    malformed: u32,
    late: Option<Duration>,
    zero_stamps: bool,
    fail_open: u32,
    fail_set: Vec<String>,
    never_settle: bool,
}

/// A grab under way, as its thread and its stopper share it.
struct Run {
    /// Which plugging of the camera it grabs from.
    plug: u64,
    t0: MonoTime,
    state: Mutex<RunState>,
    stopped: Condvar,
}

#[derive(Default)]
struct RunState {
    stopped: bool,
    silenced: bool,
    failed: bool,
    /// The token its thread's wait on the clock listens to, cancelled to nudge it.
    nudge: Cancel,
    sent: u64,
    /// How late the frame on its way comes.
    late: Duration,
}

impl Run {
    /// The token its next wait on the clock listens to, and how late its frame comes;
    /// `None` once it needs no wait, stopped or failed. Read together, so that a stop, a
    /// failure or a nudge after this is heard by the wait.
    fn arm(&self) -> Option<(Cancel, Duration)> {
        let state = lock(&self.state);
        (!state.stopped && !state.failed).then(|| (state.nudge.clone(), state.late))
    }

    fn nudge(&self) {
        let mut state = lock(&self.state);
        state.nudge.cancel();
        state.nudge = Cancel::new();
        self.stopped.notify_all();
    }

    fn is_stopped(&self) -> bool {
        lock(&self.state).stopped
    }

    fn late(&self) -> Duration {
        lock(&self.state).late
    }

    /// Waits, not on the clock, until it is stopped.
    fn hold(&self) {
        let mut state = lock(&self.state);
        while !state.stopped {
            state = (self.stopped.wait(state)).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The grab under way, from the camera's side.
struct Grab {
    run: Arc<Run>,
    triggers: Sender<MonoTime>,
}

/// The camera, as the fake has it.
struct Cam {
    spec: &'static Spec,
    plugged: bool,
    plug: u64,
    /// The handle that holds it open, if one does.
    held: Option<u64>,
    handles: u64,
    nodes: Nodes,
    faults: Faults,
    grab: Option<Grab>,
    lost: Option<Lost>,
    /// What the camera's first opening was given, to say it lost late.
    first_lost: Option<Lost>,
    opens: u64,
    listings: u64,
    writes: Vec<(String, FeatureValue)>,
    next_id: u64,
    /// Frames since each automatic setting was run `Once`.
    exposure_once: u32,
    balance_once: u32,
}

/// A frame's bytes, made once for a grab.
struct Picture {
    code: u32,
    width: u32,
    height: u32,
    padding: usize,
    data: Vec<u8>,
}

/// When a frame starts and comes.
#[derive(Debug, Clone, Copy)]
struct Plan {
    start: MonoTime,
    at: MonoTime,
}

/// What a due frame comes as.
enum Outcome {
    Frame {
        id: u64,
        timestamp: u64,
        complete: bool,
        malformed: bool,
    },
    Hold,
    Fail,
}

impl Cam {
    fn new(spec: &'static Spec) -> Self {
        Self {
            spec,
            plugged: true,
            plug: 1,
            held: None,
            handles: 0,
            nodes: Nodes::defaults(spec),
            faults: Faults::default(),
            grab: None,
            lost: None,
            first_lost: None,
            opens: 0,
            listings: 0,
            writes: Vec::new(),
            next_id: 1,
            exposure_once: 0,
            balance_once: 0,
        }
    }

    fn grabbing(&self) -> bool {
        self.grab.is_some()
    }

    fn wire(&self) -> Option<&'static pixels::WireFormat> {
        pixels::by_name(self.nodes.format)
    }

    /// The bits of each sample in the format now.
    fn sample_bits(&self) -> u32 {
        self.wire()
            .and_then(|w| w.format.significant_bits())
            .map_or(8, u32::from)
    }

    fn width_max(&self) -> i64 {
        self.spec.sensor.0 / self.nodes.binning.0
    }

    fn height_max(&self) -> i64 {
        self.spec.sensor.1 / self.nodes.binning.1
    }

    /// The most of a size that comes in steps of `inc` from `min`, within `room`.
    fn most(min: i64, inc: i64, room: i64) -> i64 {
        if room < min {
            min
        } else {
            min + (room - min) / inc * inc
        }
    }

    fn exposure_range(&self) -> (f64, f64, Option<f64>) {
        let (least, most, inc) = self.spec.exposure_us;
        let least = if self.sample_bits() > 8 {
            least * 1.5
        } else {
            least
        };
        let slowed = (LINK_BYTES / self.link_bytes()).max(1.0);
        ((least * slowed).min(most), most, inc)
    }

    /// The link's bytes a second, as its throughput limit has it, if it has one.
    fn link_bytes(&self) -> f64 {
        match self.nodes.vendor.get("DeviceLinkThroughputLimit") {
            Some(FeatureValue::Integer(limit)) if *limit > 0 => *limit as f64,
            _ => LINK_BYTES,
        }
    }

    fn payload(&self) -> i64 {
        let bits = self.wire().map_or(16, |w| w.bits());
        let row = (self.nodes.width as usize * bits as usize).div_ceil(8) + self.spec.padding;
        row as i64 * self.nodes.height
    }

    fn readout(&self) -> Duration {
        self.spec.readout.unwrap_or_else(|| {
            let rows = ROW_TIME.saturating_mul(self.nodes.height as u32);
            let link = Duration::from_secs_f64(self.payload() as f64 / self.link_bytes());
            rows.max(link)
        })
    }

    fn rate_most(&self) -> f64 {
        let (_, _, most) = self.spec.rate;
        if self.spec.rate_only_on {
            let exposed = 1e6 / self.nodes.exposure_us.max(1.0);
            let read = 1.0 / self.readout().as_secs_f64();
            most.min(exposed).min(read)
        } else {
            most
        }
    }

    fn exposure(&self) -> Duration {
        Duration::from_secs_f64(self.nodes.exposure_us / 1e6)
    }

    /// The time from a frame's start to the next's.
    fn period(&self) -> Duration {
        let mut period = self.exposure().max(self.readout());
        if self.nodes.rate_on {
            let rate = self.nodes.rate.min(self.rate_most()).max(1e-3);
            period = period.max(Duration::from_secs_f64(1.0 / rate));
        }
        period
    }

    fn resulting(&self) -> f64 {
        (self.spec.resulting_fixed).unwrap_or_else(|| 1.0 / self.period().as_secs_f64())
    }

    fn trigger_index(&self, name: &str) -> Option<usize> {
        self.spec.triggers.iter().position(|t| *t == name)
    }

    /// Whether its frames wait for a software trigger.
    fn software_triggered(&self) -> bool {
        self.trigger_index("FrameStart")
            .is_some_and(|i| self.nodes.trigger_on[i] && self.nodes.trigger_source[i] == "Software")
    }

    /// Whether its acquisition waits for a trigger that never comes.
    fn start_held(&self) -> bool {
        (self.trigger_index("AcquisitionStart")).is_some_and(|i| self.nodes.trigger_on[i])
    }

    /// The names of its features, in its order.
    fn names(&self) -> Vec<&'static str> {
        let s = self.spec;
        let mut names = vec![
            "DeviceVendorName",
            "DeviceModelName",
            "Width",
            "Height",
            "OffsetX",
            "OffsetY",
            "WidthMax",
            "HeightMax",
            "SensorWidth",
            "SensorHeight",
            "PixelFormat",
            "PayloadSize",
            "ReverseX",
            "ReverseY",
        ];
        if s.binning.is_some() {
            names.extend([
                "BinningHorizontal",
                "BinningVertical",
                "BinningHorizontalMode",
                "BinningVerticalMode",
            ]);
        }
        names.extend([s.exposure, "ExposureMode"]);
        names.extend(s.alias);
        if s.raw_exposure {
            names.push("ExposureTimeRaw");
        }
        if !s.autos.is_empty() {
            names.push("ExposureAuto");
        }
        if let Some((gain, _, _)) = s.gain {
            names.extend([gain, "GainAuto", "GainSelector"]);
        }
        if s.gain_raw {
            names.extend(["GainRaw", "GainSelector"]);
        }
        if let Some((ratio, _, _)) = s.balance {
            names.extend(["BalanceRatioSelector", ratio]);
            if s.balance_auto {
                names.push("BalanceWhiteAuto");
            }
            if s.balance_raw {
                names.push("BalanceRatioRaw");
            }
        }
        names.extend([
            "AcquisitionMode",
            "AcquisitionStart",
            "AcquisitionStop",
            s.rate.0,
            "AcquisitionFrameRateEnable",
        ]);
        names.extend(s.resulting);
        names.extend([
            "TriggerSelector",
            "TriggerMode",
            "TriggerSource",
            "TriggerSoftware",
            "ChunkModeActive",
        ]);
        if let Ticks::Feature(_) = s.ticks {
            names.push("GevTimestampTickFrequency");
        }
        if s.pixel_um.is_some() {
            names.push("SensorPixelWidth");
        }
        names.extend(s.vendor.iter().map(|v| v.name));
        names
    }

    fn has(&self, name: &str) -> bool {
        self.names().contains(&name)
    }

    fn vendor_spec(&self, name: &str) -> Option<&'static Vendor> {
        self.spec.vendor.iter().find(|v| v.name == name)
    }

    /// The feature `name` as it is now.
    fn describe(&self, name: &str) -> Option<FeatureInfo> {
        if !self.has(name) {
            return None;
        }
        let s = self.spec;
        let n = &self.nodes;
        let free = !self.grabbing();
        let int = |min: i64, max: i64, inc: i64| FeatureType::Integer { min, max, inc };
        let float = |min: f64, max: f64, unit: &str| FeatureType::Float {
            min,
            max,
            inc: None,
            unit: unit.into(),
        };
        let choices = |c: &[&str]| FeatureType::Enumeration {
            choices: c.iter().map(|c| (*c).to_owned()).collect(),
        };
        let text = |max_len| FeatureType::Text { max_len };
        let (kind, writable) = match name {
            "DeviceVendorName" | "DeviceModelName" => (text(Some(64)), false),
            "Width" => {
                let room = self.width_max() - n.offset.0;
                (
                    int(s.min.0, Self::most(s.min.0, s.inc.0, room), s.inc.0),
                    free,
                )
            }
            "Height" => {
                let room = self.height_max() - n.offset.1;
                (
                    int(s.min.1, Self::most(s.min.1, s.inc.1, room), s.inc.1),
                    free,
                )
            }
            "OffsetX" => {
                let room = (self.width_max() - n.width).max(0);
                (
                    int(0, room / s.offset_inc.0 * s.offset_inc.0, s.offset_inc.0),
                    free,
                )
            }
            "OffsetY" => {
                let room = (self.height_max() - n.height).max(0);
                (
                    int(0, room / s.offset_inc.1 * s.offset_inc.1, s.offset_inc.1),
                    free,
                )
            }
            "WidthMax" => (int(s.min.0, s.sensor.0, 1), false),
            "HeightMax" => (int(s.min.1, s.sensor.1, 1), false),
            "SensorWidth" => (int(s.sensor.0, s.sensor.0, 1), false),
            "SensorHeight" => (int(s.sensor.1, s.sensor.1, 1), false),
            "PixelFormat" => (choices(s.formats), free),
            "PayloadSize" => (int(0, i64::MAX, 1), false),
            "ReverseX" | "ReverseY" | "ChunkModeActive" => (FeatureType::Boolean, free),
            "BinningHorizontal" | "BinningVertical" => {
                let most = s.binning.map_or(1, |(most, _)| most);
                (int(1, most, 1), free)
            }
            "BinningHorizontalMode" | "BinningVerticalMode" => {
                (choices(s.binning.map_or(&[][..], |(_, modes)| modes)), free)
            }
            "ExposureMode" => (choices(&["Timed"]), free),
            "ExposureAuto" => (choices(s.autos), true),
            "ExposureTimeRaw" => {
                let (least, most, _) = self.exposure_range();
                (
                    int(least.ceil() as i64, most as i64, 1),
                    n.exposure_auto == "Off",
                )
            }
            "GainAuto" => (choices(AUTOS), true),
            "GainSelector" => (choices(&["All"]), true),
            "GainRaw" => (int(0, 500, 1), n.gain_auto == "Off"),
            "BalanceRatioSelector" => (choices(&["Red", "Green", "Blue"]), true),
            "BalanceWhiteAuto" => (choices(AUTOS), true),
            "BalanceRatioRaw" => (int(0, 255, 1), n.balance_auto == "Off"),
            "AcquisitionMode" => (choices(&["Continuous", "SingleFrame", "MultiFrame"]), free),
            "AcquisitionStart" | "AcquisitionStop" | "TriggerSoftware" => {
                (FeatureType::Command, true)
            }
            "AcquisitionFrameRateEnable" => (FeatureType::Boolean, true),
            "TriggerSelector" => (choices(s.triggers), true),
            "TriggerMode" => (choices(&["Off", "On"]), free),
            "TriggerSource" => (choices(&["Line1", "Software"]), free),
            "GevTimestampTickFrequency" => {
                let Ticks::Feature(hz) = s.ticks else {
                    return None;
                };
                (int(hz as i64, hz as i64, 1), false)
            }
            "SensorPixelWidth" => (float(0.0, 100.0, "um"), false),
            _ if name == s.exposure || Some(name) == s.alias => {
                let (least, most, inc) = self.exposure_range();
                let kind = FeatureType::Float {
                    min: least,
                    max: most,
                    inc,
                    unit: "us".into(),
                };
                (kind, n.exposure_auto == "Off")
            }
            _ if s.gain.is_some_and(|(g, _, _)| g == name) => {
                let (_, min, max) = s.gain.unwrap_or_default();
                (float(min, max, "dB"), n.gain_auto == "Off")
            }
            _ if s.balance.is_some_and(|(r, _, _)| r == name) => {
                let (_, min, max) = s.balance.unwrap_or_default();
                (float(min, max, ""), n.balance_auto == "Off")
            }
            _ if name == s.rate.0 => {
                let (_, min, _) = s.rate;
                let writable = !s.rate_only_on || n.rate_on;
                (float(min, self.rate_most(), "Hz"), writable)
            }
            _ if s.resulting == Some(name) => (float(0.0, 1e6, "Hz"), false),
            _ => {
                let v = self.vendor_spec(name)?;
                let kind = match v.kind {
                    Kind::Int(min, max, inc, _) => int(min, max, inc),
                    Kind::Float(min, max, unit, _) => float(min, max, unit),
                    Kind::Choice(c, _) => choices(c),
                    Kind::Bool(_) => FeatureType::Boolean,
                    Kind::Text(max_len, _) => text(max_len),
                    Kind::Command => FeatureType::Command,
                    Kind::Register => FeatureType::Other("Register".into()),
                };
                let info = FeatureInfo {
                    name: name.into(),
                    readable: !matches!(v.kind, Kind::Command | Kind::Register),
                    writable: v.writable && (free || !v.locked),
                    label: v.label.map(str::to_owned),
                    help: Some(format!("The fake's {name}.")),
                    kind,
                };
                return Some(info);
            }
        };
        let readable = !matches!(kind, FeatureType::Command);
        Some(FeatureInfo {
            name: name.into(),
            kind,
            readable,
            writable,
            label: None,
            help: None,
        })
    }

    fn get(&self, name: &str) -> Option<FeatureValue> {
        use FeatureValue::{Boolean, Enumeration, Float, Integer, Text};
        let s = self.spec;
        let n = &self.nodes;
        let e = |v: &str| Enumeration(v.to_owned());
        let trigger = n.trigger_selector;
        Some(match name {
            "DeviceVendorName" => Text("Tetera".into()),
            "DeviceModelName" => Text(s.model.into()),
            "Width" => Integer(n.width),
            "Height" => Integer(n.height),
            "OffsetX" => Integer(n.offset.0),
            "OffsetY" => Integer(n.offset.1),
            "WidthMax" => Integer(self.width_max()),
            "HeightMax" => Integer(self.height_max()),
            "SensorWidth" => Integer(s.sensor.0),
            "SensorHeight" => Integer(s.sensor.1),
            "PixelFormat" => e(n.format),
            "PayloadSize" => Integer(self.payload()),
            "ReverseX" => Boolean(n.reverse.0),
            "ReverseY" => Boolean(n.reverse.1),
            "ChunkModeActive" => Boolean(n.chunks),
            "BinningHorizontal" => Integer(n.binning.0),
            "BinningVertical" => Integer(n.binning.1),
            "BinningHorizontalMode" => e(&n.binning_mode.0),
            "BinningVerticalMode" => e(&n.binning_mode.1),
            "ExposureMode" => e(&n.exposure_mode),
            "ExposureAuto" => e(&n.exposure_auto),
            "ExposureTimeRaw" => Integer(n.exposure_us.round() as i64),
            "GainAuto" => e(&n.gain_auto),
            "GainSelector" => e(&n.gain_selector),
            "GainRaw" => Integer(n.gain_raw),
            "BalanceRatioSelector" => e(["Red", "Green", "Blue"][n.selector]),
            "BalanceWhiteAuto" => e(&n.balance_auto),
            "BalanceRatioRaw" => Integer((n.ratio[n.selector] * 64.0).round() as i64),
            "AcquisitionMode" => e(&n.acquisition_mode),
            "AcquisitionFrameRateEnable" => Boolean(n.rate_on),
            "TriggerSelector" => e(s.triggers[trigger]),
            "TriggerMode" => e(if n.trigger_on[trigger] { "On" } else { "Off" }),
            "TriggerSource" => e(&n.trigger_source[trigger]),
            "GevTimestampTickFrequency" => match s.ticks {
                Ticks::Feature(hz) => Integer(hz as i64),
                _ => return None,
            },
            "SensorPixelWidth" => Float(s.pixel_um?),
            _ if name == s.exposure || Some(name) == s.alias => Float(n.exposure_us),
            _ if s.gain.is_some_and(|(g, _, _)| g == name) => Float(n.gain),
            _ if s.balance.is_some_and(|(r, _, _)| r == name) => Float(n.ratio[n.selector]),
            _ if name == s.rate.0 => Float(n.rate.min(self.rate_most())),
            _ if s.resulting == Some(name) => Float(self.resulting()),
            _ => return n.vendor.get(name).cloned(),
        })
    }

    /// Checks `value` against what `name` takes now, as GenICam does: a float on a step
    /// is rounded to it.
    fn check(&self, name: &str, value: &FeatureValue) -> Result<FeatureValue> {
        let info = (self.describe(name))
            .ok_or_else(|| Error::hardware(format!("the camera has no feature {name}")))?;
        if !info.writable {
            return Err(Error::hardware(format!("{name} isn't writable now")));
        }
        let wrong = || Error::hardware(format!("{name} doesn't take {value}"));
        Ok(match (&info.kind, value) {
            (FeatureType::Integer { min, max, inc }, FeatureValue::Integer(v)) => {
                if v < min || v > max || (v - min) % inc != 0 {
                    return Err(Error::hardware(format!(
                        "{name} takes {min} to {max} in steps of {inc}, not {v}"
                    )));
                }
                value.clone()
            }
            (FeatureType::Float { min, max, inc, .. }, value) => {
                let v = value.as_f64().ok_or_else(wrong)?;
                if !v.is_finite() || v < *min || v > *max {
                    return Err(Error::hardware(format!(
                        "{name} takes {min} to {max}, not {v}"
                    )));
                }
                let v = match inc {
                    Some(inc) => (min + ((v - min) / inc).round() * inc).min(*max),
                    None => v,
                };
                FeatureValue::Float(v)
            }
            (FeatureType::Enumeration { choices }, FeatureValue::Enumeration(v)) => {
                if !choices.contains(v) {
                    return Err(Error::hardware(format!(
                        "{name} takes {}, not {v}",
                        choices.join(", ")
                    )));
                }
                value.clone()
            }
            (FeatureType::Boolean, FeatureValue::Boolean(_)) => value.clone(),
            (FeatureType::Text { max_len }, FeatureValue::Text(v)) => {
                if max_len.is_some_and(|most| v.chars().count() > most) {
                    return Err(wrong());
                }
                value.clone()
            }
            _ => return Err(wrong()),
        })
    }

    /// Sets `name` to `value`, checked.
    fn apply(&mut self, name: &str, value: FeatureValue) {
        let s = self.spec;
        let int = value.as_i64().unwrap_or(0);
        let float = value.as_f64().unwrap_or(0.0);
        let text = value.as_str().unwrap_or("").to_owned();
        let on = value == FeatureValue::Boolean(true);
        let n = &mut self.nodes;
        match name {
            "Width" => n.width = int,
            "Height" => n.height = int,
            "OffsetX" => n.offset.0 = int,
            "OffsetY" => n.offset.1 = int,
            "PixelFormat" => {
                if let Some(format) = s.formats.iter().find(|f| **f == text) {
                    n.format = format;
                }
            }
            "ReverseX" => n.reverse.0 = on,
            "ReverseY" => n.reverse.1 = on,
            "ChunkModeActive" => n.chunks = on,
            "BinningHorizontal" | "BinningVertical" => {
                if name == "BinningHorizontal" {
                    n.binning.0 = int;
                } else {
                    n.binning.1 = int;
                }
                // The size shrinks to what the binned sensor holds, from no offset.
                n.offset = (0, 0);
                let (wmax, hmax) = (s.sensor.0 / n.binning.0, s.sensor.1 / n.binning.1);
                n.width = n.width.min(Self::most(s.min.0, s.inc.0, wmax));
                n.height = n.height.min(Self::most(s.min.1, s.inc.1, hmax));
            }
            "BinningHorizontalMode" => n.binning_mode.0 = text,
            "BinningVerticalMode" => n.binning_mode.1 = text,
            "ExposureMode" => n.exposure_mode = text,
            "ExposureAuto" => {
                if text == "Once" {
                    self.exposure_once = 0;
                }
                n.exposure_auto = text;
            }
            "ExposureTimeRaw" => n.exposure_us = int as f64,
            "GainAuto" => n.gain_auto = text,
            "GainSelector" => n.gain_selector = text,
            "GainRaw" => n.gain_raw = int,
            "BalanceRatioSelector" => {
                n.selector = ["Red", "Green", "Blue"]
                    .iter()
                    .position(|c| *c == text)
                    .unwrap_or(0);
            }
            "BalanceWhiteAuto" => {
                if text == "Once" {
                    self.balance_once = 0;
                }
                n.balance_auto = text;
            }
            "BalanceRatioRaw" => n.ratio[n.selector] = int as f64 / 64.0,
            "AcquisitionMode" => n.acquisition_mode = text,
            "AcquisitionFrameRateEnable" => n.rate_on = on,
            "TriggerSelector" => {
                n.trigger_selector = s.triggers.iter().position(|t| *t == text).unwrap_or(0);
            }
            "TriggerMode" => n.trigger_on[n.trigger_selector] = text == "On",
            "TriggerSource" => n.trigger_source[n.trigger_selector] = text,
            _ if name == s.exposure || Some(name) == s.alias => n.exposure_us = float,
            _ if s.gain.is_some_and(|(g, _, _)| g == name) => n.gain = float,
            _ if s.balance.is_some_and(|(r, _, _)| r == name) => n.ratio[n.selector] = float,
            _ if name == s.rate.0 => n.rate = float,
            _ => {
                if let Some(v) = s.vendor.iter().find(|v| v.name == name) {
                    n.vendor.insert(v.name, value);
                }
            }
        }
        if name == "DeviceLinkThroughputLimit" {
            // The exposure is kept within what the link takes now.
            let (least, most, _) = self.exposure_range();
            self.nodes.exposure_us = self.nodes.exposure_us.clamp(least, most);
        }
    }

    /// The bytes of a frame as the camera is set now.
    fn picture(&self) -> Picture {
        let n = &self.nodes;
        let (width, height) = (n.width as u32, n.height as u32);
        let padding = self.spec.padding;
        let Some(wire) = self.wire() else {
            // A format the core leaves alone: two bytes a pixel, none of them meant.
            let row = width as usize * 2 + padding;
            return Picture {
                code: 0x0210_0032,
                width,
                height,
                padding,
                data: vec![0; row * height as usize],
            };
        };
        let format = wire.format;
        let samples = format.samples_per_pixel();
        let bytes = format.bytes_per_sample();
        let most = (1u32 << format.significant_bits().unwrap_or(16).min(16)) - 1;
        let row = wire.row_bytes(width);
        let mut data = Vec::with_capacity((row + padding) * height as usize);
        for j in 0..height {
            let values: Vec<u16> = (0..width)
                .flat_map(|i| {
                    let (x, y) = sensor_site(n, i, j);
                    (0..samples).map(move |c| pattern(x, y, c) & most as u16)
                })
                .collect();
            let mut packed = pixels::pack_row(wire.wire, &values, bytes);
            packed.resize(row, 0);
            data.extend_from_slice(&packed);
            data.extend(std::iter::repeat_n(0xEE, padding));
        }
        Picture {
            code: wire.code,
            width,
            height,
            padding,
            data,
        }
    }

    /// Whether a grab of `run` holds its frames back, or fails.
    fn holds(&self, run: &Run) -> Option<Outcome> {
        let state = lock(&run.state);
        if state.failed {
            Some(Outcome::Fail)
        } else if !self.plugged
            || self.plug != run.plug
            || state.silenced
            || self.start_held()
            || (self.nodes.acquisition_mode == "SingleFrame" && state.sent >= 1)
        {
            Some(Outcome::Hold)
        } else {
            None
        }
    }

    /// The frame due of `run`, which started at `start`: its automatic settings stepped
    /// on, its number and its stamp, as its faults say.
    fn send(&mut self, run: &Run, start: MonoTime) -> Outcome {
        if let Some(outcome) = self.holds(run) {
            return outcome;
        }
        self.settle();
        let f = &mut self.faults;
        self.next_id += std::mem::take(&mut f.skip);
        let id = self.next_id;
        self.next_id += 1;
        let complete = !take_one(&mut f.incomplete);
        let malformed = take_one(&mut f.malformed);
        let timestamp = match self.spec.ticks {
            Ticks::None => 0,
            _ if f.zero_stamps => 0,
            Ticks::Sdk(hz) | Ticks::Feature(hz) => {
                let ns = u128::from(start.0) + UPTIME_NS;
                u64::try_from(ns * u128::from(hz) / 1_000_000_000).unwrap_or(u64::MAX)
            }
        };
        {
            let mut state = lock(&run.state);
            state.sent += 1;
            state.late = Duration::ZERO;
        }
        Outcome::Frame {
            id,
            timestamp,
            complete,
            malformed,
        }
    }

    /// A frame's step of the automatic settings: a run `Once` settles after a few frames,
    /// unless it never does, and a continuous one follows the scene.
    fn settle(&mut self) {
        let never = self.faults.never_settle;
        let (least, most, _) = self.exposure_range();
        let n = &mut self.nodes;
        match n.exposure_auto.as_str() {
            "Once" => {
                self.exposure_once += 1;
                if self.exposure_once >= SETTLES_AFTER && !never {
                    n.exposure_us = SCENE_US.clamp(least, most);
                    n.exposure_auto = "Off".into();
                }
            }
            "Continuous" => n.exposure_us = SCENE_US.clamp(least, most),
            _ => {}
        }
        let (lo, hi) = self.spec.balance.map_or((0.0, 8.0), |(_, lo, hi)| (lo, hi));
        let balanced = SCENE_BALANCE.map(|r| r.clamp(lo, hi));
        match n.balance_auto.as_str() {
            "Once" => {
                self.balance_once += 1;
                if self.balance_once >= SETTLES_AFTER && !never {
                    n.ratio = balanced;
                    n.balance_auto = "Off".into();
                }
            }
            "Continuous" => n.ratio = balanced,
            _ => {}
        }
    }
}

fn take_one(count: &mut u32) -> bool {
    if *count > 0 {
        *count -= 1;
        true
    } else {
        false
    }
}

/// The sensor's site under pixel `(i, j)`, as the camera is set: its offset and its
/// binning.
fn sensor_site(n: &Nodes, i: u32, j: u32) -> (u32, u32) {
    let (bx, by) = (n.binning.0 as u32, n.binning.1 as u32);
    ((n.offset.0 as u32 + i) * bx, (n.offset.1 as u32 + j) * by)
}

/// The fake's picture: sample `c` of the site `(x, y)`, before it is cut to its bits.
pub fn pattern(x: u32, y: u32, c: usize) -> u16 {
    let c = c as u32;
    (x.wrapping_mul(3 + c) ^ y.wrapping_mul(5 + 2 * c)).wrapping_add(c * 85) as u16
}

/// A GenICam SDK with one fake camera, on a clock. Each one made has a camera with a
/// serial number of its own.
#[derive(Clone)]
pub struct FakeSdk {
    inner: Arc<Inner>,
}

struct Inner {
    clock: Arc<dyn Clock>,
    info: CameraInfo,
    cam: Mutex<Cam>,
}

impl std::fmt::Debug for FakeSdk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeSdk")
            .field("camera", &self.inner.info)
            .finish_non_exhaustive()
    }
}

static MADE: AtomicU64 = AtomicU64::new(1);

impl FakeSdk {
    /// An SDK with one camera of `shape`, paced by `clock`.
    pub fn new(clock: Arc<dyn Clock>, shape: Shape) -> Self {
        let spec = spec(shape);
        let n = MADE.fetch_add(1, Ordering::Relaxed);
        let serial = format!("FAKE-{n:05}");
        let id = match shape {
            Shape::Vimba => format!("DEV_{serial}"),
            _ => serial.clone(),
        };
        let info = CameraInfo {
            id,
            serial,
            vendor: "Tetera".into(),
            model: spec.model.into(),
            name: format!("{} ({})", spec.model, n),
            transport: "fake".into(),
        };
        Self {
            inner: Arc::new(Inner {
                clock,
                info,
                cam: Mutex::new(Cam::new(spec)),
            }),
        }
    }

    /// Its camera, as it lists it.
    pub fn info(&self) -> &CameraInfo {
        &self.inner.info
    }

    /// Its camera's serial number.
    pub fn serial(&self) -> &str {
        &self.inner.info.serial
    }

    /// Makes `fault` happen.
    pub fn fault(&self, fault: Fault) {
        let mut cam = lock(&self.inner.cam);
        let mut said = None;
        let run = cam.grab.as_ref().map(|g| g.run.clone());
        match fault {
            Fault::Unplug { said: says } => {
                cam.plugged = false;
                cam.held = None;
                if says {
                    said = cam.lost.take();
                }
            }
            Fault::Replug => {
                if !cam.plugged {
                    cam.plugged = true;
                    cam.plug += 1;
                    cam.held = None;
                    cam.lost = None;
                    cam.nodes = Nodes::defaults(cam.spec);
                }
            }
            Fault::Silence => {
                if let Some(run) = &run {
                    lock(&run.state).silenced = true;
                }
            }
            Fault::FailStream => {
                if let Some(run) = &run {
                    lock(&run.state).failed = true;
                }
            }
            Fault::RefuseGrab => cam.faults.refuse_grab = true,
            Fault::Incomplete(n) => cam.faults.incomplete += n,
            Fault::SkipIds(n) => cam.faults.skip += n,
            Fault::Malformed(n) => cam.faults.malformed += n,
            Fault::Late(by) => match &run {
                Some(run) => lock(&run.state).late += by,
                None => cam.faults.late = Some(by),
            },
            Fault::ZeroStamps => cam.faults.zero_stamps = true,
            Fault::FailOpen(n) => cam.faults.fail_open += n,
            Fault::FailSet(name) => cam.faults.fail_set.push(name),
            Fault::NeverSettle => cam.faults.never_settle = true,
            Fault::LateLoss => said = cam.first_lost.clone(),
        }
        drop(cam);
        if let Some(run) = run {
            run.nudge();
        }
        if let Some(lost) = said {
            lost.lost("the fake camera was unplugged");
        }
    }

    /// How many times it has been asked to open its camera.
    pub fn opens(&self) -> u64 {
        lock(&self.inner.cam).opens
    }

    /// How many times it has listed its cameras.
    pub fn listings(&self) -> u64 {
        lock(&self.inner.cam).listings
    }

    /// Whether a handle holds its camera open.
    pub fn is_open(&self) -> bool {
        lock(&self.inner.cam).held.is_some()
    }

    /// Whether its camera grabs.
    pub fn is_grabbing(&self) -> bool {
        lock(&self.inner.cam).grabbing()
    }

    /// The feature `name`'s value now, if the camera has it.
    pub fn value(&self, name: &str) -> Option<FeatureValue> {
        let cam = lock(&self.inner.cam);
        cam.has(name).then(|| cam.get(name)).flatten()
    }

    /// Every value written to its camera since it was made or this was last asked, in
    /// order.
    pub fn take_writes(&self) -> Vec<(String, FeatureValue)> {
        std::mem::take(&mut lock(&self.inner.cam).writes)
    }

    /// Frames a grab sends in a second as its camera is set now.
    pub fn frame_time(&self) -> Duration {
        lock(&self.inner.cam).period()
    }

    /// The time from a frame's start to its coming, as its camera is set now: its exposure
    /// and its readout.
    pub fn latency(&self) -> Duration {
        let cam = lock(&self.inner.cam);
        cam.exposure() + cam.readout()
    }
}

impl GenicamSdk for FakeSdk {
    fn name(&self) -> &str {
        lock(&self.inner.cam).spec.sdk
    }

    fn cameras(&self) -> Result<Vec<CameraInfo>> {
        let mut cam = lock(&self.inner.cam);
        cam.listings += 1;
        Ok(if cam.plugged {
            vec![self.inner.info.clone()]
        } else {
            Vec::new()
        })
    }

    fn open(&self, camera: &CameraInfo, lost: Lost) -> Result<Box<dyn GenicamDevice>> {
        let mut cam = lock(&self.inner.cam);
        cam.opens += 1;
        if camera.id != self.inner.info.id || !cam.plugged {
            return Err(Error::not_found(format!("no camera {}", camera.id)));
        }
        if take_one(&mut cam.faults.fail_open) {
            return Err(Error::hardware("the fake camera didn't open"));
        }
        if cam.held.is_some() {
            return Err(Error::busy("the fake camera is open already"));
        }
        cam.handles += 1;
        let handle = cam.handles;
        cam.held = Some(handle);
        if cam.first_lost.is_none() {
            cam.first_lost = Some(lost.clone());
        }
        cam.lost = Some(lost);
        Ok(Box::new(FakeDevice {
            inner: self.inner.clone(),
            handle,
            plug: cam.plug,
        }))
    }
}

/// The fake camera, opened.
struct FakeDevice {
    inner: Arc<Inner>,
    handle: u64,
    plug: u64,
}

impl FakeDevice {
    /// The camera, if this handle still reaches it.
    fn cam(&self) -> Result<MutexGuard<'_, Cam>> {
        let cam = lock(&self.inner.cam);
        if !cam.plugged || cam.plug != self.plug || cam.held != Some(self.handle) {
            return Err(Error::hardware("the fake camera is gone"));
        }
        Ok(cam)
    }
}

impl Drop for FakeDevice {
    fn drop(&mut self) {
        let mut cam = lock(&self.inner.cam);
        if cam.held == Some(self.handle) {
            cam.held = None;
            cam.lost = None;
        }
    }
}

impl GenicamDevice for FakeDevice {
    fn info(&self) -> &CameraInfo {
        &self.inner.info
    }

    fn names(&self) -> Result<Vec<String>> {
        Ok(self.cam()?.names().into_iter().map(str::to_owned).collect())
    }

    fn feature(&self, name: &str) -> Result<Option<FeatureInfo>> {
        Ok(self.cam()?.describe(name))
    }

    fn get(&self, name: &str) -> Result<FeatureValue> {
        let cam = self.cam()?;
        let info = (cam.describe(name))
            .ok_or_else(|| Error::hardware(format!("the camera has no feature {name}")))?;
        if !info.readable {
            return Err(Error::hardware(format!("{name} doesn't read")));
        }
        (cam.get(name)).ok_or_else(|| Error::hardware(format!("{name} doesn't read")))
    }

    fn set(&self, name: &str, value: &FeatureValue) -> Result<()> {
        let mut cam = self.cam()?;
        if let Some(i) = cam.faults.fail_set.iter().position(|n| n == name) {
            cam.faults.fail_set.remove(i);
            return Err(Error::hardware(format!("{name} refused {value}, as asked")));
        }
        let value = cam.check(name, value)?;
        cam.writes.push((name.to_owned(), value.clone()));
        cam.apply(name, value);
        Ok(())
    }

    fn execute(&self, name: &str) -> Result<()> {
        let cam = self.cam()?;
        match cam.describe(name) {
            Some(FeatureInfo {
                kind: FeatureType::Command,
                ..
            }) => {}
            _ => return Err(Error::hardware(format!("{name} isn't a command"))),
        }
        if name == "TriggerSoftware"
            && cam.software_triggered()
            && let Some(grab) = &cam.grab
        {
            let _ = grab.triggers.send(self.inner.clock.now());
        }
        Ok(())
    }

    fn tick_hz(&self) -> Option<u64> {
        match lock(&self.inner.cam).spec.ticks {
            Ticks::Sdk(hz) => Some(hz),
            _ => None,
        }
    }

    fn grab(&self, buffers: usize, deliver: Deliver) -> Result<Box<dyn Grabbing>> {
        let mut cam = self.cam()?;
        if buffers == 0 {
            return Err(Error::invalid_argument("a grab needs a buffer"));
        }
        if cam.grabbing() {
            return Err(Error::busy("the fake camera grabs already"));
        }
        if std::mem::take(&mut cam.faults.refuse_grab) {
            return Err(Error::hardware("the fake camera refused to grab, as asked"));
        }
        let picture = cam.picture();
        let run = Arc::new(Run {
            plug: self.plug,
            t0: self.inner.clock.now(),
            state: Mutex::new(RunState {
                late: cam.faults.late.take().unwrap_or_default(),
                ..RunState::default()
            }),
            stopped: Condvar::new(),
        });
        let (triggers, receiver) = channel();
        cam.grab = Some(Grab {
            run: run.clone(),
            triggers,
        });
        drop(cam);
        let inner = self.inner.clone();
        let running = run.clone();
        let thread = std::thread::Builder::new()
            .name("fake grab".into())
            .spawn(move || stream(&inner, &running, deliver, &receiver, &picture))
            .map_err(|e| Error::internal(format!("the fake's grab didn't start: {e}")))?;
        Ok(Box::new(FakeGrab {
            inner: self.inner.clone(),
            run,
            thread: Some(thread),
        }))
    }
}

/// A grab's thread: each frame planned, waited for on the clock, and sent.
fn stream(
    inner: &Inner,
    run: &Run,
    mut deliver: Deliver,
    triggers: &Receiver<MonoTime>,
    picture: &Picture,
) {
    let clock = &*inner.clock;
    let mut next = run.t0;
    let mut planned: Option<Plan> = None;
    // A malformed frame: a row short.
    let short = picture.height.saturating_sub(1);
    loop {
        if run.is_stopped() {
            return;
        }
        let plan = match planned.take() {
            Some(plan) => plan,
            None => {
                let triggered = lock(&inner.cam).software_triggered();
                let start = if triggered {
                    match triggers.recv() {
                        Ok(at) => at.max(next),
                        Err(_) => return,
                    }
                } else {
                    next
                };
                let cam = lock(&inner.cam);
                let exposure = cam.exposure();
                let gap = if triggered {
                    exposure.max(cam.readout())
                } else {
                    cam.period()
                };
                next = start.saturating_add(gap);
                let at = start.saturating_add(exposure + cam.readout());
                Plan { start, at }
            }
        };
        if let Some((token, late)) = run.arm() {
            let _ = clock.wait_until(plan.at.saturating_add(late), &token);
        }
        if run.is_stopped() {
            return;
        }
        let held = lock(&inner.cam).holds(run);
        match held {
            Some(Outcome::Fail) => {
                deliver(Delivery::Failed(Error::hardware(
                    "the fake camera's stream failed, as asked",
                )));
                drop(deliver);
                run.hold();
                return;
            }
            Some(_) => {
                drop(deliver);
                run.hold();
                return;
            }
            None => {}
        }
        // Nudged, or made late meanwhile: waited for again.
        if clock.now() < plan.at.saturating_add(run.late()) {
            planned = Some(plan);
            continue;
        }
        let outcome = lock(&inner.cam).send(run, plan.start);
        let Outcome::Frame {
            id,
            timestamp,
            complete,
            malformed,
        } = outcome
        else {
            planned = Some(plan);
            continue;
        };
        let height = if malformed { short } else { picture.height };
        let rows = (picture.data.len() / picture.height.max(1) as usize) * height as usize;
        deliver(Delivery::Frame(Grabbed {
            width: picture.width,
            height,
            pixel_format: picture.code,
            padding: picture.padding,
            frame_id: Some(id),
            timestamp,
            complete,
            data: &picture.data[..rows],
        }));
    }
}

/// A fake grab, until it is stopped.
struct FakeGrab {
    inner: Arc<Inner>,
    run: Arc<Run>,
    thread: Option<JoinHandle<()>>,
}

impl FakeGrab {
    fn end(&mut self) -> Result<()> {
        {
            let mut cam = lock(&self.inner.cam);
            if cam
                .grab
                .as_ref()
                .is_some_and(|g| Arc::ptr_eq(&g.run, &self.run))
            {
                // Its trigger channel closes with it.
                cam.grab = None;
            }
        }
        lock(&self.run.state).stopped = true;
        self.run.nudge();
        match self.thread.take() {
            Some(thread) => {
                (thread.join()).map_err(|_| Error::internal("the fake's grab thread panicked"))
            }
            None => Ok(()),
        }
    }
}

impl Grabbing for FakeGrab {
    fn stop(mut self: Box<Self>) -> Result<()> {
        self.end()
    }
}

impl Drop for FakeGrab {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::ManualClock;

    fn device(sdk: &FakeSdk) -> Box<dyn GenicamDevice> {
        let camera = sdk.cameras().unwrap().remove(0);
        sdk.open(&camera, Lost::new(|_| {})).unwrap()
    }

    #[test]
    fn its_ranges_hang_on_one_another_as_a_cameras_do() {
        let sdk = FakeSdk::new(Arc::new(ManualClock::default()), Shape::Full);
        let dev = device(&sdk);
        let max = |name: &str| match dev.feature(name).unwrap().unwrap().kind {
            FeatureType::Integer { max, .. } => max,
            FeatureType::Float { max, .. } => max as i64,
            other => panic!("{other:?}"),
        };
        assert_eq!(max("Width"), 640);
        dev.set("BinningHorizontal", &FeatureValue::Integer(2))
            .unwrap();
        assert_eq!(
            (max("Width"), sdk.value("Width")),
            (320, Some(FeatureValue::Integer(320)))
        );
        dev.set("Width", &FeatureValue::Integer(200)).unwrap();
        assert_eq!(max("OffsetX"), 120);
        let least =
            |dev: &dyn GenicamDevice| match dev.feature("ExposureTime").unwrap().unwrap().kind {
                FeatureType::Float { min, .. } => min,
                other => panic!("{other:?}"),
            };
        assert_eq!(least(&*dev), 20.0);
        dev.set("PixelFormat", &FeatureValue::Enumeration("Mono12p".into()))
            .unwrap();
        assert_eq!(least(&*dev), 30.0);
        assert!(
            dev.set("Width", &FeatureValue::Integer(201)).is_err(),
            "off its steps"
        );
        assert!(
            dev.set("PixelFormat", &FeatureValue::Enumeration("Mono9".into()))
                .is_err()
        );
        assert_eq!(
            sdk.open(sdk.info(), Lost::new(|_| {}))
                .err()
                .map(|e| e.kind()),
            Some(tetera_core::ErrorKind::Busy),
            "a camera open already is refused"
        );
        drop(dev);
        assert!(!sdk.is_open());
    }

    #[test]
    fn an_unplugged_camera_leaves_the_list_and_its_handle_dies() {
        let sdk = FakeSdk::new(Arc::new(ManualClock::default()), Shape::Pylon);
        let dev = device(&sdk);
        let said = Arc::new(Mutex::new(Vec::new()));
        drop(dev);
        let heard = said.clone();
        let dev = sdk
            .open(
                sdk.info(),
                Lost::new(move |why| heard.lock().unwrap().push(why)),
            )
            .unwrap();
        dev.set(
            "AcquisitionMode",
            &FeatureValue::Enumeration("Continuous".into()),
        )
        .unwrap();
        sdk.fault(Fault::Unplug { said: true });
        assert_eq!(said.lock().unwrap().len(), 1, "the SDK says so");
        assert!(sdk.cameras().unwrap().is_empty());
        assert!(dev.get("Width").is_err(), "its handle is dead");
        sdk.fault(Fault::Replug);
        assert!(dev.get("Width").is_err(), "and stays dead");
        assert_eq!(
            sdk.value("AcquisitionMode"),
            Some(FeatureValue::Enumeration("SingleFrame".into())),
            "it powers up as it was made"
        );
        assert_eq!(sdk.cameras().unwrap().len(), 1);
    }
}
