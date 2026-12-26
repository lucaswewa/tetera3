//! A library's device's context on the host (ADR-0037, P2.25): the [`Side`] the host lends
//! with `create`, which the host's device functions take, from any of the library's threads
//! at once, until the device's `close` returns.
//!
//! - **The clock** is the host's, the device's `Setup`'s: `stamp` reads it, and a wait is
//!   numbered by `begin`, waited by `wait` and woken by `wake`, which the library's clock
//!   calls as its own cancel comes. A device closing ends its waits, and refuses new ones.
//! - **Events** are read as the device's role's, and emitted into its proxy's channels, one a
//!   subscriber, as the HAL's `Events` keeps them.
//! - **Frames:** `frame` lends a buffer from a pool of [`POOL`] the host keeps for the
//!   device's last layout, for a snap's call or a stream; `deliver` takes it back, as the
//!   frame, kept for the snap or given to the stream's sink, or unused. A buffer still lent
//!   when its call or its stream ends, delivered twice, or one the host didn't lend, breaks
//!   the rule that a buffer is given back once, as it is delivered: the host keeps such a
//!   buffer for good, as the library may still write into it, and fails the device.
//! - **A failed device** says why, in an `Error` event, and `Stopped` if it streamed; its
//!   streams end, its proxy refuses its calls from then on, and no event of the library's is
//!   taken after, so that its status says why until it is made again. A subscriber who comes
//!   after is told the `Error` first, as the server's status may follow the device only once
//!   the server has started its camera's stream, which may be what failed it.
//!
//! Each function catches its own panics: a panic is the device's failure, never the server's.

use crate::abi::{Ctx, Kind, Status, Str, Value};
use crate::glue::message;
use crate::host::MAX_OUTPUT;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_core::frame::HostAllocator;
use tetera_core::{
    Cancel, Clock, ErrorKind, Frame, FrameLayout, FrameMeta, FrameMut, FramePool, MonoTime,
};
use tetera_ext_api::hal::{CameraEvent, FrameSink, IlluminationEvent, StageEvent};
use tetera_ext_api::workflow::Role;

/// How many buffers the host keeps for a library's camera's frames, of its last layout.
pub const POOL: usize = 4;

/// A device's subscribers, each with a channel of its own, as the HAL's `Events` keeps them;
/// and, once it has failed, the event that said so, told first to each who comes after.
pub(crate) struct Subscribers<E> {
    listening: Mutex<Listening<E>>,
}

/// A device's subscribers, and its failure.
struct Listening<E> {
    /// Each subscriber's channel, let go of once its receiver has gone.
    senders: Vec<Sender<E>>,
    /// The `Error` that said it failed: none until it has.
    failed: Option<E>,
}

impl<E> Default for Subscribers<E> {
    fn default() -> Self {
        Self {
            listening: Mutex::new(Listening {
                senders: Vec::new(),
                failed: None,
            }),
        }
    }
}

impl<E: Clone> Subscribers<E> {
    /// A new subscriber's channel: every event after it subscribed, and first why the device
    /// failed, if it has.
    pub fn subscribe(&self) -> Receiver<E> {
        let (tx, rx) = channel();
        let mut listening = lock(&self.listening);
        if let Some(failed) = &listening.failed {
            let _ = tx.send(failed.clone());
        }
        listening.senders.push(tx);
        rx
    }

    /// `event`, the library's, to each subscriber still listening: whether it was taken, as
    /// none is once the device has failed, so that none says otherwise after.
    fn emit(&self, event: E) -> bool {
        let mut listening = lock(&self.listening);
        if listening.failed.is_some() {
            return false;
        }
        listening
            .senders
            .retain(|tx| tx.send(event.clone()).is_ok());
        true
    }

    /// That the device failed, `error`, then what follows it, to each subscriber; and `error`
    /// to each who comes after.
    fn fail(&self, error: E, then: Option<E>) {
        let mut listening = lock(&self.listening);
        for event in std::iter::once(error.clone()).chain(then) {
            listening
                .senders
                .retain(|tx| tx.send(event.clone()).is_ok());
        }
        listening.failed = Some(error);
    }
}

/// A device's events, as its role has them.
pub(crate) enum Emitter {
    /// A camera's.
    Camera(Subscribers<CameraEvent>),
    /// A stage's.
    Stage(Subscribers<StageEvent>),
    /// A light's.
    Light(Subscribers<IlluminationEvent>),
}

impl Emitter {
    /// The events of a device of `role`: none, for one ABI 1 takes no device of.
    pub fn of(role: Role) -> Option<Self> {
        match role {
            Role::Camera => Some(Self::Camera(Subscribers::default())),
            Role::Stage => Some(Self::Stage(Subscribers::default())),
            Role::Illumination => Some(Self::Light(Subscribers::default())),
            _ => None,
        }
    }

    /// `json`, an event as its role has them, emitted: whether it was taken, as none is once
    /// the device has failed; or why it isn't one.
    fn emit_json(&self, json: &str) -> Result<bool, String> {
        let read = |e: serde_json::Error| format!("an event that isn't one: {e}");
        Ok(match self {
            Self::Camera(events) => events.emit(serde_json::from_str(json).map_err(read)?),
            Self::Stage(events) => events.emit(serde_json::from_str(json).map_err(read)?),
            Self::Light(events) => events.emit(serde_json::from_str(json).map_err(read)?),
        })
    }

    /// That the device failed, as `kind`, saying `message`; and, if it `streamed`, that its
    /// stream has stopped.
    fn failed(&self, kind: ErrorKind, message: &str, streamed: bool) {
        let message = message.to_owned();
        match self {
            Self::Camera(events) => events.fail(
                CameraEvent::Error { kind, message },
                streamed.then_some(CameraEvent::Stopped),
            ),
            Self::Stage(events) => events.fail(StageEvent::Error { kind, message }, None),
            Self::Light(events) => events.fail(IlluminationEvent::Error { kind, message }, None),
        }
    }
}

/// A library's device, as the host's device functions find it through its context.
pub(crate) struct Side {
    /// What it is, for what is said of it: ``the device `<kind>` of extension `<id>` ``.
    pub what: String,
    /// The host's clock, the device's.
    clock: Arc<dyn Clock>,
    /// Its events.
    pub events: Emitter,
    /// Its waits on the clock.
    waits: Mutex<Waits>,
    /// Its camera's frames.
    frames: Mutex<Frames>,
    /// Why it failed, if it has.
    failed: Mutex<Option<String>>,
}

/// A device's waits on the host's clock, each by its number, from `begin` to the end of its
/// `wait`.
#[derive(Default)]
struct Waits {
    next: u64,
    live: HashMap<u64, Cancel>,
    closing: bool,
}

/// A buffer lent for a frame, to `call`, at `data`.
struct Loan {
    call: u64,
    data: usize,
    frame: FrameMut,
}

/// A device's camera's frames: its pool, the buffers lent from it, and what takes them.
#[derive(Default)]
struct Frames {
    /// The pool of the last layout lent.
    pool: Option<FramePool>,
    /// The buffers lent, in the order lent.
    loans: Vec<Loan>,
    /// The snaps' calls that take a frame, by number, and the frame each was given.
    snaps: HashMap<u64, Option<Frame>>,
    /// The streams, by the number of the call that began each, and their sinks.
    streams: HashMap<u64, Arc<dyn FrameSink>>,
    /// Whether the device is closing, or failed: no buffer is lent then.
    closed: bool,
}

impl Frames {
    /// The buffers still lent to `call`, kept for good: the library may still write into
    /// them. How many there were.
    fn keep_lent_to(&mut self, call: u64) -> usize {
        let (kept, lent): (Vec<Loan>, Vec<Loan>) =
            (self.loans.drain(..)).partition(|loan| loan.call == call);
        self.loans = lent;
        let count = kept.len();
        kept.into_iter()
            .for_each(|loan| std::mem::forget(loan.frame));
        count
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        // What the library still holds is never freed.
        self.loans
            .drain(..)
            .for_each(|loan| std::mem::forget(loan.frame));
    }
}

/// What delivering a buffer came to.
enum Delivered {
    /// Kept for its snap, given back unused, or to be given to this stream's sink.
    Done(Option<(Arc<dyn FrameSink>, Frame)>),
    /// Its call or its stream has ended: the frame is dropped.
    Gone,
    /// It broke the rules, as this says.
    Broke(String),
}

/// What the device's functions take, whatever a panic left them as.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Side {
    /// The context of `what`, on `clock`, its events `events`.
    pub fn new(what: String, clock: Arc<dyn Clock>, events: Emitter) -> Self {
        Self {
            what,
            clock,
            events,
            waits: Mutex::new(Waits {
                next: 1,
                ..Waits::default()
            }),
            frames: Mutex::new(Frames::default()),
            failed: Mutex::new(None),
        }
    }

    /// The context to lend with `create`: this side, which the host keeps until the
    /// device's `close` returns.
    pub fn ctx(self: &Arc<Self>) -> Ctx {
        Arc::as_ptr(self).cast_mut().cast()
    }

    /// Why it failed, if it has.
    pub fn failed(&self) -> Option<String> {
        lock(&self.failed).clone()
    }

    /// Fails it, as `kind`, for `why`, unless it has failed already: it says so in an event,
    /// and its streams end, their sinks let go of. Its proxy refuses its calls from then on.
    pub fn fail(&self, kind: ErrorKind, why: impl Into<String>) {
        let why = why.into();
        {
            let mut failed = lock(&self.failed);
            if failed.is_some() {
                return;
            }
            *failed = Some(why.clone());
        }
        tracing::error!("{} failed: {why}", self.what);
        let streams = {
            let mut frames = lock(&self.frames);
            frames.closed = true;
            std::mem::take(&mut frames.streams)
        };
        // Said under the subscribers' lock, which the library's events take too: none of
        // theirs comes after it.
        self.events.failed(kind, &why, !streams.is_empty());
        drop(streams);
    }

    /// Emits `json`, one of the library's events: OK; FAILED, dropping it, if it isn't one;
    /// CANCELLED once the device has failed, as its proxy says why from then on, and no event
    /// of the library's may say otherwise.
    pub fn emit(&self, json: &str) -> Status {
        match self.events.emit_json(json) {
            Ok(true) => Status::OK,
            Ok(false) => Status::CANCELLED,
            Err(why) => {
                // Perhaps a later HAL's: the device goes on without it.
                tracing::warn!("{}: {why}, dropped", self.what);
                Status::FAILED
            }
        }
    }

    /// Takes a frame for the snap that is call `call`, from now until [`Side::end_snap`].
    pub fn begin_snap(&self, call: u64) {
        lock(&self.frames).snaps.insert(call, None);
    }

    /// The frame given for the snap that is call `call`, if one was, as it ends; and how
    /// many buffers lent to it it kept, which are kept for good.
    pub fn end_snap(&self, call: u64) -> (Option<Frame>, usize) {
        let mut frames = lock(&self.frames);
        let frame = frames.snaps.remove(&call).flatten();
        (frame, frames.keep_lent_to(call))
    }

    /// Gives the frames of the stream that call `call` begins to `sink`, from now until the
    /// stream ends.
    pub fn begin_stream(&self, call: u64, sink: Arc<dyn FrameSink>) {
        lock(&self.frames).streams.insert(call, sink);
    }

    /// Ends the stream that call `call` began, if it hasn't ended: its sink let go of, before
    /// this returns. How many buffers lent to it it kept, which are kept for good.
    pub fn end_stream(&self, call: u64) -> usize {
        let (sink, kept) = {
            let mut frames = lock(&self.frames);
            (frames.streams.remove(&call), frames.keep_lent_to(call))
        };
        drop(sink);
        kept
    }

    /// The streams that haven't ended, by the calls that began them.
    pub fn streams(&self) -> Vec<u64> {
        lock(&self.frames).streams.keys().copied().collect()
    }

    /// Closes it, as its proxy drops: its waits end, and no wait begins or buffer is lent
    /// from now on.
    pub fn close(&self) {
        let waits = {
            let mut waits = lock(&self.waits);
            waits.closing = true;
            waits.live.values().cloned().collect::<Vec<_>>()
        };
        waits.iter().for_each(Cancel::cancel);
        lock(&self.frames).closed = true;
    }

    /// Lets go of what is left once the library has closed the device: its streams' sinks,
    /// and its snaps; a buffer it still holds is kept for good. How many it held.
    pub fn release(&self) -> usize {
        let mut frames = lock(&self.frames);
        let streams = std::mem::take(&mut frames.streams);
        frames.snaps.clear();
        let held = frames.loans.len();
        (frames.loans.drain(..)).for_each(|loan| std::mem::forget(loan.frame));
        frames.pool = None;
        drop(frames);
        drop(streams);
        held
    }

    /// A buffer of `layout` for call `call`'s frame: OK, and `out` set to its bytes; FAILED
    /// if none is free; CANCELLED if the call or its stream has ended, the device is closing
    /// or has failed, or it asked for what isn't a frame, which fails it.
    fn lend(&self, call: u64, layout: &str, out: &mut Value) -> Status {
        let layout = match laid_out(layout) {
            Ok(layout) => layout,
            Err(why) => {
                self.fail(ErrorKind::Internal, format!("it asked for {why}"));
                return Status::CANCELLED;
            }
        };
        let mut frames = lock(&self.frames);
        let taken = frames.snaps.get(&call).is_some_and(Option::is_none)
            || frames.streams.contains_key(&call);
        if frames.closed || !taken {
            return Status::CANCELLED;
        }
        if frames.pool.as_ref().map(FramePool::layout) != Some(&layout) {
            match FramePool::new(layout, POOL, &HostAllocator) {
                Ok(pool) => frames.pool = Some(pool),
                Err(e) => {
                    tracing::warn!("{}: no buffers for its frames: {e}", self.what);
                    return Status::FAILED;
                }
            }
        }
        let Some(Ok(mut frame)) = frames.pool.as_ref().map(FramePool::take) else {
            return Status::FAILED;
        };
        let data = frame.data_mut();
        *out = Value {
            kind: Kind::BYTES,
            data: data.as_mut_ptr(),
            len: data.len(),
            ..Value::NONE
        };
        let data = out.data as usize;
        frames.loans.push(Loan { call, data, frame });
        Status::OK
    }

    /// Takes back the buffer at `data`, lent to call `call`, as its frame, with `meta`; or
    /// unused, without.
    fn take_back(&self, call: u64, data: usize, meta: Option<FrameMeta>) -> Delivered {
        let mut frames = lock(&self.frames);
        let Some(at) = frames.loans.iter().position(|loan| loan.data == data) else {
            return Delivered::Broke(format!(
                "it gave back, for call {call}, a buffer the host didn't lend it, or gave one \
                 back twice"
            ));
        };
        if frames.loans[at].call != call {
            let lent = frames.loans[at].call;
            return Delivered::Broke(format!(
                "it gave back, for call {call}, a buffer lent for call {lent}"
            ));
        }
        let loan = frames.loans.swap_remove(at);
        let Some(meta) = meta else {
            return Delivered::Done(None);
        };
        let mut frame = loan.frame;
        *frame.meta_mut() = meta;
        let frame = frame.freeze();
        if let Some(snap) = frames.snaps.get_mut(&call) {
            if snap.is_some() {
                return Delivered::Broke(format!("it delivered two frames for snap {call}"));
            }
            *snap = Some(frame);
            return Delivered::Done(None);
        }
        match frames.streams.get(&call) {
            Some(sink) => Delivered::Done(Some((sink.clone(), frame))),
            None => Delivered::Gone,
        }
    }

    /// Ends wait `wait`'s number, as its wait has: nothing to wake from now on.
    fn ended_wait(&self, wait: u64) {
        lock(&self.waits).live.remove(&wait);
    }
}

/// The layout `json` says, checked as a frame's: or what it is, to follow "it asked for".
fn laid_out(json: &str) -> Result<FrameLayout, String> {
    let layout: FrameLayout =
        serde_json::from_str(json).map_err(|e| format!("a frame whose layout isn't one: {e}"))?;
    let checked =
        FrameLayout::with_stride(layout.format, layout.width, layout.height, layout.stride)
            .map_err(|e| format!("a frame laid out as no frame is: {}", e.message()))?;
    if checked != layout {
        return Err("a frame laid out as no frame is".into());
    }
    if layout.bytes() > MAX_OUTPUT {
        return Err(format!(
            "a frame of {} bytes, past the most the host lends, {MAX_OUTPUT}",
            layout.bytes()
        ));
    }
    Ok(layout)
}

#[cfg(test)]
thread_local! {
    /// The host's device function to panic in, on this thread: for the tests of its guard.
    pub(crate) static PANIC_IN: std::cell::Cell<Option<&'static str>> =
        const { std::cell::Cell::new(None) };
}

/// Runs `body` on the side `dev` is, as the host's device function `function`: its panic
/// caught, failing the device, and answered `refused`; and `refused` for no context.
#[allow(unsafe_code)]
fn guarded<T>(dev: Ctx, function: &'static str, refused: T, body: impl FnOnce(&Side) -> T) -> T {
    // SAFETY: the host lends the library a `Side` as the device's context with `create`, and
    // keeps it alive until the device's `close` returns, after which the library doesn't use
    // it (ADR-0037). The functions take it shared, as they may run on many threads at once.
    let Some(side) = (unsafe { dev.cast_const().cast::<Side>().as_ref() }) else {
        return refused;
    };
    let ran = catch_unwind(AssertUnwindSafe(|| {
        #[cfg(test)]
        if PANIC_IN.get() == Some(function) {
            panic!("a test's panic in the host's `{function}`");
        }
        body(side)
    }));
    ran.unwrap_or_else(|panic| {
        let said = format!(
            "the host's `{function}` panicked: {}",
            message(panic.as_ref())
        );
        side.fail(ErrorKind::Internal, said);
        refused
    })
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn stamp(dev: Ctx, mono: *mut u64, utc: *mut i64) -> Status {
    guarded(dev, "stamp", Status::FAILED, |side| {
        if mono.is_null() || utc.is_null() {
            return Status::FAILED;
        }
        let now = side.clock.stamp();
        // SAFETY: the library lends both places for the call, checked non-null.
        unsafe {
            mono.write(now.mono.0);
            utc.write(now.utc.unix_nanos());
        }
        Status::OK
    })
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn begin(dev: Ctx) -> u64 {
    guarded(dev, "begin", 0, |side| {
        let mut waits = lock(&side.waits);
        if waits.closing {
            return 0;
        }
        let wait = waits.next;
        waits.next += 1;
        waits.live.insert(wait, Cancel::new());
        wait
    })
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn wait(dev: Ctx, wait: u64, deadline: u64, woke: *mut u64) -> Status {
    guarded(dev, "wait", Status::CANCELLED, |side| {
        let cancel = lock(&side.waits).live.get(&wait).cloned();
        let Some(cancel) = cancel else {
            return Status::CANCELLED;
        };
        let waited = side.clock.wait_until(MonoTime(deadline), &cancel);
        side.ended_wait(wait);
        match waited {
            Ok(at) if !woke.is_null() => {
                // SAFETY: the library lends the place for the call, checked non-null.
                unsafe { woke.write(at.0) };
                Status::OK
            }
            Ok(_) => Status::OK,
            Err(_) => Status::CANCELLED,
        }
    })
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn wake(dev: Ctx, wait: u64) {
    guarded(dev, "wake", (), |side| {
        let cancel = lock(&side.waits).live.get(&wait).cloned();
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
    });
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn event(dev: Ctx, json: Str) -> Status {
    guarded(dev, "event", Status::FAILED, |side| {
        // A failed device's proxy says why from then on: what the device says after isn't
        // taken, so that no event of it says otherwise.
        if side.failed().is_some() {
            return Status::CANCELLED;
        }
        // SAFETY: the library lends the text for the call.
        let Some(json) = (unsafe { json.as_str() }) else {
            tracing::warn!("{}: an event that isn't UTF-8 is dropped", side.what);
            return Status::FAILED;
        };
        side.emit(json)
    })
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn frame(dev: Ctx, call: u64, layout: Str, out: *mut Value) -> Status {
    guarded(dev, "frame", Status::CANCELLED, |side| {
        if out.is_null() {
            side.fail(
                ErrorKind::Internal,
                "it asked for a frame with no place for it",
            );
            return Status::CANCELLED;
        }
        // SAFETY: the library lends the place for the call, checked non-null: it holds
        // something it may read, should what follows panic.
        unsafe { out.write(Value::NONE) };
        // SAFETY: the library lends the text for the call.
        let Some(layout) = (unsafe { layout.as_str() }) else {
            side.fail(
                ErrorKind::Internal,
                "it asked for a frame whose layout isn't UTF-8",
            );
            return Status::CANCELLED;
        };
        let mut lent = Value::NONE;
        let status = side.lend(call, layout, &mut lent);
        // SAFETY: as above.
        unsafe { out.write(lent) };
        status
    })
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn deliver(
    dev: Ctx,
    call: u64,
    value: *const Value,
    meta: Str,
) -> Status {
    guarded(dev, "deliver", Status::FAILED, |side| {
        // SAFETY: the library lends the value and the text for the call; null gives nothing.
        let (value, meta) = unsafe { (value.as_ref(), meta.as_str()) };
        let (Some(value), Some(meta)) = (value, meta) else {
            side.fail(
                ErrorKind::Internal,
                format!("it gave back, for call {call}, no buffer, or metadata that isn't UTF-8"),
            );
            return Status::FAILED;
        };
        let meta = match meta {
            "" => Ok(None),
            meta => serde_json::from_str::<FrameMeta>(meta).map(Some),
        };
        let delivered = match meta {
            Ok(meta) => side.take_back(call, value.data as usize, meta),
            Err(e) => {
                // Given back unused, and the device failed.
                let _ = side.take_back(call, value.data as usize, None);
                Delivered::Broke(format!(
                    "it delivered, for call {call}, metadata that isn't a frame's: {e}"
                ))
            }
        };
        match delivered {
            Delivered::Done(None) => Status::OK,
            Delivered::Done(Some((sink, frame))) => {
                // On the library's thread, outside every lock, as a camera delivers.
                sink.deliver(frame);
                Status::OK
            }
            Delivered::Gone => Status::CANCELLED,
            Delivered::Broke(why) => {
                side.fail(ErrorKind::Internal, why);
                Status::FAILED
            }
        }
    })
}

#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn ended(dev: Ctx, call: u64) {
    guarded(dev, "ended", (), |side| {
        let kept = side.end_stream(call);
        if kept > 0 {
            side.fail(
                ErrorKind::Internal,
                format!(
                    "it kept {kept} buffer(s) of its stream past their delivery: the host keeps \
                     them for good"
                ),
            );
        }
    });
}
