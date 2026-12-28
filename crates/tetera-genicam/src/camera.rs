//! [`GenicamCamera`]: the HAL's [`Camera`] over any [`GenicamSdk`], and its keeper: the
//! thread that watches a stream for silence, closes a camera that has gone and opens it
//! again once it answers, and reads back the automatic settings while they run.
//!
//! **Locks.** Three, always taken in this order: the link to the SDK, held through every
//! call to the camera; the state, held briefly; the frames, held briefly by the grab's
//! deliveries, which take no other. A fourth, the map of what the camera can do, is held
//! only to read it or put another in its place, and nothing is taken while it is held. It
//! changes only while the link is held, as what the camera can do is read again (ADR-0038).
//! A sink is called with none held.
//!
//! **Time.** Every wait is on the camera's [`Clock`], and every deadline the keeper keeps is
//! reckoned from a time it recorded: when a frame came, when a stream started, when the
//! camera was found gone. So a test on a [`ManualClock`](tetera_core::ManualClock) knows
//! each deadline, and moves the clock to it, whenever the keeper comes to wait for it.

use crate::map::{self, Map, Names};
use crate::pixels::{self, WireFormat};
use crate::sdk::{CameraInfo, Deliver, Delivery, GenicamDevice, GenicamSdk, Grabbed, Grabbing};
use serde_json::Value;
use std::any::Any;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::frame::{Binning, Device, HostAllocator};
use tetera_core::{
    Cancel, Clock, Error, Frame, FrameLayout, FrameMut, FramePool, Id, MonoTime, Rect, Result,
    ResultExt, Timestamp,
};
use tetera_hal::{
    Auto, Camera, CameraCapabilities, CameraConfig, CameraEvent, DropReason, Events, Feature,
    FrameSink, Span, Trigger, WhiteBalance,
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How the core paces itself, and what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// A stream that has sent no frame for this long, beyond two frames' time, has gone
    /// silent: microscope's `STALLED_AFTER`.
    pub stall_after: Duration,
    /// How often a camera that has gone is looked for again, after the first look at once.
    pub retry_every: Duration,
    /// How long, while frames come, an automatic setting run `Once` has to settle before
    /// the core turns it off itself, as pylon's emulator never settles.
    pub settle_within: Duration,
    /// How often an automatic setting is read back while it runs.
    pub poll_every: Duration,
    /// The buffers the SDK grabs into.
    pub buffers: usize,
    /// The frames in the pool the sink is lent.
    pub pool: usize,
}

impl Default for Settings {
    /// 5 s of silence, a look every 5 s, 10 s to settle, a read every 100 ms, 8 buffers and
    /// 8 frames.
    fn default() -> Self {
        Self {
            stall_after: Duration::from_secs(5),
            retry_every: Duration::from_secs(5),
            settle_within: Duration::from_secs(10),
            poll_every: Duration::from_millis(100),
            buffers: 8,
            pool: 8,
        }
    }
}

/// The cameras this process holds open, by their keys.
static HELD: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// A camera this process holds open, until it drops.
#[derive(Debug)]
struct Held(String);

impl Held {
    /// Holds the camera `key`: [`ErrorKind::Busy`](tetera_core::ErrorKind::Busy) if this
    /// process holds it already, as a second open breaks the first's grab on pylon and is
    /// refused by Vimba X.
    fn take(key: String) -> Result<Self> {
        if !lock(&HELD).insert(key.clone()) {
            return Err(Error::busy(format!(
                "{key} is open already in this process, and a camera is opened once"
            )));
        }
        Ok(Self(key))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        lock(&HELD).remove(&self.0);
    }
}

/// What holds `info` open: its serial number, which every SDK that reaches it gives, as
/// Vimba X reaches Basler's cameras too; its ID in `sdk` without one.
fn key(sdk: &str, info: &CameraInfo) -> String {
    if info.serial.is_empty() {
        format!("{sdk}'s camera {}", info.id)
    } else {
        format!("the camera {}", info.serial)
    }
}

/// Whether `found` is the camera `info` is.
fn same(found: &CameraInfo, info: &CameraInfo) -> bool {
    if info.serial.is_empty() {
        found.id == info.id
    } else {
        found.serial == info.serial
    }
}

/// The camera `serial` names, by its serial number or its ID, or the first.
fn pick(cameras: &[CameraInfo], serial: Option<&str>, sdk: &str) -> Result<CameraInfo> {
    let found = match serial {
        Some(serial) => cameras
            .iter()
            .find(|c| c.serial == serial || c.id == serial),
        None => cameras.first(),
    };
    found.cloned().ok_or_else(|| {
        let listed: Vec<&str> = (cameras.iter())
            .map(|c| {
                if c.serial.is_empty() {
                    &c.id
                } else {
                    &c.serial
                }
            })
            .map(String::as_str)
            .collect();
        match serial {
            Some(serial) if !listed.is_empty() => Error::not_found(format!(
                "{sdk} finds no camera {serial}; it finds {}",
                listed.join(", ")
            )),
            _ => Error::not_found(format!("{sdk} finds no camera")),
        }
    })
}

/// What wakes the keeper: a poke, or its clock reaching a deadline.
#[derive(Default)]
struct Wake {
    /// Whether it has been poked since it last woke, and the token its wait on the clock
    /// listens to.
    state: Mutex<(bool, Cancel)>,
    poked: Condvar,
}

impl Wake {
    fn poke(&self) {
        let mut state = lock(&self.state);
        state.0 = true;
        state.1.cancel();
        self.poked.notify_all();
    }

    /// Waits for a poke, or until `deadline` if there is one. It waits on the clock only
    /// for a deadline, so that a keeper with nothing to do is no waiter on a
    /// `ManualClock`; [`MonoTime::MAX`] waits on the clock for the poke alone.
    fn wait(&self, clock: &dyn Clock, deadline: Option<MonoTime>) {
        let mut state = lock(&self.state);
        if !state.0 {
            match deadline {
                None => {
                    while !state.0 {
                        state = (self.poked.wait(state)).unwrap_or_else(PoisonError::into_inner);
                    }
                }
                Some(deadline) => {
                    let token = state.1.clone();
                    drop(state);
                    let _ = clock.wait_until(deadline, &token);
                    state = lock(&self.state);
                }
            }
        }
        state.0 = false;
        state.1 = Cancel::new();
    }
}

/// A camera's loss, as the SDK or a failed grab says it, for the keeper.
#[derive(Default)]
struct Signal {
    /// Which opening of the camera was lost, and why: the latest opening's.
    lost: Mutex<Option<(u64, String)>>,
    wake: Wake,
}

impl Signal {
    fn lose(&self, opening: u64, why: String) {
        {
            let mut lost = lock(&self.lost);
            if lost.as_ref().is_none_or(|(was, _)| *was < opening) {
                *lost = Some((opening, why));
            }
        }
        self.wake.poke();
    }

    fn take(&self) -> Option<(u64, String)> {
        lock(&self.lost).take()
    }

    /// What the SDK calls if the camera's `opening`th opening goes.
    fn notifier(self: &Arc<Self>, opening: u64) -> crate::sdk::Lost {
        let signal = self.clone();
        crate::sdk::Lost::new(move |why| signal.lose(opening, why))
    }
}

/// What a camera is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Nothing.
    Still,
    /// Starting a stream: for the call that starts it.
    Starting,
    /// Streaming into a sink, while the camera is there or not.
    Streaming,
    /// Snapping a frame.
    Snapping,
}

/// A camera found gone.
#[derive(Debug, Clone)]
struct Gone {
    /// When.
    at: MonoTime,
    /// How many times it has been looked for since.
    tries: u32,
    /// How it went.
    why: String,
}

/// An automatic setting run `Once`, until it settles.
#[derive(Debug, Clone)]
struct Settling {
    /// Cancelled when it settles, for the waits.
    done: Cancel,
    /// When it was set.
    since: MonoTime,
}

struct State {
    config: CameraConfig,
    mode: Mode,
    gone: Option<Gone>,
    /// When the stream started, or started again.
    stream_since: MonoTime,
    /// When the automatic settings were last set.
    auto_since: MonoTime,
    settling: Option<Settling>,
    next_poll: Option<MonoTime>,
    features: Vec<Feature>,
    /// The vendor features set, in order, to set again on a camera opened again.
    set: Vec<(String, Value)>,
    /// Whether what the camera can do is to be read again: a vendor feature was set while
    /// it streamed, or reading it again failed. It is read again as the stream stops, and
    /// as the camera opens again.
    stale: bool,
    shut: bool,
}

/// The camera as the SDK has it open, and its grab.
struct Link {
    device: Option<Box<dyn GenicamDevice>>,
    grab: Option<Box<dyn Grabbing>>,
    /// Which opening of the camera this is, from 1.
    opening: u64,
}

/// What a grab's frames should be, and what their metadata says.
#[derive(Debug, Clone)]
struct Expected {
    carrier: &'static WireFormat,
    layout: FrameLayout,
    exposure: Duration,
    gain: f64,
    roi: Rect,
    binning: Binning,
    /// A frame's time after its exposure, until it comes: the fastest frame's.
    readout: Duration,
    /// How many ticks a second the camera stamps its frames in, where that is known.
    tick_hz: Option<u64>,
}

impl Expected {
    fn of(map: &Map, config: &CameraConfig) -> Result<Self> {
        let caps = &map.caps;
        let fps = caps.mode_format(config).map_or(0.0, |f| f.max_fps);
        Ok(Self {
            carrier: map.carrier(config.format)?.wire,
            layout: caps.layout(config)?,
            exposure: config.exposure,
            gain: config.frame_gain(),
            roi: caps.sensor_region(config)?,
            binning: config.binning,
            readout: Duration::try_from_secs_f64(1.0 / fps).unwrap_or(Duration::ZERO),
            tick_hz: map.tick_hz,
        })
    }
}

/// What reading the camera again found: what it can do, its configuration fitted to that,
/// and its vendor features.
struct Reread {
    map: Arc<Map>,
    config: CameraConfig,
    features: Vec<Feature>,
}

/// What a [`Reread`] taken in changed.
#[derive(Debug, Clone, Copy)]
struct Changed {
    caps: bool,
    config: bool,
}

/// `config` as `caps` take it, once a vendor feature has changed them: each value brought
/// within its range and onto its step, a setting the camera no longer offers let go, and the
/// capabilities' default where they take neither its layout nor its trigger now.
fn fit(caps: &CameraCapabilities, config: &CameraConfig) -> CameraConfig {
    let within = |v: f64, span: Span| v.max(span.min).min(span.max);
    let mut c = config.clone();
    if let Some(f) = caps.mode_format(&c) {
        let ms = within(c.exposure.as_secs_f64() * 1e3, f.exposure_ms.span);
        c.exposure = map::duration_ms(ms).unwrap_or(c.exposure);
    }
    if !caps.exposure_auto.contains(&c.exposure_auto) {
        c.exposure_auto = Auto::Off;
    }
    c.gain = (caps.gain).map(|range| within(c.gain.unwrap_or(range.span.min), range.span));
    c.white_balance = caps.white_balance.as_ref().map(|range| {
        let v = |v: f64| within(v, range.ratio.span);
        match c.white_balance {
            Some(b) => WhiteBalance {
                red: v(b.red),
                green: v(b.green),
                blue: v(b.blue),
            },
            None => WhiteBalance {
                red: v(1.0),
                green: v(1.0),
                blue: v(1.0),
            },
        }
    });
    let balance_auto = caps.white_balance.as_ref().map_or(&[][..], |r| &r.auto[..]);
    if c.white_balance_auto != Auto::Off && !balance_auto.contains(&c.white_balance_auto) {
        c.white_balance_auto = Auto::Off;
    }
    c.frame_rate = match (&caps.frame_rate, c.frame_rate) {
        (Some(range), Some(fps)) => Some(within(fps, range.span)),
        _ => None,
    };
    let c = caps.rounded(&c);
    if caps.check(&c).is_ok() {
        c
    } else {
        caps.default_config()
    }
}

/// `listed`, the vendor features read again, each that `before` found doesn't write while
/// the camera streams kept so.
fn relist(mut listed: Vec<Feature>, before: &[Feature]) -> Vec<Feature> {
    for f in &mut listed {
        if (before.iter()).any(|b| b.name == f.name && b.writable && !b.while_streaming) {
            f.while_streaming = false;
        }
    }
    listed
}

/// A snap's frame, once it comes, or why its camera went.
struct Snap {
    frame: Option<Frame>,
    lost: Option<String>,
    done: Cancel,
}

/// The frames' side: what the grab's deliveries need, and what the watchdog reads.
#[derive(Default)]
struct Frames {
    sink: Option<Arc<dyn FrameSink>>,
    snap: Option<Snap>,
    /// The grab's number: a delivery of another is stale.
    grab: u64,
    expect: Option<Expected>,
    pool: Option<FramePool>,
    /// The next frame's place in the stream.
    seq: u64,
    last_id: Option<u64>,
    /// Frames lost since the last delivered.
    dropped: u64,
    /// The first frame's timestamp in the camera's ticks, and its start on the clock.
    anchor: Option<(u64, MonoTime)>,
    last_start: MonoTime,
    /// When the grab started.
    since: MonoTime,
    /// When its last frame came.
    last: Option<MonoTime>,
    triggered: u64,
    arrived: u64,
    last_trigger: MonoTime,
}

struct Shared {
    sdk: Arc<dyn GenicamSdk>,
    info: CameraInfo,
    clock: Arc<dyn Clock>,
    settings: Settings,
    /// What the camera can do, as last read: a leaf lock, as the module's docs say.
    map: Mutex<Arc<Map>>,
    device: Id<Device>,
    events: Events<CameraEvent>,
    signal: Arc<Signal>,
    link: Mutex<Link>,
    state: Mutex<State>,
    frames: Mutex<Frames>,
}

/// The keeper's next step.
enum Next {
    Exit,
    Until(Option<MonoTime>),
}

/// The error of a call that needs the camera while it is gone.
fn disconnected(gone: &Gone) -> Error {
    Error::hardware(format!("the camera is disconnected: {}", gone.why))
}

fn closed() -> Error {
    Error::hardware("the camera is disconnected")
}

/// `n` ticks of `hz` a second.
fn ticks(n: u64, hz: u64) -> Duration {
    let nanos = u128::from(n) * 1_000_000_000 / u128::from(hz.max(1));
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

/// Whether `g` is the frame `expect` says: its size, its format, and its bytes all there.
fn fits(expect: &Expected, g: &Grabbed<'_>) -> bool {
    let row = expect.carrier.row_bytes(g.width);
    let needed = (g.height as usize).saturating_sub(1) * (row + g.padding) + row;
    (g.width, g.height) == (expect.layout.width, expect.layout.height)
        && pixels::by_code(g.pixel_format).is_some_and(|w| expect.carrier.decodes_as(w))
        && g.data.len() >= needed
}

/// `g`'s pixels into `frame`: unpacked, swapped, its padding left behind.
fn unpack(expect: &Expected, g: &Grabbed<'_>, frame: &mut FrameMut) {
    let layout = *frame.layout();
    let row_in = expect.carrier.row_bytes(g.width);
    let stride_in = row_in + g.padding;
    let row_out = layout.row_bytes();
    let data = frame.data_mut();
    for y in 0..layout.height as usize {
        let src = &g.data[y * stride_in..][..row_in];
        let dst = &mut data[y * layout.stride..][..row_out];
        pixels::convert_row(expect.carrier.wire, src, dst, layout.width);
    }
}

impl Shared {
    /// What the camera can do, as last read.
    fn map(&self) -> Arc<Map> {
        lock(&self.map).clone()
    }

    /// Reads what the still camera `dev` can do again, as it was read at its opening: put as
    /// the core drives it, each format set in turn, `config` fitted to what it reads and
    /// written again, and its vendor features listed again, keeping `features`' marks of
    /// those that don't write while it streams. A read that fails puts the camera back as
    /// `config` was, as far as it can, and changes nothing here. Nothing else reaches the
    /// camera meanwhile: the caller holds the link, or the camera isn't in it yet.
    fn reread(
        &self,
        dev: &dyn GenicamDevice,
        config: &CameraConfig,
        features: &[Feature],
    ) -> Result<Reread> {
        let old = self.map();
        let read = (|| -> Result<Reread> {
            map::prepare(dev, &old.names)?;
            let map = Map::read(dev, old.names.clone(), &self.info)?;
            let fitted = fit(&map.caps, config);
            (map.write(dev, None, &fitted)).context("setting the camera to its configuration")?;
            let features = relist(map.vendor(dev), features);
            Ok(Reread {
                map: Arc::new(map),
                config: fitted,
                features,
            })
        })();
        if read.is_err() {
            let _ = map::prepare(dev, &old.names).and_then(|()| old.write(dev, None, config));
        }
        read
    }

    /// Takes in what [`Shared::reread`] found, into `s` and the map: what changed.
    fn take_in(&self, s: &mut State, reread: Reread) -> Changed {
        let old = std::mem::replace(&mut *lock(&self.map), reread.map.clone());
        let changed = Changed {
            caps: old.caps != reread.map.caps,
            config: s.config != reread.config,
        };
        s.config = reread.config;
        s.features = reread.features;
        s.stale = false;
        changed
    }

    /// What a grab numbered `grab`, of the `opening`th opening, delivers to.
    fn deliverer(self: &Arc<Self>, grab: u64, opening: u64) -> Deliver {
        let shared = Arc::downgrade(self);
        Box::new(move |delivery: Delivery<'_>| {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            match delivery {
                Delivery::Frame(frame) => shared.arrived(grab, frame),
                Delivery::Failed(e) => {
                    (shared.signal).lose(opening, format!("its stream failed: {e}"))
                }
            }
        })
    }

    /// Readies the frames' side for a grab of `config`, into `sink` or for a snap.
    fn begin(
        &self,
        config: &CameraConfig,
        sink: Option<Arc<dyn FrameSink>>,
        snap: Option<Cancel>,
    ) -> Result<u64> {
        let expect = Expected::of(&self.map(), config)?;
        let now = self.clock.now();
        let mut f = lock(&self.frames);
        if f.pool.as_ref().is_none_or(|p| *p.layout() != expect.layout) {
            f.pool = Some(FramePool::new(
                expect.layout,
                self.settings.pool,
                &HostAllocator,
            )?);
        }
        f.grab += 1;
        f.expect = Some(expect);
        f.sink = sink;
        f.snap = snap.map(|done| Snap {
            frame: None,
            lost: None,
            done,
        });
        f.last_id = None;
        f.anchor = None;
        f.dropped = 0;
        f.since = now;
        f.last = None;
        f.triggered = 0;
        f.arrived = 0;
        f.last_trigger = now;
        Ok(f.grab)
    }

    /// Ends the frames' side of a grab: nothing more is delivered, to a sink or a snap.
    fn end(&self) {
        let mut f = lock(&self.frames);
        f.grab += 1;
        f.expect = None;
        f.sink = None;
        f.snap = None;
    }

    /// Starts a grab of `config` on the camera `link` holds.
    fn grab(
        self: &Arc<Self>,
        link: &mut Link,
        config: &CameraConfig,
        sink: Option<Arc<dyn FrameSink>>,
        snap: Option<Cancel>,
    ) -> Result<()> {
        let dev = link.device.as_deref().ok_or_else(closed)?;
        let grab = self.begin(config, sink, snap)?;
        let deliver = self.deliverer(grab, link.opening);
        match dev.grab(self.settings.buffers, deliver) {
            Ok(grabbing) => {
                link.grab = Some(grabbing);
                Ok(())
            }
            Err(e) => {
                self.end();
                Err(e.context("starting the camera's stream"))
            }
        }
    }

    /// Triggers a frame on the camera `link` holds.
    fn fire(&self, link: &Link) -> Result<()> {
        let dev = link.device.as_deref().ok_or_else(closed)?;
        {
            let mut f = lock(&self.frames);
            f.triggered += 1;
            f.last_trigger = self.clock.now();
        }
        dev.execute("TriggerSoftware").context("triggering a frame")
    }

    /// A frame of the grab numbered `grab`, as it came.
    fn arrived(&self, grab: u64, g: Grabbed<'_>) {
        let at = self.clock.stamp();
        let mut drops = Vec::new();
        let mut f = lock(&self.frames);
        if f.grab != grab {
            return;
        }
        f.last = Some(at.mono);
        f.arrived += 1;
        let Some(expect) = f.expect.clone() else {
            return;
        };
        if f.snap.as_ref().is_some_and(|s| s.frame.is_some()) {
            return;
        }
        // A gap in the camera's numbers is frames it sent that never came.
        let missed = match (f.last_id, g.frame_id) {
            (Some(last), Some(id)) if id > last.saturating_add(1) => id - last - 1,
            _ => 0,
        };
        if g.frame_id.is_some() {
            f.last_id = g.frame_id;
        }
        if missed > 0 {
            f.seq += missed;
            f.dropped += missed;
            drops.push((missed, DropReason::Missed));
        }
        let seq = f.seq;
        f.seq += 1;
        let taken = if !g.complete {
            Err(DropReason::Broken)
        } else if !fits(&expect, &g) {
            Err(DropReason::Malformed)
        } else {
            (f.pool.as_ref().map(|pool| pool.take()))
                .and_then(|taken| taken.ok())
                .ok_or(DropReason::NoBuffer)
        };
        let mut buffer = match taken {
            Ok(buffer) => buffer,
            Err(reason) => {
                f.dropped += 1;
                drops.push((1, reason));
                drop(f);
                self.say_dropped(drops);
                return;
            }
        };
        let start = self.start_of(&mut f, &expect, &g, at.mono);
        let dropped = std::mem::take(&mut f.dropped);
        drop(f);
        unpack(&expect, &g, &mut buffer);
        let meta = buffer.meta_mut();
        meta.seq = seq;
        meta.device = Some(self.device);
        meta.exposure_start = Timestamp {
            mono: start,
            utc: at.utc_at(start),
        };
        meta.exposure_end = start.saturating_add(expect.exposure);
        meta.exposure = expect.exposure;
        meta.gain = expect.gain;
        meta.roi = expect.roi;
        meta.binning = expect.binning;
        meta.dropped_before = dropped;
        let mut frame = Some(buffer.freeze());
        let (sink, done) = {
            let mut f = lock(&self.frames);
            if f.grab != grab {
                (None, None)
            } else if let Some(snap) = f.snap.as_mut() {
                snap.frame = frame.take();
                (None, Some(snap.done.clone()))
            } else {
                (f.sink.clone(), None)
            }
        };
        self.say_dropped(drops);
        if let Some(done) = done {
            done.cancel();
        }
        if let (Some(sink), Some(frame)) = (sink, frame) {
            sink.deliver(frame);
        }
    }

    fn say_dropped(&self, drops: Vec<(u64, DropReason)>) {
        for (count, reason) in drops {
            self.events.emit(CameraEvent::Dropped { count, reason });
        }
    }

    /// When the frame `g`, come at `arrival`, started its exposure: from the camera's
    /// ticks, mapped to the clock at the grab's first frame, where it stamps them; from its
    /// arrival, less its exposure and its readout, where it doesn't. Never before the last
    /// frame's.
    fn start_of(
        &self,
        f: &mut Frames,
        expect: &Expected,
        g: &Grabbed<'_>,
        arrival: MonoTime,
    ) -> MonoTime {
        let took = expect.exposure.saturating_add(expect.readout);
        let took = u64::try_from(took.as_nanos()).unwrap_or(u64::MAX);
        let by_arrival = MonoTime(arrival.0.saturating_sub(took));
        let start = match (expect.tick_hz, g.timestamp) {
            (Some(hz), stamp) if stamp != 0 => match f.anchor {
                Some((first, at)) if stamp >= first => at.saturating_add(ticks(stamp - first, hz)),
                _ => {
                    f.anchor = Some((stamp, by_arrival));
                    by_arrival
                }
            },
            _ => by_arrival,
        };
        let start = start.max(f.last_start);
        f.last_start = start;
        start
    }

    /// The keeper, until the camera closes.
    fn keep(self: Arc<Self>) {
        loop {
            match self.tend() {
                Next::Exit => return,
                Next::Until(deadline) => self.signal.wake.wait(&*self.clock, deadline),
            }
        }
    }

    /// Does what is due, and says when the next thing is.
    fn tend(self: &Arc<Self>) -> Next {
        loop {
            if lock(&self.state).shut {
                return Next::Exit;
            }
            if let Some((opening, why)) = self.signal.take()
                && opening == lock(&self.link).opening
            {
                self.lose(why);
            }
            let now = self.clock.now();
            let gone = lock(&self.state).gone.clone();
            if let Some(gone) = gone {
                let wait = self.settings.retry_every.saturating_mul(gone.tries);
                let due = gone.at.saturating_add(wait);
                if now < due {
                    return Next::Until(Some(due));
                }
                if self.reopen().is_err()
                    && let Some(gone) = lock(&self.state).gone.as_mut()
                {
                    gone.tries += 1;
                }
                continue;
            }
            let silent = self.silent_after();
            if let Some((deadline, quiet)) = silent
                && now >= deadline
            {
                self.lose(format!(
                    "its stream went silent: no frame came for {quiet:?}"
                ));
                continue;
            }
            let poll = self.poll_due();
            if let Some(due) = poll
                && now >= due
            {
                self.poll(due);
                continue;
            }
            let next = [silent.map(|(deadline, _)| deadline), poll];
            let next = next.into_iter().flatten().min();
            return Next::Until(next.or_else(|| self.awaits_trigger().then_some(MonoTime::MAX)));
        }
    }

    /// When a stream that sends nothing more has gone silent, and how long that is: two
    /// frames' time past [`Settings::stall_after`], from its last frame or its start, or,
    /// on a software trigger, from a trigger whose frame hasn't come.
    fn silent_after(&self) -> Option<(MonoTime, Duration)> {
        let map = self.map();
        let (frame_time, software) = {
            let s = lock(&self.state);
            if s.mode != Mode::Streaming || s.gone.is_some() {
                return None;
            }
            let frame_time = map.caps.frame_time(&s.config);
            (
                frame_time.unwrap_or(s.config.exposure),
                s.config.trigger == Trigger::Software,
            )
        };
        let quiet = (self.settings.stall_after).saturating_add(frame_time.saturating_mul(2));
        let f = lock(&self.frames);
        let from = if software {
            if f.triggered <= f.arrived {
                return None;
            }
            f.last
                .map_or(f.last_trigger, |last| last.max(f.last_trigger))
        } else {
            f.last.unwrap_or(f.since)
        };
        Some((from.saturating_add(quiet), quiet))
    }

    /// Whether a stream waits for its software trigger, which pokes the keeper: then the
    /// keeper waits on the clock until it does, so that a test on a `ManualClock` sees it
    /// wait, and knows a trigger finds it waiting.
    fn awaits_trigger(&self) -> bool {
        let s = lock(&self.state);
        s.mode == Mode::Streaming && s.gone.is_none() && s.config.trigger == Trigger::Software
    }

    /// When the automatic settings are next read back, while they run and frames come.
    fn poll_due(&self) -> Option<MonoTime> {
        let mut s = lock(&self.state);
        let continuous = Auto::Continuous;
        let runs = s.settling.is_some()
            || s.config.exposure_auto == continuous
            || s.config.white_balance_auto == continuous;
        if s.mode != Mode::Streaming || s.gone.is_some() || !runs {
            s.next_poll = None;
            return None;
        }
        let first = s
            .auto_since
            .max(s.stream_since)
            .saturating_add(self.settings.poll_every);
        Some(*s.next_poll.get_or_insert(first))
    }

    /// Reads back the automatic settings, due at `due`: what a continuous one has chosen,
    /// and whether a run `Once` has settled, off again. A run past
    /// [`Settings::settle_within`] is turned off. A settled run says so.
    fn poll(&self, due: MonoTime) {
        let link = lock(&self.link);
        let (config, settling, stream_since) = {
            let mut s = lock(&self.state);
            s.next_poll = Some(due.saturating_add(self.settings.poll_every));
            (s.config.clone(), s.settling.clone(), s.stream_since)
        };
        let Some(dev) = link.device.as_deref() else {
            return;
        };
        let map = self.map();
        let now = self.clock.now();
        let overdue = settling.as_ref().is_some_and(|run| {
            let since = run.since.max(stream_since);
            now >= since.saturating_add(self.settings.settle_within)
        });
        let mut read = config.clone();
        // Each automatic setting: whether it ran `Once` and has ended, by itself or not.
        let ended = |name: &str, auto: Auto| -> bool {
            if auto != Auto::Once {
                return false;
            }
            let settled = map.settled(dev, name).unwrap_or(false);
            if !settled && overdue {
                let _ = map.turn_off(dev, name);
            }
            settled || overdue
        };
        if config.exposure_auto != Auto::Off {
            let ended = ended("ExposureAuto", config.exposure_auto);
            if (ended || config.exposure_auto == Auto::Continuous)
                && let Ok(exposure) = map.exposure_now(dev, &config)
            {
                read.exposure = exposure;
            }
            if ended {
                read.exposure_auto = Auto::Off;
            }
        }
        if config.white_balance_auto != Auto::Off {
            let ended = ended("BalanceWhiteAuto", config.white_balance_auto);
            if (ended || config.white_balance_auto == Auto::Continuous)
                && let Ok(Some(balance)) = map.balance_now(dev)
            {
                read.white_balance = Some(balance);
            }
            if ended {
                read.white_balance_auto = Auto::Off;
            }
        }
        let settled = settling.is_some()
            && read.exposure_auto != Auto::Once
            && read.white_balance_auto != Auto::Once;
        {
            let mut s = lock(&self.state);
            s.config = read.clone();
            if settled {
                s.settling = None;
            }
        }
        if let Some(expect) = lock(&self.frames).expect.as_mut() {
            expect.exposure = read.exposure;
        }
        drop(link);
        if settled {
            self.events.emit(CameraEvent::Settled { config: read });
            if let Some(run) = settling {
                run.done.cancel();
            }
        }
    }

    /// The camera has gone: say so once, stop its grab, and close it. A stream stays on,
    /// for when it is back.
    fn lose(&self, why: String) {
        let at = self.clock.stamp();
        {
            let mut link = lock(&self.link);
            {
                let mut s = lock(&self.state);
                if s.gone.is_some() {
                    return;
                }
                s.gone = Some(Gone {
                    at: at.mono,
                    tries: 0,
                    why: why.clone(),
                });
                s.next_poll = None;
            }
            if let Some(grab) = link.grab.take() {
                let _ = grab.stop();
            }
            link.device = None;
        }
        let done = {
            let mut f = lock(&self.frames);
            f.grab += 1;
            f.expect = None;
            f.snap.as_mut().map(|snap| {
                snap.lost = Some(why.clone());
                snap.done.clone()
            })
        };
        if let Some(done) = done {
            done.cancel();
        }
        self.events
            .emit(CameraEvent::Disconnected { at, message: why });
    }

    /// Opens the camera again, if it answers: set as it was, its vendor features as they
    /// were set, what it can do read again where the map may not be the camera's, and a
    /// stream that was on started again into the same sink.
    fn reopen(self: &Arc<Self>) -> Result<()> {
        let cameras = self.sdk.cameras()?;
        let info = (cameras.into_iter().find(|c| same(c, &self.info)))
            .ok_or_else(|| Error::not_found("the camera isn't there"))?;
        // Each try is numbered, so that the SDK's news of what a failed try opened is stale.
        let opening = {
            let mut link = lock(&self.link);
            link.opening += 1;
            link.opening
        };
        let device = self.sdk.open(&info, self.signal.notifier(opening))?;
        let map = self.map();
        map::prepare(&*device, &map.names)?;
        let (config, set, features, stale) = {
            let s = lock(&self.state);
            (s.config.clone(), s.set.clone(), s.features.clone(), s.stale)
        };
        map.write(&*device, None, &config)?;
        let mut missed = false;
        for (name, value) in &set {
            let again = Feature::find(&features, name)
                .and_then(|f| map::from_json(&f.kind, value))
                .and_then(|v| map::set(&*device, name, v));
            if let Err(e) = again {
                missed = true;
                self.events.emit(CameraEvent::Error {
                    kind: e.kind(),
                    message: format!("{name} wasn't set again: {e}"),
                });
            }
        }
        // Its features set again as they were, the camera can do what the map says, unless
        // one wasn't, or one set while it streamed left the map unread: then what it can do
        // is read again before a stream starts again (ADR-0038).
        let reread = (stale || missed)
            .then(|| self.reread(&*device, &config, &features))
            .transpose()
            .context("reading what the camera can do again")?;
        let mut link = lock(&self.link);
        link.device = Some(device);
        let (config, configured) = {
            let mut s = lock(&self.state);
            let changed = reread.map(|reread| self.take_in(&mut s, reread));
            let configured = changed.is_some_and(|c| c.caps || c.config);
            (s.config.clone(), configured.then(|| s.config.clone()))
        };
        if lock(&self.state).mode == Mode::Streaming {
            let sink = lock(&self.frames).sink.clone();
            if let Err(e) = self.grab(&mut link, &config, sink.clone(), None) {
                link.device = None;
                lock(&self.frames).sink = sink;
                drop(link);
                if let Some(config) = configured {
                    self.events.emit(CameraEvent::Configured { config });
                }
                return Err(e);
            }
        }
        {
            let mut s = lock(&self.state);
            s.gone = None;
            s.stream_since = self.clock.now();
            s.next_poll = None;
        }
        drop(link);
        if let Some(config) = configured {
            self.events.emit(CameraEvent::Configured { config });
        }
        self.events.emit(CameraEvent::Reconnected {
            at: self.clock.stamp(),
        });
        Ok(())
    }

    /// One frame, as `config` sets the camera: a grab, triggered on a software trigger,
    /// until its first frame, `deadline`, the cancel, or the camera gone.
    fn snap(
        self: &Arc<Self>,
        config: &CameraConfig,
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<Frame> {
        let clock = &*self.clock;
        let deadline = clock.now().saturating_add(timeout);
        if config.exposure > timeout {
            clock.wait_until(deadline, cancel)?;
            return Err(Error::timeout(format!(
                "a {:?} exposure doesn't fit in a timeout of {timeout:?}",
                config.exposure
            )));
        }
        let done = Cancel::new();
        {
            let mut link = lock(&self.link);
            self.grab(&mut link, config, None, Some(done.clone()))?;
            if config.trigger == Trigger::Software
                && let Err(e) = self.fire(&link)
            {
                if let Some(grab) = link.grab.take() {
                    let _ = grab.stop();
                }
                self.end();
                return Err(e);
            }
        }
        let wake = Cancel::new();
        let woken = wake.clone();
        let _done = done.on_cancel(move || woken.cancel());
        let woken = wake.clone();
        let _cancelled = cancel.on_cancel(move || woken.cancel());
        let _ = clock.wait_until(deadline, &wake);
        if let Some(grab) = lock(&self.link).grab.take() {
            let _ = grab.stop();
        }
        let snapped = lock(&self.frames).snap.take();
        self.end();
        match snapped {
            Some(Snap {
                frame: Some(frame), ..
            }) => Ok(frame),
            Some(Snap {
                lost: Some(why), ..
            }) => Err(Error::hardware(format!(
                "the camera was disconnected during the snap: {why}"
            ))),
            _ if cancel.is_cancelled() => Err(Error::cancelled("the snap was cancelled")),
            _ => Err(Error::timeout(format!("no frame came within {timeout:?}"))),
        }
    }
}

/// A GenICam camera, through its vendor's SDK: the HAL's [`Camera`].
///
/// It opens the camera by its serial number, or the first the SDK finds, and holds it for
/// this process alone. It reads what the camera can do from its standard features, and sets
/// it to the HAL's default configuration. It reads that again once a vendor feature is set,
/// as one can change it: at once while the camera is still, and as its stream stops after
/// one set while it streamed (ADR-0038). It offers no setting the camera keeps through its
/// power, nor any command ([`crate::kept`]). A thread of its own, the keeper, watches
/// it while it streams: a stream silent past [`Settings::stall_after`], a failed grab, or
/// the SDK saying the camera is lost, is [`CameraEvent::Disconnected`]; the camera is closed,
/// looked for at once and every [`Settings::retry_every`], and opened again once it
/// answers, set as it was, its stream started again into the same sink:
/// [`CameraEvent::Reconnected`].
///
/// Its sink is called on the SDK's thread, and [`Camera::stop`] waits for that call to end,
/// as does a [`Camera::configure`] that starts the stream again. So a sink that calls either
/// from within its call waits for itself: it hands frames on, as [`FrameSink`] says.
pub struct GenicamCamera {
    shared: Arc<Shared>,
    keeper: Option<JoinHandle<()>>,
    held: Option<Held>,
}

impl fmt::Debug for GenicamCamera {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GenicamCamera")
            .field("sdk", &self.shared.sdk.name())
            .field("camera", &self.shared.info)
            .finish_non_exhaustive()
    }
}

impl GenicamCamera {
    /// Opens the camera `serial` names, by its serial number or the SDK's ID for it, or
    /// the first `sdk` finds, on `clock`, paced as [`Settings::default`] says.
    pub fn open(
        sdk: Arc<dyn GenicamSdk>,
        serial: Option<&str>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self> {
        Self::open_with(sdk, serial, clock, Settings::default())
    }

    /// As [`GenicamCamera::open`], paced as `settings` say. Errors: no such camera is
    /// [`ErrorKind::NotFound`](tetera_core::ErrorKind::NotFound); one this process holds
    /// open already is `Busy`; one that can't be driven, or fails, is `Hardware`.
    pub fn open_with(
        sdk: Arc<dyn GenicamSdk>,
        serial: Option<&str>,
        clock: Arc<dyn Clock>,
        settings: Settings,
    ) -> Result<Self> {
        let name = sdk.name().to_owned();
        let cameras = (sdk.cameras()).with_context(|| format!("listing {name}'s cameras"))?;
        let info = pick(&cameras, serial, &name)?;
        let held = Held::take(key(&name, &info))?;
        let signal = Arc::new(Signal::default());
        let said = format!("{name}'s camera {}", info.maker_and_model());
        let device =
            (sdk.open(&info, signal.notifier(1))).with_context(|| format!("opening {said}"))?;
        let (map, config, features) =
            set_up(&*device, &info).with_context(|| format!("setting up {said}"))?;
        let now = clock.now();
        let state = State {
            config,
            mode: Mode::Still,
            gone: None,
            stream_since: now,
            auto_since: now,
            settling: None,
            next_poll: None,
            features,
            set: Vec::new(),
            stale: false,
            shut: false,
        };
        let shared = Arc::new(Shared {
            sdk,
            info,
            clock,
            settings,
            map: Mutex::new(Arc::new(map)),
            device: Id::new(),
            events: Events::default(),
            signal,
            link: Mutex::new(Link {
                device: Some(device),
                grab: None,
                opening: 1,
            }),
            state: Mutex::new(state),
            frames: Mutex::new(Frames::default()),
        });
        let keeping = shared.clone();
        let keeper = std::thread::Builder::new()
            .name("genicam keeper".into())
            .spawn(move || keeping.keep())
            .map_err(|e| Error::internal(format!("the camera's keeper didn't start: {e}")))?;
        Ok(Self {
            shared,
            keeper: Some(keeper),
            held: Some(held),
        })
    }

    /// The camera, as the SDK found it.
    pub fn info(&self) -> &CameraInfo {
        &self.shared.info
    }

    /// The ID its frames carry.
    pub fn device(&self) -> Id<Device> {
        self.shared.device
    }

    /// Stops the stream, as [`Camera::stop`] says. Where a vendor feature was set while it
    /// streamed, what the camera can do is read again first, if `reread`, as the camera is
    /// still now: said as [`CameraEvent::Configured`] before `Stopped`, where it or the
    /// configuration changed.
    fn end_stream(&self, reread: bool) -> Result<()> {
        let shared = &self.shared;
        let mut link = lock(&shared.link);
        let stale = {
            let mut s = lock(&shared.state);
            if s.mode != Mode::Streaming {
                return Ok(());
            }
            s.mode = Mode::Still;
            s.next_poll = None;
            s.stale && s.gone.is_none()
        };
        let stopped = link.grab.take().map_or(Ok(()), |grab| grab.stop());
        let (mut configured, mut failed) = (None, None);
        if reread
            && stale
            && let Some(dev) = link.device.as_deref()
        {
            let (config, features) = {
                let s = lock(&shared.state);
                (s.config.clone(), s.features.clone())
            };
            match shared.reread(dev, &config, &features) {
                Ok(reread) => {
                    let mut s = lock(&shared.state);
                    let changed = shared.take_in(&mut s, reread);
                    configured = (changed.caps || changed.config).then(|| s.config.clone());
                }
                Err(e) => failed = Some(e),
            }
        }
        drop(link);
        shared.end();
        if let Some(config) = configured {
            shared.events.emit(CameraEvent::Configured { config });
        }
        if let Some(e) = failed {
            shared.events.emit(CameraEvent::Error {
                kind: e.kind(),
                message: format!(
                    "what the camera can do wasn't read again as its stream stopped: {e}"
                ),
            });
        }
        shared.events.emit(CameraEvent::Stopped);
        shared.signal.wake.poke();
        stopped.context("stopping the camera's stream")
    }
}

/// Reads what `dev` can do, sets it to the HAL's default configuration, and lists its
/// vendor features.
fn set_up(dev: &dyn GenicamDevice, info: &CameraInfo) -> Result<(Map, CameraConfig, Vec<Feature>)> {
    let names = Names::find(dev)?;
    map::prepare(dev, &names)?;
    let map = Map::read(dev, names, info)?;
    let config = map.caps.default_config();
    (map.write(dev, None, &config)).context("setting the camera to its default configuration")?;
    let features = map.vendor(dev);
    Ok((map, config, features))
}

impl Camera for GenicamCamera {
    fn capabilities(&self) -> CameraCapabilities {
        self.shared.map().caps.clone()
    }

    fn config(&self) -> CameraConfig {
        lock(&self.shared.state).config.clone()
    }

    fn configure(&self, config: &CameraConfig) -> Result<()> {
        let shared = &self.shared;
        // Held first, so that what the camera can do isn't read again under the check.
        let link = lock(&shared.link);
        let map = shared.map();
        map.caps.check(config)?;
        let applied = map.caps.rounded(config);
        let (old, busy) = {
            let s = lock(&shared.state);
            if let Some(gone) = &s.gone {
                return Err(disconnected(gone));
            }
            (s.config.clone(), s.mode != Mode::Still)
        };
        if busy && !old.same_stream(&applied) {
            return Err(Error::busy(
                "the camera is streaming; stop it to change its frames",
            ));
        }
        let dev = link.device.as_deref().ok_or_else(closed)?;
        if let Err(e) = map.write(dev, Some(&old), &applied) {
            // Put back what was written, as it was.
            let _ = map.write(dev, Some(&applied), &old);
            return Err(e.context("configuring the camera"));
        }
        let now = shared.clock.now();
        let ended = {
            let mut s = lock(&shared.state);
            let once =
                applied.exposure_auto == Auto::Once || applied.white_balance_auto == Auto::Once;
            let autos = |c: &CameraConfig| (c.exposure_auto, c.white_balance_auto);
            if once || autos(&applied) != autos(&old) {
                s.auto_since = now;
                s.next_poll = None;
            }
            let (settling, ended) = match (once, s.settling.take()) {
                (true, Some(run)) => (Some(Settling { since: now, ..run }), None),
                (true, None) => (
                    Some(Settling {
                        done: Cancel::new(),
                        since: now,
                    }),
                    None,
                ),
                (false, run) => (None, run),
            };
            s.settling = settling;
            s.config = applied.clone();
            ended
        };
        if let Some(expect) = lock(&shared.frames).expect.as_mut() {
            expect.exposure = applied.exposure;
            expect.gain = applied.frame_gain();
        }
        drop(link);
        shared
            .events
            .emit(CameraEvent::Configured { config: applied });
        if let Some(run) = ended {
            run.done.cancel();
        }
        shared.signal.wake.poke();
        Ok(())
    }

    fn start(&self, sink: Arc<dyn FrameSink>) -> Result<()> {
        let shared = &self.shared;
        let mut link = lock(&shared.link);
        let config = {
            let mut s = lock(&shared.state);
            if let Some(gone) = &s.gone {
                return Err(disconnected(gone));
            }
            match s.mode {
                Mode::Still => {}
                Mode::Snapping => return Err(Error::busy("the camera is snapping a frame")),
                Mode::Starting | Mode::Streaming => {
                    return Err(Error::busy("the camera is streaming already"));
                }
            }
            s.mode = Mode::Starting;
            s.config.clone()
        };
        let started = shared.grab(&mut link, &config, Some(sink), None);
        let mut s = lock(&shared.state);
        if let Err(e) = started {
            s.mode = Mode::Still;
            return Err(e);
        }
        s.mode = Mode::Streaming;
        s.stream_since = shared.clock.now();
        s.next_poll = None;
        drop(s);
        drop(link);
        shared.events.emit(CameraEvent::Started);
        shared.signal.wake.poke();
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        self.end_stream(true)
    }

    fn is_streaming(&self) -> bool {
        lock(&self.shared.state).mode == Mode::Streaming
    }

    fn snap(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        if cancel.is_cancelled() {
            return Err(Error::cancelled("the snap was cancelled"));
        }
        let shared = &self.shared;
        let config = {
            let mut s = lock(&shared.state);
            if let Some(gone) = &s.gone {
                return Err(disconnected(gone));
            }
            if s.mode != Mode::Still {
                return Err(Error::busy("the camera is streaming; stop it to snap"));
            }
            s.mode = Mode::Snapping;
            s.config.clone()
        };
        let snapped = shared.snap(&config, timeout, cancel);
        lock(&shared.state).mode = Mode::Still;
        snapped
    }

    fn trigger(&self) -> Result<()> {
        let shared = &self.shared;
        let link = lock(&shared.link);
        {
            let s = lock(&shared.state);
            if let Some(gone) = &s.gone {
                return Err(disconnected(gone));
            }
            if s.mode != Mode::Streaming {
                return Err(Error::invalid_argument("the camera isn't streaming"));
            }
            if s.config.trigger != Trigger::Software {
                return Err(Error::invalid_argument(
                    "the camera isn't set to a software trigger",
                ));
            }
        }
        shared.fire(&link)?;
        drop(link);
        // The keeper watches for the frame.
        shared.signal.wake.poke();
        Ok(())
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<CameraConfig> {
        let shared = &self.shared;
        let done = {
            let s = lock(&shared.state);
            if let Some(gone) = &s.gone {
                return Err(disconnected(gone));
            }
            match &s.settling {
                None => return Ok(s.config.clone()),
                Some(run) => run.done.clone(),
            }
        };
        let wake = Cancel::new();
        let woken = wake.clone();
        let _done = done.on_cancel(move || woken.cancel());
        let woken = wake.clone();
        let _cancelled = cancel.on_cancel(move || woken.cancel());
        let clock = &*shared.clock;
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
        lock(&self.shared.state).features.clone()
    }

    fn feature(&self, name: &str) -> Result<Value> {
        let shared = &self.shared;
        {
            let s = lock(&shared.state);
            Feature::find(&s.features, name)?;
            if let Some(gone) = &s.gone {
                return Err(disconnected(gone));
            }
        }
        let link = lock(&shared.link);
        let dev = link.device.as_deref().ok_or_else(closed)?;
        let value = dev.get(name).with_context(|| format!("reading {name}"))?;
        Ok(map::to_json(&value))
    }

    /// Sets the feature, and reads what the camera can do again if its value changed: at once
    /// while the camera is still, before [`CameraEvent::FeatureSet`] says so, and as the
    /// stream stops while it streams (ADR-0038). A configuration the camera no longer takes
    /// is fitted to it, said as `Configured` after `FeatureSet`. A read again that fails
    /// leaves the feature set and the camera as it was configured, and is said as its error;
    /// the next set while the camera is still reads it again, as does the next stream's stop.
    fn set_feature(&self, name: &str, value: &Value) -> Result<()> {
        let shared = &self.shared;
        let feature = Feature::find(&lock(&shared.state).features, name)?.clone();
        if !feature.writable {
            return Err(Error::invalid_argument(format!("{name} is read only")));
        }
        feature.check(value)?;
        let given = map::from_json(&feature.kind, value)?;
        let link = lock(&shared.link);
        let (streaming, stale, config, features) = {
            let s = lock(&shared.state);
            if let Some(gone) = &s.gone {
                return Err(disconnected(gone));
            }
            let streaming = s.mode != Mode::Still;
            (streaming, s.stale, s.config.clone(), s.features.clone())
        };
        let dev = link.device.as_deref().ok_or_else(closed)?;
        if streaming {
            let now = dev
                .feature(name)
                .with_context(|| format!("reading {name}"))?;
            if !now.is_some_and(|info| info.writable) {
                let mut s = lock(&shared.state);
                if let Some(f) = s.features.iter_mut().find(|f| f.name == name) {
                    f.while_streaming = false;
                }
                return Err(Error::busy(format!(
                    "{name} can't be set while the camera streams"
                )));
            }
        }
        // A set to the value the camera has already changes nothing it can do.
        let before = dev.get(name).ok();
        map::set(dev, name, given)?;
        let changed = before.is_none_or(|before| dev.get(name).ok() != Some(before));
        let read_now = !streaming && (changed || stale);
        let reread = read_now.then(|| shared.reread(dev, &config, &features));
        let (configured, failed) = {
            let mut s = lock(&shared.state);
            s.set.retain(|(set, _)| set != name);
            s.set.push((name.to_owned(), value.clone()));
            s.stale |= changed && streaming;
            match reread {
                None => (None, None),
                Some(Ok(reread)) => {
                    let changed = shared.take_in(&mut s, reread);
                    let said = changed.caps || changed.config;
                    (said.then(|| s.config.clone()), None)
                }
                Some(Err(e)) => {
                    s.stale = true;
                    (None, Some(e))
                }
            }
        };
        drop(link);
        shared.events.emit(CameraEvent::FeatureSet {
            name: name.to_owned(),
            value: value.clone(),
        });
        if let Some(config) = configured {
            shared.events.emit(CameraEvent::Configured { config });
        }
        match failed {
            Some(e) => Err(e.context(format!(
                "{name} was set, and then reading what the camera can do again"
            ))),
            None => Ok(()),
        }
    }

    fn subscribe(&self) -> Receiver<CameraEvent> {
        self.shared.events.subscribe()
    }

    /// Itself, for a provider that wants [`GenicamCamera::info`].
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

impl Drop for GenicamCamera {
    /// Stops the stream, ends the keeper, closes the camera, and lets it go: what it can do
    /// isn't read again for a camera that is closing.
    fn drop(&mut self) {
        let _ = self.end_stream(false);
        lock(&self.shared.state).shut = true;
        self.shared.signal.wake.poke();
        if let Some(keeper) = self.keeper.take() {
            let _ = keeper.join();
        }
        {
            let mut link = lock(&self.shared.link);
            if let Some(grab) = link.grab.take() {
                let _ = grab.stop();
            }
            link.device = None;
        }
        self.held.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeSdk, Shape};
    use tetera_core::ManualClock;
    use tetera_hal::Stepped;

    /// What the fake camera of every standard feature can do, and its configuration.
    fn full() -> (CameraCapabilities, CameraConfig) {
        let clock = Arc::new(ManualClock::default());
        let sdk = Arc::new(FakeSdk::new(clock.clone(), Shape::Full));
        let camera = GenicamCamera::open(sdk, None, clock).expect("it opens");
        (camera.capabilities(), camera.config())
    }

    fn span(min: f64, max: f64) -> Stepped {
        Stepped {
            span: Span { min, max },
            step: None,
        }
    }

    #[test]
    fn a_configuration_it_takes_is_fitted_to_itself() {
        let (caps, config) = full();
        assert_eq!(fit(&caps, &config), config);
    }

    #[test]
    fn each_value_is_brought_within_what_the_camera_can_do_now() {
        let (mut caps, config) = full();
        let config = CameraConfig {
            exposure: Duration::from_millis(5),
            gain: Some(2.0),
            white_balance: Some(WhiteBalance {
                red: 0.5,
                green: 1.0,
                blue: 3.0,
            }),
            frame_rate: Some(200.0),
            ..config
        };
        assert_eq!(caps.check(&config).map_err(|e| e.to_string()), Ok(()));
        for mode in &mut caps.modes {
            for f in &mut mode.formats {
                f.exposure_ms = span(6.0, 9.0);
            }
        }
        caps.gain = Some(span(2.5, 4.0));
        caps.frame_rate = Some(span(1.0, 100.0));
        if let Some(balance) = &mut caps.white_balance {
            balance.ratio = span(1.0, 2.0);
        }
        let fitted = fit(&caps, &config);
        assert_eq!(fitted.exposure, Duration::from_millis(6));
        assert_eq!(fitted.gain, Some(2.5));
        assert_eq!(fitted.frame_rate, Some(100.0));
        assert_eq!(
            fitted.white_balance,
            Some(WhiteBalance {
                red: 1.0,
                green: 1.0,
                blue: 2.0
            })
        );
        assert_eq!(
            CameraConfig {
                exposure: config.exposure,
                gain: config.gain,
                white_balance: config.white_balance,
                frame_rate: config.frame_rate,
                ..fitted
            },
            config,
            "and nothing else changes"
        );
    }

    #[test]
    fn a_setting_the_camera_no_longer_has_is_let_go_and_one_it_has_now_is_given() {
        let (mut caps, config) = full();
        let config = CameraConfig {
            exposure_auto: Auto::Continuous,
            white_balance_auto: Auto::Continuous,
            frame_rate: Some(20.0),
            ..config
        };
        assert_eq!(caps.check(&config).map_err(|e| e.to_string()), Ok(()));
        caps.gain = None;
        let balance = caps.white_balance.take().expect("a white balance");
        caps.exposure_auto.clear();
        caps.frame_rate = None;
        let fitted = fit(&caps, &config);
        assert_eq!(
            (fitted.gain, fitted.white_balance, fitted.frame_rate),
            (None, None, None)
        );
        assert_eq!(
            (fitted.exposure_auto, fitted.white_balance_auto),
            (Auto::Off, Auto::Off)
        );
        assert_eq!(caps.check(&fitted).map_err(|e| e.to_string()), Ok(()));
        // Given them again, the least gain and a neutral balance.
        caps.gain = Some(span(2.0, 4.0));
        caps.white_balance = Some(balance);
        let fitted = fit(
            &caps,
            &CameraConfig {
                gain: None,
                white_balance: None,
                ..fitted
            },
        );
        assert_eq!(fitted.gain, Some(2.0));
        assert_eq!(fitted.white_balance, Some(WhiteBalance::NEUTRAL));
    }

    #[test]
    fn a_configuration_whose_format_is_gone_is_the_default() {
        let (mut caps, config) = full();
        let other = caps.modes[0].formats[1].format;
        let config = CameraConfig {
            format: other,
            ..config
        };
        assert_eq!(caps.check(&config).map_err(|e| e.to_string()), Ok(()));
        caps.modes[0].formats.retain(|f| f.format != other);
        assert_eq!(fit(&caps, &config), caps.default_config());
    }
}
