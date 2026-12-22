//! The lock's checks: what any [`InstrumentLock`] must do. [`all`] runs them; each panics
//! with what went wrong. They take the lock as actions run outside any job.

use super::{NEVER, kind, until};
use crate::lock::{Claim, InstrumentLock, LockEvent, LockGuard, LockStatus, WorkId};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;
use tetera_core::{Cancel, ErrorKind};

/// A timeout short enough to wait out, on the lock's own clock.
const SHORT: Duration = Duration::from_millis(20);

/// Every check, each on a fresh lock from `make`.
pub fn all(make: &dyn Fn() -> Arc<dyn InstrumentLock>, net: Duration) {
    a_holder_excludes_another(&*make());
    the_holder_may_take_it_again(&*make());
    a_cancelled_wait_returns_at_once(&*make(), net);
    waiters_are_served_in_order(&*make(), net);
    a_wait_ends_at_its_timeout_as_busy(&*make(), net);
}

fn claim(title: &str) -> Claim {
    Claim::action("suite.check", title, "suite")
}

/// The lock for `claim`, without waiting.
fn take(lock: &dyn InstrumentLock, claim: &Claim, what: &str) -> LockGuard {
    lock.acquire(claim, Duration::ZERO, &Cancel::new())
        .unwrap_or_else(|e| panic!("{what}: {e}"))
}

fn depth(status: &LockStatus) -> Option<u32> {
    status.holder.as_ref().map(|h| h.depth)
}

/// One holder at a time: another is refused as `Busy`, naming the holder, until it lets go.
pub fn a_holder_excludes_another(lock: &dyn InstrumentLock) {
    assert_eq!(lock.status(), LockStatus::default(), "a new lock is free");
    let (a, b) = (claim("A"), claim("B"));
    let held = take(lock, &a, "A, from a free lock");
    let status = lock.status();
    assert!(
        status.is_held_by(a.work) && depth(&status) == Some(1),
        "A holds it, once: {status:?}"
    );
    match lock.acquire(&b, Duration::ZERO, &Cancel::new()) {
        Ok(_) => panic!("B took the lock A holds"),
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::Busy, "B is refused as busy: {e}");
            assert!(e.message().contains("\"A\""), "the refusal names A: {e}");
        }
    }
    drop(held);
    assert_eq!(lock.status(), LockStatus::default(), "free once A lets go");
    drop(take(lock, &b, "B, once A let go"));
}

/// The holder takes it again at once, and holds it until it has let go as often.
pub fn the_holder_may_take_it_again(lock: &dyn InstrumentLock) {
    let (a, b) = (claim("A"), claim("B"));
    let first = take(lock, &a, "A");
    let again = take(lock, &a, "A, taking the lock it holds again");
    assert_eq!(depth(&lock.status()), Some(2), "A holds it twice");
    drop(first);
    let status = lock.status();
    assert!(
        status.is_held_by(a.work) && depth(&status) == Some(1),
        "A holds it still, once: {status:?}"
    );
    let refused = kind(lock.acquire(&b, Duration::ZERO, &Cancel::new()));
    assert_eq!(
        refused,
        Some(ErrorKind::Busy),
        "B can't take it while A holds it once more"
    );
    drop(again);
    assert_eq!(
        lock.status(),
        LockStatus::default(),
        "free once A has let go twice"
    );
}

/// A cancelled wait returns at once, as `Cancelled`, and leaves no trace; a token already
/// cancelled wins, even over a free lock.
pub fn a_cancelled_wait_returns_at_once(lock: &dyn InstrumentLock, net: Duration) {
    let (a, b, c) = (claim("A"), claim("B"), claim("C"));
    let cancelled = Cancel::new();
    cancelled.cancel();
    let taken = kind(lock.acquire(&c, net, &cancelled));
    assert_eq!(
        taken,
        Some(ErrorKind::Cancelled),
        "a cancelled token wins over a free lock"
    );
    assert_eq!(lock.status(), LockStatus::default(), "and leaves it free");
    let cancel = Cancel::new();
    std::thread::scope(|s| {
        let held = take(lock, &a, "A");
        let (tx, rx) = channel();
        let (b, waits) = (&b, &cancel);
        s.spawn(move || {
            let _ = tx.send(lock.acquire(b, NEVER, waits).map(drop));
        });
        until("B waits for the lock", net, || {
            lock.status().is_waiting(b.work).then_some(())
        });
        cancel.cancel();
        let got = rx
            .recv_timeout(net)
            .unwrap_or_else(|_| panic!("a cancelled wait returns at once: not after {net:?}"));
        assert_eq!(
            kind(got),
            Some(ErrorKind::Cancelled),
            "a cancelled wait is Cancelled"
        );
        let status = lock.status();
        assert!(
            !status.is_waiting(b.work) && status.is_held_by(a.work),
            "a cancelled wait leaves no trace: {status:?}"
        );
        drop(held);
        let status = lock.status();
        assert_eq!(
            status,
            LockStatus::default(),
            "free once A lets go, not B's: {status:?}"
        );
    });
}

/// Waiters are served in the order they came: when the holder lets go, the first waiter
/// holds the lock before the guard's drop returns. Each change of holder is told, in order.
pub fn waiters_are_served_in_order(lock: &dyn InstrumentLock, net: Duration) {
    let (a, b, c) = (claim("A"), claim("B"), claim("C"));
    let events = lock.subscribe();
    std::thread::scope(|s| {
        let held = take(lock, &a, "A");
        let (tx, rx) = channel();
        for waiter in [&b, &c] {
            let tx = tx.clone();
            s.spawn(move || {
                let _ = tx.send((waiter.work, lock.acquire(waiter, NEVER, &Cancel::new())));
            });
            until(&format!("{} waits for the lock", waiter.title), net, || {
                lock.status().is_waiting(waiter.work).then_some(())
            });
        }
        let works = |status: &LockStatus| status.waiting.iter().map(|w| w.work).collect::<Vec<_>>();
        assert_eq!(
            works(&lock.status()),
            [b.work, c.work],
            "the waiters, in the order they came"
        );
        let next = |what: &str| {
            let (work, got) = rx
                .recv_timeout(net)
                .unwrap_or_else(|_| panic!("{what} has the lock: not after {net:?}"));
            (work, got.unwrap_or_else(|e| panic!("{what}: {e}")))
        };
        drop(held);
        let status = lock.status();
        assert!(
            status.is_held_by(b.work),
            "B, the first waiter, holds it as A lets go: {status:?}"
        );
        assert_eq!(works(&status), [c.work], "C waits still");
        let (work, held) = next("B");
        assert_eq!(work, b.work, "B's wait returns with the lock");
        drop(held);
        assert!(lock.status().is_held_by(c.work), "C holds it as B lets go");
        let (work, held) = next("C");
        assert_eq!(work, c.work, "C's wait returns with the lock");
        drop(held);
        assert_eq!(lock.status(), LockStatus::default(), "free once C lets go");
    });
    let told: Vec<(bool, WorkId)> = events
        .try_iter()
        .map(|e| match e {
            LockEvent::Taken { claim, .. } => (true, claim.work),
            LockEvent::Released { claim, .. } => (false, claim.work),
        })
        .collect();
    let (a, b, c) = (a.work, b.work, c.work);
    let expected = [
        (true, a),
        (false, a),
        (true, b),
        (false, b),
        (true, c),
        (false, c),
    ];
    assert_eq!(told, expected, "each change of holder is told, in order");
}

/// A wait ends at its timeout, on the lock's own clock, as `Busy` naming the holder, and
/// waits no more.
pub fn a_wait_ends_at_its_timeout_as_busy(lock: &dyn InstrumentLock, net: Duration) {
    let (a, b) = (claim("A"), claim("B"));
    std::thread::scope(|s| {
        let held = take(lock, &a, "A");
        let (tx, rx) = channel();
        let b = &b;
        s.spawn(move || {
            let _ = tx.send(lock.acquire(b, SHORT, &Cancel::new()).map(drop));
        });
        let got = rx.recv_timeout(net).unwrap_or_else(|_| {
            panic!("a wait of {SHORT:?} ends at its timeout: not after {net:?}")
        });
        let Err(err) = got else {
            panic!("B took the lock at its timeout while A holds it");
        };
        assert_eq!(
            err.kind(),
            ErrorKind::Busy,
            "a wait that times out is Busy: {err}"
        );
        assert!(
            err.message().contains("\"A\""),
            "the refusal names A: {err}"
        );
        let status = lock.status();
        assert!(
            status.is_held_by(a.work) && status.waiting.is_empty(),
            "B waits no more: {status:?}"
        );
        drop(held);
    });
}

#[cfg(test)]
pub(crate) mod tests {
    //! The suite's own tests: the fair lock passes, and a lock flawed on purpose, in one way
    //! or more for each check, fails it.
    use super::*;
    use crate::contract::WAIT;
    use crate::lock::{FairLock, Quirk};
    use tetera_core::{Error, Result, SystemClock};

    /// The safety net for a lock flawed on purpose where its check fails by waiting: short,
    /// so that the check fails soon, and long enough for what it waits for before the flaw.
    pub(crate) const NET: Duration = Duration::from_millis(500);

    /// What is wrong with a flawed lock.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Flaw {
        /// It lets everyone in.
        Shared,
        /// Its holder can't take it again.
        NotReentrant,
        /// A cancelled token takes a free lock.
        CancelledTakesFree,
        /// A wait ignores a cancel that comes while it waits.
        DeafWait,
        /// A wait ignores its timeout.
        IgnoresTimeout,
    }

    /// The fair lock, with a flaw.
    #[derive(Debug)]
    pub(crate) struct Flawed {
        lock: FairLock,
        flaw: Flaw,
    }

    pub(crate) fn flawed(flaw: Flaw) -> Flawed {
        Flawed {
            lock: FairLock::new(Arc::new(SystemClock::new())),
            flaw,
        }
    }

    impl InstrumentLock for Flawed {
        fn acquire(&self, claim: &Claim, timeout: Duration, cancel: &Cancel) -> Result<LockGuard> {
            let deaf = Cancel::new();
            let lock = &self.lock;
            match self.flaw {
                Flaw::Shared => lock
                    .acquire(claim, Duration::ZERO, cancel)
                    .or_else(|_| Ok(LockGuard::new(|| ()))),
                Flaw::NotReentrant if lock.status().is_held_by(claim.work) => {
                    Err(Error::busy("held already"))
                }
                Flaw::NotReentrant => lock.acquire(claim, timeout, cancel),
                Flaw::CancelledTakesFree if lock.status().holder.is_none() => {
                    lock.acquire(claim, timeout, &deaf)
                }
                Flaw::CancelledTakesFree => lock.acquire(claim, timeout, cancel),
                Flaw::DeafWait if !cancel.is_cancelled() => lock.acquire(claim, timeout, &deaf),
                Flaw::DeafWait => lock.acquire(claim, timeout, cancel),
                Flaw::IgnoresTimeout => lock.acquire(claim, Duration::MAX, cancel),
            }
        }

        fn status(&self) -> LockStatus {
            self.lock.status()
        }

        fn subscribe(&self) -> std::sync::mpsc::Receiver<LockEvent> {
            self.lock.subscribe()
        }
    }

    fn quirky(quirk: Quirk) -> FairLock {
        FairLock::with_quirk(Arc::new(SystemClock::new()), quirk)
    }

    #[test]
    fn the_fair_lock_passes_the_suite() {
        all(
            &|| Arc::new(FairLock::new(Arc::new(SystemClock::new()))),
            WAIT,
        );
    }

    #[test]
    #[should_panic(expected = "B took the lock A holds")]
    fn a_shared_lock_fails() {
        a_holder_excludes_another(&flawed(Flaw::Shared));
    }

    #[test]
    #[should_panic(expected = "A, taking the lock it holds again")]
    fn a_lock_its_holder_cant_take_again_fails() {
        the_holder_may_take_it_again(&flawed(Flaw::NotReentrant));
    }

    #[test]
    #[should_panic(expected = "a cancelled token wins over a free lock")]
    fn a_lock_a_cancelled_token_takes_fails() {
        a_cancelled_wait_returns_at_once(&flawed(Flaw::CancelledTakesFree), WAIT);
    }

    #[test]
    #[should_panic(expected = "a cancelled wait returns at once")]
    fn a_lock_whose_wait_ignores_its_cancel_fails() {
        a_cancelled_wait_returns_at_once(&flawed(Flaw::DeafWait), NET);
    }

    #[test]
    #[should_panic(expected = "a cancelled wait leaves no trace")]
    fn a_lock_that_keeps_a_cancelled_waiter_fails() {
        a_cancelled_wait_returns_at_once(&quirky(Quirk::KeepsCancelled), WAIT);
    }

    #[test]
    #[should_panic(expected = "B, the first waiter, holds it as A lets go")]
    fn a_lock_that_serves_the_last_waiter_first_fails() {
        waiters_are_served_in_order(&quirky(Quirk::Lifo), WAIT);
    }

    #[test]
    #[should_panic(expected = "ends at its timeout")]
    fn a_lock_whose_wait_ignores_its_timeout_fails() {
        a_wait_ends_at_its_timeout_as_busy(&flawed(Flaw::IgnoresTimeout), NET);
    }
}
