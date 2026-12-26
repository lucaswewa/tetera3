//! Waiting on the clock for a change: each wait looks, and sleeps until the time its look
//! names or until something changes, then looks again, as the HAL's fakes wait
//! (`tetera_hal::fake`). Every wait is on a [`Clock`], so a test on a
//! [`ManualClock`](tetera_core::ManualClock) drives it.

use std::sync::{Mutex, MutexGuard, PoisonError};
use tetera_core::{Cancel, Cancelled, Clock, MonoTime};

/// The changes waits wake for: a token that the next change cancels, then replaces. It
/// counts the waits a change woke that haven't looked again, so a test on a manual clock can
/// let them look before it moves the clock.
#[derive(Debug, Default)]
pub(crate) struct Wakes(Mutex<Waking>);

#[derive(Debug, Default)]
struct Waking {
    /// The token the next change cancels.
    token: Cancel,
    /// How many changes have come.
    changes: u64,
    /// The waits asleep since the last change.
    asleep: usize,
    /// The waits a change woke that haven't looked again.
    woken: usize,
}

impl Wakes {
    /// The token the next change cancels, and how many changes came before it. A wait takes
    /// it before it looks, so a change between its look and its sleep still wakes it.
    pub(crate) fn token(&self) -> (Cancel, u64) {
        let w = lock(&self.0);
        (w.token.clone(), w.changes)
    }

    /// Wakes every wait that took a token before now.
    pub(crate) fn wake(&self) {
        let old = {
            let mut w = lock(&self.0);
            w.changes += 1;
            w.woken += std::mem::take(&mut w.asleep);
            std::mem::take(&mut w.token)
        };
        old.cancel();
    }

    /// How many waits a change woke that haven't looked again.
    pub(crate) fn woken(&self) -> usize {
        lock(&self.0).woken
    }

    /// A wait that took its token after `changes` changes goes to sleep: whether no change
    /// has come since, so that it sleeps. A wait that a change woke already looks again.
    fn sleep(&self, changes: u64) -> bool {
        let mut w = lock(&self.0);
        let asleep = w.changes == changes;
        if asleep {
            w.asleep += 1;
        }
        asleep
    }

    /// A wait that went to sleep after `changes` changes has woken, and looks again.
    fn awake(&self, changes: u64) {
        let mut w = lock(&self.0);
        if w.changes == changes {
            w.asleep -= 1;
        } else {
            w.woken -= 1;
        }
    }
}

/// What a wait finds when it looks.
pub(crate) enum Look<T> {
    /// What it waited for: the wait gives it.
    Done(T),
    /// Not yet: it sleeps until this time at the latest, or until a change.
    Until(MonoTime),
}

/// Waits on `clock`: looks, with the time now, until the look is done, sleeping between
/// looks until the time it names, a change woken through `wakes`, or `cancel`, which ends the
/// wait as [`Cancelled`]. A look that is done wins over a cancel.
pub(crate) fn wait<T>(
    clock: &dyn Clock,
    wakes: &Wakes,
    cancel: &Cancel,
    mut look: impl FnMut(MonoTime) -> Look<T>,
) -> Result<T, Cancelled> {
    loop {
        let (change, changes) = wakes.token();
        let until = match look(clock.now()) {
            Look::Done(value) => return Ok(value),
            Look::Until(until) => until,
        };
        if cancel.is_cancelled() {
            return Err(Cancelled);
        }
        if !wakes.sleep(changes) {
            // A change came while it looked: it looks again.
            continue;
        }
        // A token of its own, so that neither its own cancel nor the change's touches
        // another wait's.
        let mine = Cancel::new();
        let _on_change = change.on_cancel({
            let mine = mine.clone();
            move || mine.cancel()
        });
        let _on_cancel = cancel.on_cancel({
            let mine = mine.clone();
            move || mine.cancel()
        });
        // Ended by its time, a change or the cancel: either way, it looks again.
        let _ = clock.wait_until(until, &mine);
        wakes.awake(changes);
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;
    use tetera_core::ManualClock;

    const NET: Duration = Duration::from_secs(30);

    fn ms(n: u64) -> MonoTime {
        MonoTime::from_duration(Duration::from_millis(n))
    }

    #[test]
    fn a_wait_ends_at_its_time_or_at_a_change_and_a_cancel_ends_it() {
        let clock = ManualClock::default();
        let wakes = Wakes::default();
        let value = AtomicU32::new(0);
        let cancel = Cancel::new();
        std::thread::scope(|s| {
            // Done once the value is 2, or at 50 ms with what it is then.
            let waiter = s.spawn(|| {
                wait(&clock, &wakes, &cancel, |now| {
                    let v = value.load(Ordering::SeqCst);
                    if v == 2 || now >= ms(50) {
                        Look::Done((v, now))
                    } else {
                        Look::Until(ms(50))
                    }
                })
            });
            assert!(clock.wait_for_waiters(1, NET));
            assert_eq!(wakes.woken(), 0);
            value.store(1, Ordering::SeqCst);
            wakes.wake();
            // It looked again, found 1, and sleeps again until 50 ms; until it looks, it is
            // counted as woken.
            assert!(clock.wait_for_waiters(1, NET));
            until_none_woken(&wakes);
            value.store(2, Ordering::SeqCst);
            wakes.wake();
            assert_eq!(waiter.join().unwrap(), Ok((2, MonoTime::ZERO)));
        });
        std::thread::scope(|s| {
            let waiter = s.spawn(|| {
                wait(&clock, &wakes, &cancel, |now| {
                    if now >= ms(50) {
                        Look::Done(now)
                    } else {
                        Look::Until(ms(50))
                    }
                })
            });
            assert!(clock.wait_for_waiters(1, NET));
            assert_eq!(clock.advance(Duration::from_millis(49)), []);
            assert_eq!(clock.advance(Duration::from_millis(1)), [ms(50)]);
            assert_eq!(waiter.join().unwrap(), Ok(ms(50)));
        });
        let cancel = Cancel::new();
        std::thread::scope(|s| {
            let waiter = s.spawn(|| {
                wait(&clock, &wakes, &cancel, |_| {
                    Look::<()>::Until(MonoTime::MAX)
                })
            });
            assert!(clock.wait_for_waiters(1, NET));
            cancel.cancel();
            assert_eq!(waiter.join().unwrap(), Err(Cancelled));
        });
        assert_eq!(clock.waiting(), 0);
        let done = wait(&clock, &wakes, &cancel, |_| Look::Done(7));
        assert_eq!(done, Ok(7), "a look that is done wins over a cancel");
    }

    #[test]
    fn a_wait_is_counted_woken_from_the_change_until_it_looks_again() {
        let wakes = Wakes::default();
        let (_, changes) = wakes.token();
        assert!(wakes.sleep(changes));
        wakes.wake();
        assert_eq!(wakes.woken(), 1, "woken, not yet looking");
        wakes.awake(changes);
        assert_eq!(wakes.woken(), 0);
        // Ended by its time or its cancel: never counted woken.
        let (_, changes) = wakes.token();
        assert!(wakes.sleep(changes));
        wakes.awake(changes);
        assert_eq!(wakes.woken(), 0);
        wakes.wake();
        assert_eq!(wakes.woken(), 0, "no wait was asleep");
        // A change between its look and its sleep: it looks again rather than sleep.
        let (_, changes) = wakes.token();
        wakes.wake();
        assert!(!wakes.sleep(changes));
        assert_eq!(wakes.woken(), 0);
    }

    /// Polls until no wait counts as woken, in the host's time.
    pub(super) fn until_none_woken(wakes: &Wakes) {
        let host = tetera_core::SystemClock::new();
        let start = host.now();
        while wakes.woken() > 0 {
            assert!(
                host.now().saturating_since(start) < NET,
                "a woken wait never looked"
            );
            let _ = host.wait_for(Duration::from_millis(1), &Cancel::new());
        }
    }

    #[test]
    fn a_change_wakes_every_wait_and_only_once() {
        let clock = Arc::new(ManualClock::default());
        let wakes = Wakes::default();
        let looks = AtomicU32::new(0);
        let go = AtomicU32::new(0);
        let cancel = Cancel::new();
        std::thread::scope(|s| {
            let waiters: Vec<_> = (0..3)
                .map(|_| {
                    s.spawn(|| {
                        wait(clock.as_ref(), &wakes, &cancel, |_| {
                            looks.fetch_add(1, Ordering::SeqCst);
                            if go.load(Ordering::SeqCst) == 1 {
                                Look::Done(())
                            } else {
                                Look::Until(MonoTime::MAX)
                            }
                        })
                    })
                })
                .collect();
            assert!(clock.wait_for_waiters(3, NET));
            go.store(1, Ordering::SeqCst);
            wakes.wake();
            for w in waiters {
                assert_eq!(w.join().unwrap(), Ok(()));
            }
        });
        assert_eq!(looks.load(Ordering::SeqCst), 6, "each looked twice");
        assert_eq!(wakes.woken(), 0, "each looked again");
        // The token taken after a wake is a fresh one, not cancelled.
        assert!(!wakes.token().0.is_cancelled());
    }
}
