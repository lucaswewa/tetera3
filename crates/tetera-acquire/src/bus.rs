//! The frame bus (ADR-0023): each frame from the camera to whatever needs it, shared, never
//! copied. The camera streams into it as its [`FrameSink`], and publishing never blocks, as
//! the HAL asks of a sink: no reader holds up the camera's thread.
//!
//! - **Lossless** subscribers, [`Lossless`]: every frame, in order, queued. A reader slower
//!   than the stream keeps frames, so the camera runs out of buffers and drops frames before
//!   they reach the bus, and says so (ADR-0006); the queue loses none it is given. A burst
//!   or a recording is one.
//! - **Latest-wins** subscribers, [`Latest`]: a mailbox of one frame, a new frame replacing
//!   one not yet taken, so a slow reader always gets the newest and holds no more. A preview
//!   session is one.
//! - **The first frame exposed at or after a time,** [`FrameBus::first_after`], for
//!   workflows. The bus keeps the newest frame, so one exposed since then comes at once.
//!
//! Every wait is on the bus's [`Clock`], with a timeout and a [`Cancel`].

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;
use tetera_core::{Cancel, Cancelled, Clock, Error, Frame, MonoTime, Result};
use tetera_hal::camera::FrameSink;
use tetera_workflow_api::FrameSource;

/// The value behind `mutex`, even if a thread panicked holding it: every state this crate
/// guards stays whole between its statements.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits on `clock` until `deadline`, or until `wake` or `cancel` is cancelled: the time it
/// woke at, as [`Clock::wait_until`] gives it, or [`Cancelled`] if a token ended it. The
/// caller's `cancel` ends this wait alone: `wake`, which other waits may share, is left as
/// it is.
pub(crate) fn wait(
    clock: &dyn Clock,
    deadline: MonoTime,
    wake: &Cancel,
    cancel: &Cancel,
) -> std::result::Result<MonoTime, Cancelled> {
    let woken = Cancel::new();
    let by = |token: &Cancel| {
        let woken = woken.clone();
        token.on_cancel(move || woken.cancel())
    };
    let _guards = (by(wake), by(cancel));
    clock.wait_until(deadline, &woken)
}

/// A wait for a frame: `look` gives the frame if one is there, or else the token the next
/// frame cancels. It ends with the frame; past `timeout` on `clock` with
/// [`Timeout`](tetera_core::ErrorKind::Timeout), saying what `missing` says; or once
/// `cancel` is cancelled, at once, with [`Cancelled`](tetera_core::ErrorKind::Cancelled).
pub(crate) fn wait_for_frame(
    clock: &dyn Clock,
    timeout: Duration,
    cancel: &Cancel,
    mut look: impl FnMut() -> std::result::Result<Frame, Cancel>,
    missing: impl FnOnce() -> String,
) -> Result<Frame> {
    let deadline = clock.now().saturating_add(timeout);
    loop {
        let wake = match look() {
            Ok(frame) => return Ok(frame),
            Err(wake) => wake,
        };
        if cancel.is_cancelled() {
            return Err(Error::cancelled("the wait for a frame was cancelled"));
        }
        if clock.now() >= deadline {
            return Err(Error::timeout(missing()));
        }
        // Ended by a frame, the cancel or the deadline: either way, it looks again.
        let _ = wait(clock, deadline, &wake, cancel);
    }
}

/// What the bus hands each frame to. It takes the frame at once, never blocking.
trait Subscriber: Send + Sync {
    /// Takes `frame`, just published.
    fn offer(&self, frame: &Frame);
}

struct State {
    subscribers: Vec<Weak<dyn Subscriber>>,
    /// The newest frame published, until the stream ends.
    newest: Option<Frame>,
    published: u64,
}

/// The frame bus, shared as an `Arc`: the camera streams into it, and its subscribers and
/// waits take its frames.
pub struct FrameBus {
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
}

impl fmt::Debug for FrameBus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = lock(&self.state);
        f.debug_struct("FrameBus")
            .field("published", &state.published)
            .field("subscribers", &state.subscribers.len())
            .field("newest", &state.newest.as_ref().map(|n| n.meta().seq))
            .finish_non_exhaustive()
    }
}

impl FrameBus {
    /// A bus with no subscribers and no frame yet, its waits timed on `clock`: the clock
    /// the camera stamps its frames on.
    pub fn new(clock: Arc<dyn Clock>) -> Arc<FrameBus> {
        Arc::new(FrameBus {
            clock,
            state: Mutex::new(State {
                subscribers: Vec::new(),
                newest: None,
                published: 0,
            }),
        })
    }

    /// The clock its waits are timed on.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    fn subscribe(&self, subscriber: Weak<dyn Subscriber>) {
        let mut state = lock(&self.state);
        state.subscribers.retain(|s| s.strong_count() > 0);
        state.subscribers.push(subscriber);
    }

    /// A lossless subscriber: every frame published from now on, in order.
    pub fn subscribe_lossless(&self) -> Lossless {
        let queue = Arc::new(Queue {
            state: Mutex::new(QueueState {
                frames: VecDeque::new(),
                most: 0,
                wake: Cancel::new(),
            }),
        });
        self.subscribe(Arc::downgrade(&queue) as Weak<dyn Subscriber>);
        Lossless {
            queue,
            clock: self.clock.clone(),
        }
    }

    /// A latest-wins subscriber: the newest frame published from now on, not yet taken.
    pub fn subscribe_latest(&self) -> Latest {
        let mailbox = Arc::new(Mailbox {
            state: Mutex::new(MailState {
                frame: None,
                replaced: 0,
                wake: Cancel::new(),
                reader_waits: false,
            }),
        });
        self.subscribe(Arc::downgrade(&mailbox) as Weak<dyn Subscriber>);
        Latest {
            mailbox,
            clock: self.clock.clone(),
        }
    }

    /// Frames published so far.
    pub fn published(&self) -> u64 {
        lock(&self.state).published
    }

    /// The newest frame published, unless the stream has ended since.
    pub fn newest(&self) -> Option<Frame> {
        lock(&self.state).newest.clone()
    }

    /// Hands `frame` to every subscriber, and keeps it as the newest. It never blocks.
    pub fn publish(&self, frame: Frame) {
        let (subscribers, older) = {
            let mut state = lock(&self.state);
            state.subscribers.retain(|s| s.strong_count() > 0);
            state.published += 1;
            let older = state.newest.replace(frame.clone());
            let subscribers: Vec<_> = (state.subscribers.iter())
                .filter_map(Weak::upgrade)
                .collect();
            (subscribers, older)
        };
        // The frame it replaced goes back to its pool outside the bus's lock.
        drop(older);
        for subscriber in subscribers {
            subscriber.offer(&frame);
        }
    }

    /// Forgets the newest frame, as the stream has ended: its buffer goes back to the
    /// camera's pool, and a wait for a frame waits for the next stream's.
    pub fn ended(&self) {
        let newest = lock(&self.state).newest.take();
        drop(newest);
    }

    /// The first frame whose exposure began at or after `t`, on the bus's clock: the newest,
    /// at once, if it began then or later, and otherwise the first to come, however many
    /// come before the wait looks. The bus keeps the newest frame alone, so when more than
    /// one exposed since `t` has come already, the newest of them. Past `timeout`,
    /// [`Timeout`](tetera_core::ErrorKind::Timeout), as while the stream is off; once
    /// `cancel` is cancelled, at once, [`Cancelled`](tetera_core::ErrorKind::Cancelled).
    pub fn first_after(&self, t: MonoTime, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        let first = {
            let mut state = lock(&self.state);
            let newest = state.newest.as_ref();
            if let Some(newest) = newest.filter(|f| f.meta().exposure_start.mono >= t) {
                return Ok(newest.clone());
            }
            // Subscribed under the lock that publishing takes, so no frame comes between
            // the newest looked at and the first waited for.
            let first = Arc::new(First {
                since: t,
                state: Mutex::new((None, Cancel::new())),
            });
            state.subscribers.retain(|s| s.strong_count() > 0);
            state
                .subscribers
                .push(Arc::downgrade(&first) as Weak<dyn Subscriber>);
            first
        };
        let look = || {
            let mut state = lock(&first.state);
            state.0.take().ok_or_else(|| state.1.clone())
        };
        let missing = || format!("no frame exposed since {t:?} came in {timeout:?}");
        wait_for_frame(&*self.clock, timeout, cancel, look, missing)
    }
}

impl FrameSink for FrameBus {
    fn deliver(&self, frame: Frame) {
        self.publish(frame);
    }
}

impl FrameSource for FrameBus {
    /// [`FrameBus::first_after`]: the newest frame exposed since `since`, or the first to
    /// come.
    fn latest(&self, since: MonoTime, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        self.first_after(since, timeout, cancel)
    }
}

/// A wait for the first frame exposed since `since`: the frame, once found, and the token
/// cancelled then.
struct First {
    since: MonoTime,
    state: Mutex<(Option<Frame>, Cancel)>,
}

impl Subscriber for First {
    fn offer(&self, frame: &Frame) {
        if frame.meta().exposure_start.mono < self.since {
            return;
        }
        let found = {
            let mut state = lock(&self.state);
            if state.0.is_some() {
                return;
            }
            state.0 = Some(frame.clone());
            state.1.clone()
        };
        found.cancel();
    }
}

struct Queue {
    state: Mutex<QueueState>,
}

struct QueueState {
    frames: VecDeque<Frame>,
    /// The most frames it has held at once.
    most: usize,
    /// Cancelled, and replaced, at each frame.
    wake: Cancel,
}

impl Subscriber for Queue {
    fn offer(&self, frame: &Frame) {
        let wake = {
            let mut state = lock(&self.state);
            state.frames.push_back(frame.clone());
            state.most = state.most.max(state.frames.len());
            std::mem::replace(&mut state.wake, Cancel::new())
        };
        wake.cancel();
    }
}

/// A lossless subscriber: every frame published since it subscribed, in order. Its frames
/// are the camera's buffers until they are taken and let go, so a reader slower than the
/// stream makes the camera drop frames, and say so. Dropped, it unsubscribes, and lets go of
/// the frames it holds.
pub struct Lossless {
    queue: Arc<Queue>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for Lossless {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lossless")
            .field("waiting", &self.len())
            .field("most", &self.most())
            .finish()
    }
}

impl Lossless {
    /// The next frame, waiting for one up to `timeout` on the bus's clock:
    /// [`Timeout`](tetera_core::ErrorKind::Timeout) past it, and
    /// [`Cancelled`](tetera_core::ErrorKind::Cancelled) at once when `cancel` is.
    pub fn recv(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        let look = || {
            let mut state = lock(&self.queue.state);
            state.frames.pop_front().ok_or_else(|| state.wake.clone())
        };
        let missing = || format!("no frame came in {timeout:?}");
        wait_for_frame(&*self.clock, timeout, cancel, look, missing)
    }

    /// The next frame, if one is waiting.
    pub fn try_recv(&self) -> Option<Frame> {
        lock(&self.queue.state).frames.pop_front()
    }

    /// Frames waiting.
    pub fn len(&self) -> usize {
        lock(&self.queue.state).frames.len()
    }

    /// Whether none is waiting.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The most frames that have waited at once.
    pub fn most(&self) -> usize {
        lock(&self.queue.state).most
    }
}

struct Mailbox {
    state: Mutex<MailState>,
}

struct MailState {
    frame: Option<Frame>,
    /// Frames replaced before they were taken.
    replaced: u64,
    /// Cancelled, and replaced, at each frame.
    wake: Cancel,
    /// Whether its reader is waiting for a frame, none being there.
    reader_waits: bool,
}

impl Subscriber for Mailbox {
    fn offer(&self, frame: &Frame) {
        let (wake, older) = {
            let mut state = lock(&self.state);
            let older = state.frame.replace(frame.clone());
            if older.is_some() {
                state.replaced += 1;
            }
            (std::mem::replace(&mut state.wake, Cancel::new()), older)
        };
        drop(older);
        wake.cancel();
    }
}

/// A latest-wins subscriber: the newest frame published since it subscribed, not yet
/// taken. It holds one frame at most. Dropped, it unsubscribes.
pub struct Latest {
    mailbox: Arc<Mailbox>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for Latest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = lock(&self.mailbox.state);
        f.debug_struct("Latest")
            .field("frame", &state.frame.as_ref().map(|f| f.meta().seq))
            .field("replaced", &state.replaced)
            .finish()
    }
}

impl Latest {
    /// The newest frame not yet taken, waiting for one up to `timeout` on the bus's clock:
    /// [`Timeout`](tetera_core::ErrorKind::Timeout) past it, and
    /// [`Cancelled`](tetera_core::ErrorKind::Cancelled) at once when `cancel` is.
    pub fn recv(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        let look = || {
            let mut state = lock(&self.mailbox.state);
            let frame = state.frame.take();
            state.reader_waits = frame.is_none();
            frame.ok_or_else(|| state.wake.clone())
        };
        let missing = || format!("no frame came in {timeout:?}");
        let got = wait_for_frame(&*self.clock, timeout, cancel, look, missing);
        if got.is_err() {
            lock(&self.mailbox.state).reader_waits = false;
        }
        got
    }

    /// The newest frame not yet taken, if there is one.
    pub fn try_recv(&self) -> Option<Frame> {
        lock(&self.mailbox.state).frame.take()
    }

    /// Frames replaced by newer ones before they were taken.
    pub fn replaced(&self) -> u64 {
        lock(&self.mailbox.state).replaced
    }

    /// Whether its reader waits in [`Latest::recv`] with no frame there to take, read with
    /// the mailbox in one look: for tests that drive a `ManualClock`, beside the clock's
    /// count of waits.
    pub fn is_waiting(&self) -> bool {
        let state = lock(&self.mailbox.state);
        state.reader_waits && state.frame.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use tetera_core::frame::HostAllocator;
    use tetera_core::{ErrorKind, FrameLayout, FramePool, ManualClock, PixelFormat, Timestamp};

    /// How long a test waits for a thread before it fails, in the host's time.
    const SAFETY: Duration = Duration::from_secs(30);

    fn ms(n: u64) -> MonoTime {
        MonoTime::from_duration(Duration::from_millis(n))
    }

    /// A pool of `n` small frames.
    fn pool(n: usize) -> FramePool {
        let layout = FrameLayout::new(PixelFormat::Mono8, 8, 8).unwrap();
        FramePool::new(layout, n, &HostAllocator).unwrap()
    }

    /// Frame `seq` from `pool`, its exposure begun at `start`.
    fn frame(pool: &FramePool, seq: u64, start: MonoTime) -> Frame {
        let mut f = pool.take().unwrap();
        f.meta_mut().seq = seq;
        f.meta_mut().exposure_start = Timestamp {
            mono: start,
            ..Timestamp::default()
        };
        f.freeze()
    }

    fn bus() -> (Arc<FrameBus>, ManualClock) {
        let clock = ManualClock::default();
        (FrameBus::new(Arc::new(clock.clone())), clock)
    }

    /// `wait` run on a thread of its own, once the clock has `waiters` waits, so that what it
    /// gives can be read off the channel after the clock moves.
    fn waiting<T: Send + 'static>(
        clock: &ManualClock,
        waiters: usize,
        wait: impl FnOnce() -> T + Send + 'static,
    ) -> mpsc::Receiver<T> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(wait());
        });
        assert!(clock.wait_for_waiters(waiters, SAFETY), "the wait began");
        rx
    }

    #[test]
    fn a_latest_subscriber_gets_the_newest_and_counts_the_rest() {
        let (bus, _clock) = bus();
        let latest = bus.subscribe_latest();
        let pool = pool(8);
        for seq in 0..5 {
            bus.publish(frame(&pool, seq, ms(seq)));
        }
        let got = latest.try_recv().expect("a frame");
        assert_eq!(got.meta().seq, 4, "the newest");
        assert_eq!(latest.replaced(), 4);
        assert!(latest.try_recv().is_none(), "taken");
        assert_eq!(bus.published(), 5);
        // Only the newest is held, by the bus and by whoever took it: the rest are back.
        assert_eq!(pool.stats().in_use, 1);
        drop(got);
        assert_eq!(pool.stats().in_use, 1, "the bus keeps the newest");
        bus.ended();
        assert_eq!(pool.stats().in_use, 0, "until the stream ends");
        // A camera streams into the bus as its sink.
        FrameSink::deliver(&*bus, frame(&pool, 5, ms(5)));
        assert_eq!(latest.try_recv().map(|f| f.meta().seq), Some(5));
        assert_eq!(bus.published(), 6);
        assert!(format!("{bus:?} {latest:?}").contains("published: 6"));
    }

    #[test]
    fn a_lossless_subscriber_keeps_every_frame_in_order_and_never_holds_the_publisher() {
        let (bus, _clock) = bus();
        let lossless = bus.subscribe_lossless();
        let pool = pool(32);
        // No reader: publishing still returns at once, frame after frame.
        for seq in 0..20 {
            bus.publish(frame(&pool, seq, ms(seq)));
        }
        assert_eq!((lossless.len(), lossless.most()), (20, 20));
        // Half waited for, half taken if there: both read the oldest first.
        let cancel = Cancel::new();
        let waited = (0..10).map(|_| lossless.recv(Duration::ZERO, &cancel).unwrap());
        let taken = std::iter::from_fn(|| lossless.try_recv());
        let seen: Vec<u64> = waited.chain(taken).map(|f| f.meta().seq).collect();
        assert_eq!(seen, (0..20).collect::<Vec<_>>(), "every frame, in order");
        assert!(lossless.is_empty());
        assert_eq!(
            pool.stats().in_use,
            1,
            "the frames read went back; the newest stays"
        );
        assert!(format!("{lossless:?}").contains("most: 20"));
    }

    #[test]
    fn a_dropped_subscriber_gets_nothing_more_and_lets_its_frames_go() {
        let (bus, _clock) = bus();
        let pool = pool(8);
        let lossless = bus.subscribe_lossless();
        let latest = bus.subscribe_latest();
        for seq in 0..3 {
            bus.publish(frame(&pool, seq, ms(seq)));
        }
        assert_eq!(pool.stats().in_use, 3, "the queue holds all three");
        drop((lossless, latest));
        assert_eq!(pool.stats().in_use, 1, "the bus's newest alone");
        bus.publish(frame(&pool, 3, ms(3)));
        assert!(
            lock(&bus.state).subscribers.is_empty(),
            "the dropped are let go"
        );
    }

    #[test]
    fn a_wait_ends_with_a_frame_at_its_timeout_or_at_once_when_cancelled() {
        let (bus, clock) = bus();
        let pool = pool(8);
        let lossless = Arc::new(bus.subscribe_lossless());
        let latest = Arc::new(bus.subscribe_latest());
        // A frame published while they wait ends both waits.
        let (q, l) = (lossless.clone(), latest.clone());
        let got = waiting(&clock, 1, move || {
            let cancel = Cancel::new();
            let first = q
                .recv(Duration::from_secs(1), &cancel)
                .map(|f| f.meta().seq);
            (
                first,
                l.recv(Duration::from_secs(1), &cancel)
                    .map(|f| f.meta().seq),
            )
        });
        // The lossless wait is the first, so the latest's begins once it has its frame.
        bus.publish(frame(&pool, 7, ms(0)));
        let (first, second) = got.recv_timeout(SAFETY).unwrap();
        assert_eq!((first.unwrap(), second.unwrap()), (7, 7));
        // No frame: each ends at its timeout on the clock, not before.
        for recv in [
            Box::new(move |c: &Cancel| lossless.recv(Duration::from_millis(30), c))
                as Box<dyn FnOnce(&Cancel) -> Result<Frame> + Send>,
            Box::new(move |c: &Cancel| latest.recv(Duration::from_millis(30), c)),
        ] {
            let started = clock.now();
            let got = waiting(&clock, 1, move || recv(&Cancel::new()).map(drop));
            assert_eq!(clock.advance(Duration::from_millis(29)), []);
            assert!(got.try_recv().is_err(), "still waiting at 29 ms");
            clock.advance(Duration::from_millis(1));
            let e = got.recv_timeout(SAFETY).unwrap().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Timeout, "{e}");
            assert_eq!(
                clock.now().saturating_since(started),
                Duration::from_millis(30)
            );
        }
        // A cancel ends a wait at once, before it or while it waits.
        let latest = Arc::new(bus.subscribe_latest());
        let cancel = Cancel::new();
        let (l, c) = (latest.clone(), cancel.clone());
        let got = waiting(&clock, 1, move || l.recv(Duration::MAX, &c).map(drop));
        cancel.cancel();
        let e = got.recv_timeout(SAFETY).unwrap().unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Cancelled);
        assert!(!latest.is_waiting(), "it waits no more");
        let e = latest.recv(Duration::MAX, &cancel).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Cancelled, "cancelled before");
    }

    #[test]
    fn the_first_frame_exposed_since_a_time_is_the_first_however_many_come() {
        let (bus, clock) = bus();
        let pool = pool(8);
        // Nothing yet: the wait is for the first frame begun at 100 ms or later.
        let b = bus.clone();
        let first = waiting(&clock, 1, move || {
            b.first_after(ms(100), Duration::from_secs(5), &Cancel::new())
                .map(|f| f.meta().seq)
        });
        for (seq, start) in [(0, 0), (1, 37), (2, 74)] {
            bus.publish(frame(&pool, seq, ms(start)));
        }
        assert!(first.try_recv().is_err(), "each begun before 100 ms");
        // Two that began since then come before the wait looks: the first is its frame.
        bus.publish(frame(&pool, 3, ms(111)));
        bus.publish(frame(&pool, 4, ms(148)));
        assert_eq!(first.recv_timeout(SAFETY).unwrap().unwrap(), 3);
        // The newest began then or later: it comes at once, with no time to wait.
        let at_once = |t| bus.first_after(t, Duration::ZERO, &Cancel::new());
        assert_eq!(
            at_once(ms(148)).unwrap().meta().seq,
            4,
            "at its start exactly"
        );
        assert_eq!(at_once(ms(112)).unwrap().meta().seq, 4);
        assert_eq!(
            at_once(ms(0)).unwrap().meta().seq,
            4,
            "the first since 0 has gone: the newest of those since"
        );
        // On a thread of its own, so that a wait of no time that never ends fails the test.
        let (b, (tx, none)) = (bus.clone(), mpsc::channel());
        std::thread::spawn(move || {
            let _ = tx.send(
                b.first_after(ms(149), Duration::ZERO, &Cancel::new())
                    .map(drop),
            );
        });
        let e = (none.recv_timeout(SAFETY))
            .expect("a wait of no time ends at once")
            .unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Timeout, "{e}");
        assert!(e.to_string().contains("no frame exposed since"), "{e}");
        // A wait for a frame that never comes ends at its timeout, on the clock; a cancel ends
        // one at once; and once the stream ends, the newest is no more.
        let b = bus.clone();
        let never = waiting(&clock, 1, move || {
            b.first_after(MonoTime::MAX, Duration::from_millis(50), &Cancel::new())
                .map(drop)
        });
        clock.advance(Duration::from_millis(50));
        let e = never.recv_timeout(SAFETY).unwrap().unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Timeout);
        let cancel = Cancel::new();
        let (b, c) = (bus.clone(), cancel.clone());
        let cancelled = waiting(&clock, 1, move || {
            b.first_after(MonoTime::MAX, Duration::MAX, &c).map(drop)
        });
        cancel.cancel();
        let e = cancelled.recv_timeout(SAFETY).unwrap().unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Cancelled);
        bus.ended();
        assert_eq!(at_once(ms(0)).unwrap_err().kind(), ErrorKind::Timeout);
        assert_eq!(pool.stats().in_use, 0, "nothing is held");
    }
}
