//! A library's devices, in its library (ADR-0037, P2.25): what the glue keeps of each device
//! it makes, behind the handle the host holds, and what it lends the device of the host's.
//!
//! - **`create`** makes the device by its provider, as the server would, lent a
//!   [`LentClock`], the host's clock across ABI 1, and none of the devices made before it. A
//!   device of another role than its provider's is refused.
//! - **A call** is the HAL trait's, made on the thread the host calls on, with a cancel of its
//!   own, which `abort` cancels from any thread: before the call begins too.
//! - **A camera's frames,** a snap's and those its stream gives the [`LentSink`] it was
//!   started with, are each copied into a buffer the host lends, and delivered: a frame the
//!   host has no buffer for is dropped, and said so in a `Dropped` event.
//! - **Events** are pushed across in order. The glue subscribes to the device twice: it drains
//!   the first channel, and a thread of its own drains it at each event of the second; every
//!   call drains it too before it answers, so that an event the call caused reaches the host
//!   first.
//! - **`close`** drops the device, then ends the lend of its context: its waits on the host's
//!   clock are woken, and the host's functions running on it are waited for.

use crate::abi::{self, Ctx, HostTable, Kind, Status, Str, Value};
use crate::asks::Ask;
use crate::glue::{Current, Host, Slot, State, failed, guarded, host, message, not_abi_1};
use crate::json::Failure;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use tetera_core::{Cancel, Cancelled, Clock, ErrorKind, Frame, MonoTime, Timestamp, UtcTime};
use tetera_ext_api::devices::{DeviceProvider, Setup};
use tetera_ext_api::hal::{CameraEvent, DropReason, FrameSink, IlluminationEvent, StageEvent};
use tetera_ext_api::ui::Values;
use tetera_ext_api::workflow::{Device, Devices};

/// What the glue keeps, whatever a panic left it as.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A library's devices, by the handles the host holds.
pub(crate) struct Table {
    next: u64,
    live: BTreeMap<u64, Arc<Kept>>,
}

impl Table {
    /// None yet: `const`, for a static.
    pub(crate) const fn new() -> Self {
        Self {
            next: 1,
            live: BTreeMap::new(),
        }
    }
}

/// The host's table and a device's context, lent from the device's `create` until its
/// `close` returns, to any of the library's threads at once: each use counted, so that
/// [`Lending::end`] waits for those running.
pub(crate) struct Lending {
    table: *const HostTable,
    dev: Ctx,
    uses: Mutex<Uses>,
    idle: Condvar,
}

/// The uses of a lend: how many run, whether it has ended, and the waits on the host's
/// clock that may be running, by their numbers.
#[derive(Default)]
struct Uses {
    running: usize,
    ended: bool,
    waits: HashSet<u64>,
}

// SAFETY: the host lends its table, which is static, and the device's context, from the
// device's `create` until its `close` returns, to any of the library's threads at once
// (ADR-0037). `with` uses them only while the lend lasts, and `end` waits for every use that
// is running before the lend ends.
#[allow(unsafe_code)]
unsafe impl Send for Lending {}
// SAFETY: as above: the host's device functions may be called from many threads at once.
#[allow(unsafe_code)]
unsafe impl Sync for Lending {}

impl fmt::Debug for Lending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lending")
            .field("ended", &lock(&self.uses).ended)
            .finish_non_exhaustive()
    }
}

impl Lending {
    /// The lend of `table` and the device's context `dev`.
    fn new(table: *const HostTable, dev: Ctx) -> Self {
        Self {
            table,
            dev,
            uses: Mutex::new(Uses::default()),
            idle: Condvar::new(),
        }
    }

    /// What `f` gives of the host's table and the device's context, called with them while
    /// the lend lasts, on any thread: none once it has ended.
    #[allow(unsafe_code)]
    fn with<R>(&self, f: impl FnOnce(&HostTable, Ctx) -> R) -> Option<R> {
        {
            let mut uses = lock(&self.uses);
            if uses.ended {
                return None;
            }
            uses.running += 1;
        }
        let _done = Used(self);
        // SAFETY: the table is the host's, which is static, and the lend hasn't ended: `end`
        // waits for this use before it returns.
        Some(f(unsafe { &*self.table }, self.dev))
    }

    /// Ends the lend: no use begins from now on, the waits on the host's clock that may be
    /// running are woken, and the uses running are waited for.
    #[allow(unsafe_code)]
    pub(crate) fn end(&self) {
        let waits = {
            let mut uses = lock(&self.uses);
            if uses.ended {
                return;
            }
            uses.ended = true;
            uses.waits.iter().copied().collect::<Vec<_>>()
        };
        for wait in waits {
            // SAFETY: the lend hasn't ended until this returns, so the table and the context
            // are still the host's; `wake` may be called from any thread.
            unsafe { ((*self.table).wake)(self.dev, wait) };
        }
        let mut uses = lock(&self.uses);
        while uses.running > 0 {
            uses = (self.idle.wait(uses)).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// A use of a lend, counted until it drops.
struct Used<'a>(&'a Lending);

impl Drop for Used<'_> {
    fn drop(&mut self) {
        let mut uses = lock(&self.0.uses);
        uses.running -= 1;
        if uses.running == 0 {
            self.0.idle.notify_all();
        }
    }
}

/// Ends a lend as it drops, unless it is kept: on every way out of `create` but making the
/// device.
struct Ending(Option<Arc<Lending>>);

impl Ending {
    /// The lend, kept: it lasts until `close`.
    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for Ending {
    fn drop(&mut self) {
        if let Some(lend) = self.0.take() {
            lend.end();
        }
    }
}

/// The host's clock, lent across ABI 1: what a library's device keeps its time by. Once its
/// device has closed, it reads the last time it read, and its waits end at once, cancelled.
#[derive(Debug)]
pub(crate) struct LentClock {
    lend: Arc<Lending>,
    last: Mutex<Timestamp>,
}

impl Clock for LentClock {
    fn now(&self) -> MonoTime {
        self.stamp().mono
    }

    fn utc(&self) -> UtcTime {
        self.stamp().utc
    }

    #[allow(unsafe_code)]
    fn stamp(&self) -> Timestamp {
        let (mut mono, mut utc) = (0, 0);
        // SAFETY: the host lends its table and the device's context while the lend lasts;
        // both places outlive the call to `stamp`.
        let read =
            (self.lend).with(|t, dev| unsafe { (t.stamp)(dev, &raw mut mono, &raw mut utc) });
        let mut last = lock(&self.last);
        if read == Some(Status::OK) && mono >= last.mono.0 {
            *last = Timestamp {
                mono: MonoTime(mono),
                utc: UtcTime::from_unix_nanos(utc),
            };
        }
        *last
    }

    #[allow(unsafe_code)]
    fn wait_until(&self, deadline: MonoTime, cancel: &Cancel) -> Result<MonoTime, Cancelled> {
        if cancel.is_cancelled() {
            return Err(Cancelled);
        }
        // SAFETY: as for `stamp`.
        let wait = (self.lend).with(|t, dev| unsafe { (t.begin)(dev) });
        let Some(wait) = wait.filter(|&wait| wait != 0) else {
            return Err(Cancelled);
        };
        lock(&self.lend.uses).waits.insert(wait);
        let lend = self.lend.clone();
        let wake = move || {
            // SAFETY: as for `stamp`; `wake` may be called from any thread.
            lend.with(|t, dev| unsafe { (t.wake)(dev, wait) });
        };
        let woken = cancel.on_cancel(wake);
        let mut woke = 0;
        // SAFETY: as for `stamp`; the time's place outlives the call to `wait`.
        let waited =
            (self.lend).with(|t, dev| unsafe { (t.wait)(dev, wait, deadline.0, &raw mut woke) });
        drop(woken);
        lock(&self.lend.uses).waits.remove(&wait);
        match waited {
            Some(Status::OK) => Ok(MonoTime(woke)),
            _ => Err(Cancelled),
        }
    }
}

/// A call's cancels, by its number: those running, and those aborted before they began, the
/// last [`ABORTED`] of them, as an abort that comes after its call has ended is kept too.
#[derive(Default)]
struct Calls {
    live: HashMap<u64, Cancel>,
    aborted: BTreeSet<u64>,
}

/// How many aborts of calls that haven't begun a device keeps: the host numbers its calls in
/// order, so the oldest are let go of first.
const ABORTED: usize = 256;

/// What a device's events are read from first: the channel the glue drains.
enum Truth {
    Camera(Receiver<CameraEvent>),
    Stage(Receiver<StageEvent>),
    Light(Receiver<IlluminationEvent>),
    None,
}

/// What a device's calls, its sink and its events share: the lend of its context, the
/// channel its events are drained from, and its calls' cancels.
pub(crate) struct Link {
    lend: Arc<Lending>,
    truth: Mutex<Truth>,
    calls: Mutex<Calls>,
}

/// What came of a frame sent to the host.
enum Sent {
    /// Delivered.
    Delivered,
    /// The host had no buffer free: the frame is dropped.
    NoBuffer,
    /// Its call or its stream has ended, or the device has: the frame is dropped.
    Gone,
}

impl Link {
    /// The cancel of call `number`, as it begins: cancelled, if it was aborted first.
    fn begin(&self, number: u64) -> Cancel {
        let mut calls = lock(&self.calls);
        let cancel = Cancel::new();
        if calls.aborted.remove(&number) {
            cancel.cancel();
        }
        calls.live.insert(number, cancel.clone());
        cancel
    }

    /// Ends call `number`: an abort finds nothing of it from now on.
    fn end(&self, number: u64) {
        lock(&self.calls).live.remove(&number);
    }

    /// Aborts call `number`: its cancel given on a thread of its own, as what the call does
    /// as it is cancelled may call the host; or, before it begins, as it begins.
    fn abort(&self, number: u64) {
        let cancel = {
            let mut calls = lock(&self.calls);
            match calls.live.get(&number) {
                Some(cancel) => cancel.clone(),
                None => {
                    calls.aborted.insert(number);
                    while calls.aborted.len() > ABORTED {
                        calls.aborted.pop_first();
                    }
                    return;
                }
            }
        };
        let thread = std::thread::Builder::new().name("tetera-ext-abort".into());
        let given = cancel.clone();
        if thread.spawn(move || given.cancel()).is_err() {
            cancel.cancel();
        }
    }

    /// Pushes the device's events across, in order, as they came.
    fn drain(&self) {
        let truth = lock(&self.truth);
        self.drain_from(&truth);
    }

    /// Pushes the events in `truth` across, in order.
    fn drain_from(&self, truth: &Truth) {
        fn next<E: Serialize>(events: &Receiver<E>) -> Option<String> {
            let event = events.try_recv().ok()?;
            Some(serde_json::to_string(&event).unwrap_or_default())
        }
        loop {
            let json = match truth {
                Truth::Camera(events) => next(events),
                Truth::Stage(events) => next(events),
                Truth::Light(events) => next(events),
                Truth::None => None,
            };
            match json {
                Some(json) if !json.is_empty() => self.push(&json),
                Some(_) => {}
                None => return,
            }
        }
    }

    /// Pushes `json`, an event, across.
    #[allow(unsafe_code)]
    fn push(&self, json: &str) {
        // SAFETY: the host lends its table and the device's context while the lend lasts;
        // the text outlives the call to `event`.
        (self.lend).with(|t, dev| unsafe { (t.event)(dev, Str::of(json)) });
    }

    /// Says that a frame was dropped, as the host had no buffer for it: after the events
    /// before it.
    fn dropped(&self) {
        let truth = lock(&self.truth);
        self.drain_from(&truth);
        let event = CameraEvent::Dropped {
            count: 1,
            reason: DropReason::NoBuffer,
        };
        if let Ok(json) = serde_json::to_string(&event) {
            self.push(&json);
        }
    }

    /// Sends `frame` to the host, for call `call`: copied into a buffer the host lends, and
    /// delivered.
    #[allow(unsafe_code)]
    fn send(&self, call: u64, frame: &Frame) -> Sent {
        let json = (serde_json::to_string(frame.layout()))
            .and_then(|layout| Ok((layout, serde_json::to_string(frame.meta())?)));
        let Ok((layout, meta)) = json else {
            return Sent::Gone;
        };
        let mut out = Value::NONE;
        // SAFETY: the host lends its table and the device's context while the lend lasts;
        // the layout and the value's place outlive the call to `frame`.
        let lent = (self.lend)
            .with(|t, dev| unsafe { (t.frame)(dev, call, Str::of(&layout), &raw mut out) });
        match lent {
            Some(Status::OK) => {}
            Some(Status::FAILED) => return Sent::NoBuffer,
            _ => return Sent::Gone,
        }
        let samples = frame.data();
        if out.data.is_null() {
            return Sent::Gone;
        }
        let fits = out.kind == Kind::BYTES && out.len == samples.len();
        if fits {
            // SAFETY: the host lends `len` bytes at `data`, not null, writable, for this
            // frame alone, until they are given back through `deliver`.
            let lent = unsafe { std::slice::from_raw_parts_mut(out.data, out.len) };
            lent.copy_from_slice(samples);
        }
        // Given back unused, if it doesn't fit the frame.
        let meta = if fits { meta.as_str() } else { "" };
        // SAFETY: as above; the value and its metadata outlive the call to `deliver`.
        let delivered = (self.lend)
            .with(|t, dev| unsafe { (t.deliver)(dev, call, &raw const out, Str::of(meta)) });
        match (fits, delivered) {
            (true, Some(Status::OK)) => Sent::Delivered,
            _ => Sent::Gone,
        }
    }
}

/// Where a library's camera streams to: the host's sink, across ABI 1, for the stream that
/// the call `stream` began. Its frames are each copied into a buffer the host lends. Once the
/// camera lets go of it, the host is told the stream has ended.
struct LentSink {
    link: Arc<Link>,
    stream: u64,
}

impl FrameSink for LentSink {
    fn deliver(&self, frame: Frame) {
        if let Sent::NoBuffer = self.link.send(self.stream, &frame) {
            self.link.dropped();
        }
    }
}

impl Drop for LentSink {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        let stream = self.stream;
        // SAFETY: the host lends its table and the device's context while the lend lasts.
        (self.link.lend).with(|t, dev| unsafe { (t.ended)(dev, stream) });
    }
}

/// A device the glue keeps: the device, and its link to the host.
pub(crate) struct Kept {
    device: Device,
    link: Arc<Link>,
}

impl Kept {
    /// `device`, lent `lend`: its events followed, by a thread of its own if one can be had.
    /// Why there is none, if there isn't.
    fn new(device: Device, lend: Arc<Lending>) -> (Self, Option<String>) {
        let truth = match &device {
            Device::Camera(camera) => Truth::Camera(camera.subscribe()),
            Device::Stage(stage) => Truth::Stage(stage.subscribe()),
            Device::Illumination(light) => Truth::Light(light.subscribe()),
            _ => Truth::None,
        };
        let link = Arc::new(Link {
            lend,
            truth: Mutex::new(truth),
            calls: Mutex::new(Calls::default()),
        });
        let rung = match &device {
            Device::Camera(camera) => ring(camera.subscribe(), &link),
            Device::Stage(stage) => ring(stage.subscribe(), &link),
            Device::Illumination(light) => ring(light.subscribe(), &link),
            _ => Ok(()),
        };
        let why = rung.err().map(|e| {
            format!("a device's events cross only as its calls answer: no thread for them: {e}")
        });
        (Self { device, link }, why)
    }

    /// The answer to `ask`, call `number`, on this thread, `cancel` its cancel.
    fn answer(&self, ask: Ask, cancel: &Cancel, number: u64) -> Result<serde_json::Value, Failure> {
        use Ask::*;
        let link = &self.link;
        match (&self.device, ask) {
            (Device::Camera(c), CameraCapabilities) => json(c.capabilities()),
            (Device::Camera(c), CameraConfig) => json(c.config()),
            (Device::Camera(c), CameraConfigure { config }) => done(c.configure(&config)),
            (Device::Camera(c), CameraStart) => {
                let sink = LentSink {
                    link: link.clone(),
                    stream: number,
                };
                done(c.start(Arc::new(sink)))
            }
            (Device::Camera(c), CameraStop) => done(c.stop()),
            (Device::Camera(c), CameraIsStreaming) => json(c.is_streaming()),
            (Device::Camera(c), CameraSnap { timeout }) => {
                let frame = c.snap(timeout, cancel).map_err(|e| Failure::of(&e))?;
                match link.send(number, &frame) {
                    Sent::Delivered => Ok(serde_json::Value::Null),
                    Sent::NoBuffer => Err(Failure {
                        kind: ErrorKind::Busy,
                        ..Failure::internal("the host had no buffer free for its frame")
                    }),
                    Sent::Gone => Err(Failure {
                        kind: ErrorKind::Cancelled,
                        ..Failure::internal("its call ended before its frame was delivered")
                    }),
                }
            }
            (Device::Camera(c), CameraTrigger) => done(c.trigger()),
            (Device::Camera(c), CameraWait { timeout }) => answered(c.wait(timeout, cancel)),
            (Device::Camera(c), CameraFeatures) => json(c.features()),
            (Device::Camera(c), CameraFeature { name }) => answered(c.feature(&name)),
            (Device::Camera(c), CameraSetFeature { name, value }) => {
                done(c.set_feature(&name, &value))
            }
            (Device::Stage(s), StageCapabilities) => json(s.capabilities()),
            (Device::Stage(s), StageReading) => answered(s.reading()),
            (Device::Stage(s), StageMoveTo { target, speed }) => done(s.move_to(target, speed)),
            (Device::Stage(s), StageMoveBy { delta, speed }) => done(s.move_by(delta, speed)),
            (Device::Stage(s), StageJog { velocity }) => done(s.jog(velocity)),
            (Device::Stage(s), StageStopJog) => done(s.stop_jog()),
            (Device::Stage(s), StageHalt) => done(s.halt()),
            (Device::Stage(s), StageHome) => done(s.home()),
            (Device::Stage(s), StageWait { timeout }) => answered(s.wait(timeout, cancel)),
            (Device::Stage(s), StageBacklash) => json(s.backlash()),
            (Device::Stage(s), StageSetBacklash { backlash }) => done(s.set_backlash(backlash)),
            (Device::Illumination(l), LightCapabilities) => json(l.capabilities()),
            (Device::Illumination(l), LightState { channel }) => answered(l.state(&channel)),
            (Device::Illumination(l), LightSet { channel, state }) => done(l.set(&channel, state)),
            (Device::Illumination(l), LightOn { channel }) => done(l.on(&channel)),
            (Device::Illumination(l), LightOff { channel }) => done(l.off(&channel)),
            (Device::Illumination(l), LightSetLevel { channel, level }) => {
                done(l.set_level(&channel, level))
            }
            (
                Device::Illumination(l),
                LightFlash {
                    channel,
                    level,
                    duration,
                },
            ) => done(l.flash(&channel, level, duration)),
            (Device::Illumination(l), LightWait { timeout }) => answered(l.wait(timeout, cancel)),
            (device, ask) => Err(Failure::internal(format!(
                "a device's call that isn't ABI 1's: a {} has no call `{}`",
                device.role(),
                ask.name()
            ))),
        }
    }
}

/// Follows a device's events on a thread of its own: at each of `doorbell`'s, `link`'s
/// channel is drained, until the device has gone.
fn ring<E: Send + 'static>(doorbell: Receiver<E>, link: &Arc<Link>) -> std::io::Result<()> {
    let link = link.clone();
    let thread = std::thread::Builder::new().name("tetera-ext-events".into());
    thread
        .spawn(move || {
            for _ in doorbell.iter() {
                link.drain();
            }
        })
        .map(drop)
}

/// `value`, as JSON.
fn json(value: impl Serialize) -> Result<serde_json::Value, Failure> {
    serde_json::to_value(value)
        .map_err(|e| Failure::internal(format!("an answer won't serialise: {e}")))
}

/// What a call that answers nothing answers, once `result` is done.
fn done(result: tetera_core::Result<()>) -> Result<serde_json::Value, Failure> {
    result
        .map(|()| serde_json::Value::Null)
        .map_err(|e| Failure::of(&e))
}

/// What a call answers, once `result` is done.
fn answered(result: tetera_core::Result<impl Serialize>) -> Result<serde_json::Value, Failure> {
    json(result.map_err(|e| Failure::of(&e))?)
}

/// The provider of `kind`, from the registrar the extension was installed in.
pub(crate) fn provider(state: &State, kind: &str) -> Result<Arc<dyn DeviceProvider>, Failure> {
    let registrar = state.registrar("a device")?;
    let registered = registrar.devices().get(kind).ok_or_else(|| Failure {
        kind: ErrorKind::NotFound,
        ..Failure::internal(format!("it has no device `{kind}`"))
    })?;
    Ok(registered.item.clone())
}

/// A device of `kind`, made with `settings`, as JSON, lent the host `host` and the device's
/// context `dev`: its handle. Or why it isn't, and a warning if it is but its events cross
/// only as its calls answer.
fn made(
    state: &State,
    host: &Host<'_>,
    kind: &str,
    settings: &str,
    dev: Ctx,
) -> Result<u64, Failure> {
    let provider = provider(state, kind)?;
    let settings: Values = serde_json::from_str(settings)
        .map_err(|e| Failure::invalid(format!("its settings aren't a JSON object: {e}")))?;
    let lend = Arc::new(Lending::new(host.table(), dev));
    let ending = Ending(Some(lend.clone()));
    let clock = Arc::new(LentClock {
        lend: lend.clone(),
        last: Mutex::new(Timestamp::default()),
    });
    let made = Devices::new();
    let setup = Setup {
        clock,
        settings,
        devices: &made,
    };
    let device = provider.create(&setup).map_err(|e| Failure::of(&e))?;
    let role = provider.descriptor().role;
    if device.role() != role {
        return Err(Failure::internal(format!(
            "device `{kind}` made a {}, where it provides a {role}",
            device.role()
        )));
    }
    let (kept, warning) = Kept::new(device, lend);
    ending.keep();
    if let Some(warning) = warning {
        host.log(abi::level::WARN, &warning);
    }
    let mut table = state.devices();
    let handle = table.next;
    table.next += 1;
    table.live.insert(handle, Arc::new(kept));
    Ok(handle)
}

/// The device `device`, kept: none if `create` didn't make it, or `close` has dropped it.
fn kept(state: &State, device: u64) -> Result<Arc<Kept>, Failure> {
    let kept = state.devices().live.get(&device).cloned();
    kept.ok_or_else(|| {
        Failure::internal(format!(
            "there is no device {device}: `create` didn't make it, or `close` dropped it"
        ))
    })
}

/// The answer to `request`, as JSON, call `number` of device `device`: its events pushed
/// across first.
fn asked(state: &State, device: u64, number: u64, request: &str) -> Result<String, Failure> {
    let kept = kept(state, device)?;
    let ask: Ask = serde_json::from_str(request)
        .map_err(|e| Failure::internal(format!("a device's call that isn't ABI 1's: {e}")))?;
    let cancel = kept.link.begin(number);
    let answered = {
        let _ended = CallEnded(&kept.link, number);
        kept.answer(ask, &cancel, number)
    };
    kept.link.drain();
    let answer = answered?;
    serde_json::to_string(&answer)
        .map_err(|e| Failure::internal(format!("an answer won't serialise: {e}")))
}

/// A call of a device's, ended as this drops: on every way out of it.
struct CallEnded<'a>(&'a Link, u64);

impl Drop for CallEnded<'_> {
    fn drop(&mut self) {
        self.0.end(self.1);
    }
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn create<S: Slot>(
    table: *const HostTable,
    ctx: Ctx,
    kind: Str,
    settings: Str,
    dev: Ctx,
    device: *mut u64,
) -> Status {
    // SAFETY: the host lends its table, its context and both texts for this call.
    let (host, texts) = unsafe { (host(table, ctx), [kind.as_str(), settings.as_str()]) };
    let Some(host) = host else {
        return Status::FAILED;
    };
    let _current = Current::of(host.lend());
    guarded(&host, || {
        let ([Some(kind), Some(settings)], false, false) = (texts, device.is_null(), dev.is_null())
        else {
            return failed(
                &host,
                Failure::internal(
                    "the call to `create` isn't ABI 1's: a text that isn't UTF-8, or no context \
                     or place for the device",
                ),
            );
        };
        match made(S::state(), &host, kind, settings, dev) {
            Ok(handle) => {
                // SAFETY: the host lends the handle's place for this call, checked non-null.
                unsafe { device.write(handle) };
                Status::OK
            }
            Err(failure) => failed(&host, failure),
        }
    })
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn call<S: Slot>(
    table: *const HostTable,
    ctx: Ctx,
    device: u64,
    number: u64,
    request: Str,
) -> Status {
    // SAFETY: the host lends its table, its context and the request for this call.
    let (host, request) = unsafe { (host(table, ctx), request.as_str()) };
    let Some(host) = host else {
        return Status::FAILED;
    };
    let _current = Current::of(host.lend());
    guarded(&host, || {
        let Some(request) = request else {
            return failed(&host, Failure::internal(not_abi_1("call")));
        };
        match asked(S::state(), device, number, request) {
            Ok(json) => host.answer(&json),
            Err(failure) => failed(&host, failure),
        }
    })
}

/// Aborts call `number` of the device `device` of the extension in slot `S`, if it is one:
/// from any thread, at any time, as the host's call is cancelled or abandoned. It waits for
/// nothing of the call's.
pub(crate) extern "C" fn abort<S: Slot>(device: u64, number: u64) -> Status {
    let aborted = catch_unwind(|| {
        let kept = S::state().devices().live.get(&device).cloned();
        if let Some(kept) = kept {
            kept.link.abort(number);
        }
    });
    match aborted {
        Ok(()) => Status::OK,
        Err(_) => Status::PANICKED,
    }
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn close<S: Slot>(table: *const HostTable, ctx: Ctx, device: u64) {
    // SAFETY: the host lends its table and context for this call.
    let host = unsafe { host(table, ctx) };
    let current = host.as_ref().map(|host| Current::of(host.lend()));
    let kept = S::state().devices().live.remove(&device);
    if let Some(kept) = kept {
        let link = kept.link.clone();
        // A call still running keeps the device until it returns.
        let dropped = catch_unwind(AssertUnwindSafe(|| drop(kept)));
        link.lend.end();
        if let (Err(panic), Some(host)) = (dropped, &host) {
            let said = format!(
                "a device panicked as it dropped: {}",
                message(panic.as_ref())
            );
            host.log(abi::level::WARN, &said);
        }
    }
    drop(current);
}
