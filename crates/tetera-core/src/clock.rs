//! The clock (ADR-0005): every crate takes the time, and waits, through a [`Clock`], so a
//! test or the simulator can drive time by hand. `xtask` refuses `Instant::now` and
//! `SystemTime::now` anywhere but here.
//!
//! - [`SystemClock`]: the system's clocks, `Instant` (on QueryPerformanceCounter) and
//!   `SystemTime`;
//! - [`ManualClock`]: a clock that moves only when told, and wakes its waiters in order;
//! - [`Cancel`]: a token that ends a wait early, from any thread.

use crate::error::Error;
use crate::lock;
use crate::time::{MonoTime, Timestamp, UtcTime};
use std::collections::BTreeSet;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Where time comes from: the monotonic time, UTC, and waiting. A process has one, shared
/// as an `Arc<dyn Clock>`.
pub trait Clock: Send + Sync + fmt::Debug {
    /// Now, on the monotonic clock. It never goes back.
    fn now(&self) -> MonoTime;

    /// Now, in UTC. It can jump when the system's time is set, so order and measure by
    /// [`Clock::now`], and record this.
    fn utc(&self) -> UtcTime;

    /// Waits until the monotonic clock reaches `deadline`, or until `cancel` is cancelled:
    /// the time it woke at, or [`Cancelled`]. A cancelled token wins, even over a deadline
    /// already past.
    fn wait_until(&self, deadline: MonoTime, cancel: &Cancel) -> Result<MonoTime, Cancelled>;

    /// Both clocks, read together.
    fn stamp(&self) -> Timestamp {
        Timestamp {
            mono: self.now(),
            utc: self.utc(),
        }
    }

    /// Waits `d` from now, as [`Clock::wait_until`] does.
    fn wait_for(&self, d: Duration, cancel: &Cancel) -> Result<MonoTime, Cancelled> {
        self.wait_until(self.now().saturating_add(d), cancel)
    }
}

/// A wait ended by its [`Cancel`] token. It converts into an [`Error`] of kind
/// [`Cancelled`](crate::ErrorKind::Cancelled), so `?` passes it up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the wait was cancelled")
    }
}

impl std::error::Error for Cancelled {}

impl From<Cancelled> for Error {
    fn from(c: Cancelled) -> Self {
        Error::cancelled(c.to_string())
    }
}

type Waker = Arc<dyn Fn() + Send + Sync>;

/// A token that cancels waits: cloned, it is the same token. Once cancelled, it stays so.
#[derive(Clone, Default)]
pub struct Cancel {
    inner: Arc<CancelInner>,
}

#[derive(Default)]
struct CancelInner {
    cancelled: AtomicBool,
    /// The last waker's number, and the wakers registered now.
    wakers: Mutex<(u64, Vec<(u64, Waker)>)>,
}

impl Cancel {
    /// A token not yet cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels it, and wakes every wait on it.
    pub fn cancel(&self) {
        if self.inner.cancelled.swap(true, Ordering::SeqCst) {
            return;
        }
        // Called outside the lock, so a waker may take its clock's lock.
        let wakers: Vec<Waker> = lock(&self.inner.wakers)
            .1
            .iter()
            .map(|(_, w)| w.clone())
            .collect();
        for wake in wakers {
            wake();
        }
    }

    /// Whether it has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    /// Calls `wake` when the token is cancelled, or at once if it already is, until the
    /// guard returned drops. For a [`Clock`]'s waits, which must wake on cancellation.
    pub fn on_cancel(&self, wake: impl Fn() + Send + Sync + 'static) -> OnCancel {
        let wake: Waker = Arc::new(wake);
        let id = {
            let mut wakers = lock(&self.inner.wakers);
            wakers.0 += 1;
            let id = wakers.0;
            wakers.1.push((id, wake.clone()));
            id
        };
        if self.is_cancelled() {
            wake();
        }
        OnCancel {
            cancel: self.clone(),
            id,
        }
    }
}

impl fmt::Debug for Cancel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cancel")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

/// Keeps a waker registered with [`Cancel::on_cancel`]; dropping it unregisters it.
#[must_use = "the waker is unregistered when this drops"]
pub struct OnCancel {
    cancel: Cancel,
    id: u64,
}

impl Drop for OnCancel {
    fn drop(&mut self) {
        lock(&self.cancel.inner.wakers)
            .1
            .retain(|(id, _)| *id != self.id);
    }
}

/// The system's clocks: `Instant` for the monotonic time, from when this clock was made,
/// and `SystemTime` for UTC. Clones share the same start.
#[derive(Debug, Clone)]
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    /// A clock whose monotonic time starts now.
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> MonoTime {
        MonoTime::from_duration(self.start.elapsed())
    }

    fn utc(&self) -> UtcTime {
        UtcTime::system_now()
    }

    fn wait_until(&self, deadline: MonoTime, cancel: &Cancel) -> Result<MonoTime, Cancelled> {
        let thread = std::thread::current();
        let _wake = cancel.on_cancel(move || thread.unpark());
        loop {
            if cancel.is_cancelled() {
                return Err(Cancelled);
            }
            let now = self.now();
            if now >= deadline {
                return Ok(now);
            }
            // Parking may end early, or spuriously: the loop looks again.
            std::thread::park_timeout(deadline.saturating_since(now));
        }
    }
}

/// A clock that moves only when told, for tests and the simulator: no real time passes in
/// it. Its UTC is its origin plus its monotonic time. Clones share the same clock.
///
/// [`ManualClock::advance`] wakes the waiters it passes one at a time, in order of their
/// deadlines, and of when they began to wait for equal ones. It moves the clock to each
/// deadline, wakes that waiter, and waits until its `wait_until` has returned, before going
/// on. So when `advance` returns, every waiter it passed has returned, each with its own
/// deadline.
///
/// ```
/// use std::time::Duration;
/// use tetera_core::clock::{Cancel, Clock, ManualClock};
/// use tetera_core::time::MonoTime;
///
/// let clock = ManualClock::default();
/// let cancel = Cancel::new();
/// std::thread::scope(|s| {
///     let waiter = s.spawn(|| clock.wait_for(Duration::from_millis(10), &cancel));
///     assert!(clock.wait_for_waiters(1, Duration::from_secs(10)));
///     let woken = clock.advance(Duration::from_millis(25));
///     assert_eq!(woken, [MonoTime::from_duration(Duration::from_millis(10))]);
///     assert_eq!(waiter.join().unwrap(), Ok(woken[0]));
/// });
/// assert_eq!(clock.now().as_duration(), Duration::from_millis(25));
/// ```
#[derive(Debug, Clone)]
pub struct ManualClock {
    shared: Arc<Manual>,
}

#[derive(Debug)]
struct Manual {
    origin: UtcTime,
    state: Mutex<ManualState>,
    changed: Condvar,
    /// Held by the one `advance` running.
    advancing: Mutex<()>,
}

#[derive(Debug, Default)]
struct ManualState {
    now: u64,
    /// Each waiter's deadline and number, so they sort by deadline, then by arrival.
    waiting: BTreeSet<(u64, u64)>,
    next: u64,
    /// The waiter being woken, until its wait has returned.
    waking: Option<(u64, u64)>,
}

impl ManualClock {
    /// A clock at its start, whose UTC starts at `origin`.
    pub fn new(origin: UtcTime) -> Self {
        Self {
            shared: Arc::new(Manual {
                origin,
                state: Mutex::new(ManualState::default()),
                changed: Condvar::new(),
                advancing: Mutex::new(()),
            }),
        }
    }

    /// Moves the clock `d` forward, waking the waiters it passes: their deadlines, in the
    /// order they were woken.
    pub fn advance(&self, d: Duration) -> Vec<MonoTime> {
        let _one = lock(&self.shared.advancing);
        let to = MonoTime(lock(&self.shared.state).now).saturating_add(d);
        self.run_to(to)
    }

    /// Moves the clock to `t`, unless it is there already: it never goes back. As
    /// [`ManualClock::advance`].
    pub fn advance_to(&self, t: MonoTime) -> Vec<MonoTime> {
        let _one = lock(&self.shared.advancing);
        self.run_to(t)
    }

    fn run_to(&self, to: MonoTime) -> Vec<MonoTime> {
        let shared = &self.shared;
        let mut state = lock(&shared.state);
        let mut woken = Vec::new();
        while let Some(&key) = state.waiting.first()
            && key.0 <= to.0
        {
            state.waiting.remove(&key);
            state.now = state.now.max(key.0);
            state.waking = Some(key);
            shared.changed.notify_all();
            while state.waking == Some(key) {
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(|e| e.into_inner());
            }
            woken.push(MonoTime(key.0));
        }
        state.now = state.now.max(to.0);
        shared.changed.notify_all();
        woken
    }

    /// How many waits are waiting now.
    pub fn waiting(&self) -> usize {
        lock(&self.shared.state).waiting.len()
    }

    /// Blocks until at least `n` waits are waiting, so a test can advance knowing they are;
    /// `at_most` is a safety net in the host's time, so a broken test fails instead of
    /// hanging. Whether they are.
    pub fn wait_for_waiters(&self, n: usize, at_most: Duration) -> bool {
        let state = lock(&self.shared.state);
        let changed = &self.shared.changed;
        let (state, _) = changed
            .wait_timeout_while(state, at_most, |s| s.waiting.len() < n)
            .unwrap_or_else(|e| e.into_inner());
        state.waiting.len() >= n
    }
}

impl Default for ManualClock {
    /// A clock at its start, whose UTC starts at the Unix epoch.
    fn default() -> Self {
        Self::new(UtcTime::UNIX_EPOCH)
    }
}

impl Clock for ManualClock {
    fn now(&self) -> MonoTime {
        MonoTime(lock(&self.shared.state).now)
    }

    fn utc(&self) -> UtcTime {
        self.shared.origin.saturating_add(self.now().as_duration())
    }

    /// Both clocks from one reading, so an advance on another thread can't come between
    /// them, as it could between [`Clock::now`] and [`Clock::utc`].
    fn stamp(&self) -> Timestamp {
        let mono = self.now();
        Timestamp {
            mono,
            utc: self.shared.origin.saturating_add(mono.as_duration()),
        }
    }

    fn wait_until(&self, deadline: MonoTime, cancel: &Cancel) -> Result<MonoTime, Cancelled> {
        let waker = Arc::clone(&self.shared);
        let _wake = cancel.on_cancel(move || {
            let _state = lock(&waker.state);
            waker.changed.notify_all();
        });
        let shared = &self.shared;
        let mut state = lock(&shared.state);
        if cancel.is_cancelled() {
            return Err(Cancelled);
        }
        if state.now >= deadline.0 {
            return Ok(MonoTime(state.now));
        }
        let key = (deadline.0, state.next);
        state.next += 1;
        state.waiting.insert(key);
        shared.changed.notify_all();
        loop {
            if state.waking == Some(key) {
                state.waking = None;
                shared.changed.notify_all();
                return Ok(deadline);
            }
            if cancel.is_cancelled() {
                state.waiting.remove(&key);
                shared.changed.notify_all();
                return Err(Cancelled);
            }
            state = shared
                .changed
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorKind;
    use std::sync::atomic::AtomicUsize;

    const SAFETY: Duration = Duration::from_secs(30);

    fn ms(n: u64) -> MonoTime {
        MonoTime::from_duration(Duration::from_millis(n))
    }

    /// Cancels its token when dropped, so when an assertion fails inside a thread scope,
    /// the waiters return and the test fails instead of hanging.
    struct CancelOnDrop<'a>(&'a Cancel);

    impl Drop for CancelOnDrop<'_> {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }

    #[test]
    fn a_manual_clock_moves_only_forward_and_when_told() {
        let origin: UtcTime = "2026-12-21T00:00:00Z".parse().unwrap();
        let clock = ManualClock::new(origin);
        assert_eq!(clock.now(), MonoTime::ZERO);
        assert_eq!(clock.advance(Duration::from_secs(90)), []);
        let stamp = clock.stamp();
        assert_eq!(stamp.mono.as_duration(), Duration::from_secs(90));
        assert_eq!(stamp.utc, "2026-12-21T00:01:30Z".parse().unwrap());
        clock.advance_to(MonoTime(1));
        assert_eq!(
            clock.now().as_duration(),
            Duration::from_secs(90),
            "never back"
        );
        clock.clone().advance_to(ms(120_000));
        assert_eq!(clock.now(), ms(120_000), "a clone is the same clock");
    }

    /// Stops a loop on another thread when dropped, so when an assertion fails inside a
    /// thread scope, the loop ends and the test fails instead of hanging.
    struct StopOnDrop<'a>(&'a AtomicBool);

    impl Drop for StopOnDrop<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    #[test]
    fn a_manual_stamp_is_one_reading_while_another_thread_advances() {
        let clock = ManualClock::default();
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    clock.advance(Duration::from_nanos(1));
                }
            });
            let _stop = StopOnDrop(&stop);
            // Until the other thread has advanced 100,000 times: each a chance to come
            // between the two clocks.
            while clock.now() < MonoTime(100_000) {
                let stamp = clock.stamp();
                assert_eq!(
                    stamp.utc,
                    UtcTime::UNIX_EPOCH.saturating_add(stamp.mono.as_duration()),
                    "{stamp:?}"
                );
            }
        });
    }

    #[test]
    fn waiters_wake_in_the_order_of_their_deadlines() {
        let clock = ManualClock::default();
        let cancel = Cancel::new();
        std::thread::scope(|s| {
            let _stop = CancelOnDrop(&cancel);
            let (clock, cancel) = (&clock, &cancel);
            let waiters: Vec<_> = [30, 10, 20, 10]
                .into_iter()
                .map(|d| s.spawn(move || clock.wait_until(ms(d), cancel)))
                .collect();
            assert!(clock.wait_for_waiters(4, SAFETY));
            assert_eq!(
                clock.advance(Duration::from_millis(50)),
                [ms(10), ms(10), ms(20), ms(30)]
            );
            let woke: Vec<_> = waiters.into_iter().map(|w| w.join().unwrap()).collect();
            assert_eq!(woke, [Ok(ms(30)), Ok(ms(10)), Ok(ms(20)), Ok(ms(10))]);
        });
        assert_eq!((clock.now(), clock.waiting()), (ms(50), 0));
    }

    #[test]
    fn stepping_wakes_only_the_waiters_it_reaches() {
        let clock = ManualClock::default();
        let cancel = Cancel::new();
        std::thread::scope(|s| {
            let _stop = CancelOnDrop(&cancel);
            let soon = s.spawn(|| clock.wait_until(ms(10), &cancel));
            let late = s.spawn(|| clock.wait_until(ms(30), &cancel));
            assert!(clock.wait_for_waiters(2, SAFETY));
            assert_eq!(clock.advance(Duration::from_millis(10)), [ms(10)]);
            assert_eq!(soon.join().unwrap(), Ok(ms(10)), "it has returned already");
            assert_eq!(clock.advance(Duration::from_millis(10)), []);
            assert_eq!(clock.waiting(), 1);
            assert_eq!(clock.advance(Duration::from_millis(10)), [ms(30)]);
            assert_eq!(late.join().unwrap(), Ok(ms(30)));
        });
    }

    #[test]
    fn a_waiter_whose_deadline_has_passed_returns_at_once() {
        let clock = ManualClock::default();
        clock.advance(Duration::from_millis(5));
        assert_eq!(clock.wait_until(ms(3), &Cancel::new()), Ok(ms(5)));
        assert_eq!(clock.wait_for(Duration::ZERO, &Cancel::new()), Ok(ms(5)));
        assert_eq!(clock.waiting(), 0);
    }

    #[test]
    fn a_cancelled_wait_returns_and_is_never_woken() {
        let clock = ManualClock::default();
        let cancel = Cancel::new();
        std::thread::scope(|s| {
            let _stop = CancelOnDrop(&cancel);
            let waiter = s.spawn(|| clock.wait_for(Duration::from_secs(3_600), &cancel));
            assert!(clock.wait_for_waiters(1, SAFETY));
            cancel.clone().cancel();
            assert_eq!(waiter.join().unwrap(), Err(Cancelled));
        });
        assert_eq!(clock.waiting(), 0);
        assert_eq!(
            clock.advance(Duration::from_secs(7_200)),
            [],
            "nothing left to wake"
        );
        assert_eq!(
            clock.wait_until(ms(1), &cancel),
            Err(Cancelled),
            "a cancelled token wins"
        );
    }

    #[test]
    fn one_token_cancels_waits_on_both_clocks() {
        let (manual, system) = (ManualClock::default(), SystemClock::new());
        let cancel = Cancel::new();
        std::thread::scope(|s| {
            let _stop = CancelOnDrop(&cancel);
            let a = s.spawn(|| manual.wait_until(MonoTime::MAX, &cancel));
            let b = s.spawn(|| system.wait_until(MonoTime::MAX, &cancel));
            assert!(manual.wait_for_waiters(1, SAFETY));
            cancel.cancel();
            assert_eq!(
                (a.join().unwrap(), b.join().unwrap()),
                (Err(Cancelled), Err(Cancelled))
            );
        });
        let err: Error = Cancelled.into();
        assert_eq!(
            (err.kind(), err.message()),
            (ErrorKind::Cancelled, "the wait was cancelled")
        );
    }

    #[test]
    fn the_system_clock_never_goes_back_and_waits_for_its_deadline() {
        let clock = SystemClock::default();
        let mut last = clock.now();
        for _ in 0..10_000 {
            let now = clock.now();
            assert!(now >= last);
            last = now;
        }
        assert!(clock.utc() > "2026-01-01T00:00:00Z".parse().unwrap());
        let deadline = clock.now().saturating_add(Duration::from_micros(1));
        assert!(clock.wait_until(deadline, &Cancel::new()).unwrap() >= deadline);
        let past = clock.now();
        assert!(clock.wait_until(past, &Cancel::new()).unwrap() >= past);
    }

    #[test]
    fn a_waker_runs_on_cancellation_until_its_guard_drops() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (cancel, counted) = (Cancel::new(), calls.clone());
        let kept = cancel.on_cancel(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let counted = calls.clone();
        drop(cancel.on_cancel(move || {
            counted.fetch_add(100, Ordering::SeqCst);
        }));
        cancel.cancel();
        cancel.cancel();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "once, and not the dropped one"
        );
        let counted = calls.clone();
        let _late = cancel.on_cancel(move || {
            counted.fetch_add(10, Ordering::SeqCst);
        });
        assert_eq!(
            calls.load(Ordering::SeqCst),
            11,
            "a late waker runs at once"
        );
        assert_eq!(format!("{cancel:?}"), "Cancel { cancelled: true }");
        drop(kept);
    }
}
