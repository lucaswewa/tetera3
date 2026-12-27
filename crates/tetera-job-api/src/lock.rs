//! The instrument lock (ADR-0012): one holder at a time for the work that drives the
//! instrument, as OpenFlexure's global lock keeps one action at a time.
//!
//! - **Exclusive work holds it:** moves, calibrations, captures, autofocus, scans and
//!   sequences.
//! - **Some work opts out,** and runs beside whoever holds it: jogging and halting, downloads,
//!   stitching, saving from memory, and stopping the server.
//! - **It is reentrant by work:** a job that holds it takes it again at once, as when a scan
//!   runs autofocus. Its holder is a [`WorkId`]: a job, or an action run outside one.
//! - **Waiting for it is fair and can be cancelled:** waiters are served in the order they
//!   came, a wait ends at its timeout as [`Busy`](tetera_core::ErrorKind::Busy), naming the
//!   holder, and a cancelled wait returns at once.
//! - **Its status shows who holds it,** since when, and who waits.
//!
//! The semantics are ported from teta-wot's global lock (v0.2.0, `teta-wot-core/src/lock.rs`,
//! MIT), which microscope enables; OpenFlexure's documented behaviour is the reference.

use crate::job::JobId;
use crate::{Listeners, locked};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fmt;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, Result, Timestamp};
use uuid::Uuid;

/// Whether work holds the instrument lock while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LockUse {
    /// It holds the lock, and excludes all other exclusive work: moves, calibrations,
    /// captures, autofocus, scans and sequences.
    Exclusive,
    /// It takes no lock, and runs beside whoever holds it: jogging and halting, downloads,
    /// stitching, saving from memory, and stopping the server.
    OptOut,
}

/// The work that holds the lock, or waits for it. The same work taking it again is
/// reentrant. Tagged by `type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkId {
    /// A job.
    Job {
        /// Its ID.
        id: JobId,
    },
    /// An action run outside any job, such as a move: by its invocation's ID.
    Action {
        /// The invocation's ID.
        id: Uuid,
    },
}

impl fmt::Display for WorkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Job { id } => write!(f, "job {id}"),
            Self::Action { id } => write!(f, "action {id}"),
        }
    }
}

/// Work that asks for the lock: which work, for reentrancy, and what it is, for the status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Claim {
    /// The work.
    pub work: WorkId,
    /// What it does, as a job's kind: `smart_scan`, `stage.move_absolute`.
    pub kind: String,
    /// What it is, for people.
    pub title: String,
    /// Who it runs for.
    pub owner: String,
}

impl Claim {
    /// A claim for `work`.
    pub fn new(
        work: WorkId,
        kind: impl Into<String>,
        title: impl Into<String>,
        owner: impl Into<String>,
    ) -> Self {
        Self {
            work,
            kind: kind.into(),
            title: title.into(),
            owner: owner.into(),
        }
    }

    /// A claim for an action run outside any job, as a new invocation.
    pub fn action(
        kind: impl Into<String>,
        title: impl Into<String>,
        owner: impl Into<String>,
    ) -> Self {
        let work = WorkId::Action { id: Uuid::now_v7() };
        Self::new(work, kind, title, owner)
    }
}

impl fmt::Display for Claim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} \"{}\" ({}, for {})",
            self.kind, self.title, self.work, self.owner
        )
    }
}

/// The lock as held.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Held {
    /// Who holds it.
    pub claim: Claim,
    /// Since when, by the lock's clock.
    pub since: Timestamp,
    /// How many times its holder has taken it and not yet let it go.
    pub depth: u32,
}

/// Who holds the lock, and who waits, in the order they will be served.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LockStatus {
    /// Who holds it; none if it is free.
    #[serde(default)]
    pub holder: Option<Held>,
    /// Who waits for it, first first.
    #[serde(default)]
    pub waiting: Vec<Claim>,
}

impl LockStatus {
    /// Whether `work` holds it.
    pub fn is_held_by(&self, work: WorkId) -> bool {
        self.holder.as_ref().is_some_and(|h| h.claim.work == work)
    }

    /// Whether `work` waits for it.
    pub fn is_waiting(&self, work: WorkId) -> bool {
        self.waiting.iter().any(|c| c.work == work)
    }
}

/// A change of holder, as the lock tells every subscriber. Taking it again, reentrantly,
/// says nothing. Tagged by `event`.
///
/// A 1.x may add an event (ADR-0035). So a match outside this crate has an arm for one it
/// doesn't know:
///
/// ```
/// use tetera_job_api::LockEvent;
///
/// fn said(event: &LockEvent) -> &'static str {
///     match event {
///         LockEvent::Taken { .. } => "taken",
///         LockEvent::Released { .. } => "released",
///         _ => "another event",
///     }
/// }
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_job_api::LockEvent;
/// # fn said(event: &LockEvent) -> &'static str {
/// match event {
///     LockEvent::Taken { .. } => "taken",
///     LockEvent::Released { .. } => "released",
/// }
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
#[non_exhaustive]
pub enum LockEvent {
    /// It was taken.
    Taken {
        /// By whom.
        claim: Claim,
        /// When, by the lock's clock.
        at: Timestamp,
    },
    /// It was let go.
    Released {
        /// By whom.
        claim: Claim,
        /// When, by the lock's clock.
        at: Timestamp,
    },
}

/// Holds the lock until it drops.
#[must_use = "the lock is let go when the guard drops"]
pub struct LockGuard {
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl LockGuard {
    /// A guard that calls `release` when it drops, for an implementation of
    /// [`InstrumentLock`].
    pub fn new(release: impl FnOnce() + Send + 'static) -> Self {
        Self {
            release: Some(Box::new(release)),
        }
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

impl fmt::Debug for LockGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LockGuard").finish_non_exhaustive()
    }
}

/// The instrument lock. Every implementation passes [`contract::lock`](crate::contract::lock).
///
/// What it promises:
/// - one holder at a time, which may take it again;
/// - waiters served in the order they came: when its holder lets it go, the first waiter
///   holds it before the guard's drop returns;
/// - a wait ends at its timeout, measured on the lock's own clock, as `Busy` naming the
///   holder; with a zero timeout it doesn't wait;
/// - a cancelled wait ends at once, as `Cancelled`, and leaves no trace; a token already
///   cancelled wins, even over a free lock;
/// - [`InstrumentLock::status`] lists a waiter from when it begins to wait until it holds
///   the lock or gives up.
pub trait InstrumentLock: Send + Sync + fmt::Debug {
    /// Takes the lock for `claim`, waiting up to `timeout` while someone else holds it,
    /// unless `cancel` ends the wait.
    fn acquire(&self, claim: &Claim, timeout: Duration, cancel: &Cancel) -> Result<LockGuard>;

    /// Who holds it, and who waits.
    fn status(&self) -> LockStatus;

    /// Every change of holder from now.
    fn subscribe(&self) -> Receiver<LockEvent>;
}

/// The error for `claim`, refused because `holder` holds the lock.
fn busy(claim: &Claim, holder: Option<&Held>, waited: Duration) -> Error {
    let held = holder.map_or("someone".to_string(), |h| h.claim.to_string());
    let waited = if waited.is_zero() {
        String::new()
    } else {
        format!(", after {waited:?}")
    };
    Error::busy(format!(
        "the instrument is in use by {held}: {} can't take it{waited}",
        claim.kind
    ))
}

/// The instrument lock in one process, on a [`Clock`]: fair, reentrant by work, its waits
/// timed on the clock and ended by a [`Cancel`]. Clones are the same lock.
///
/// A waiter waits on the clock with a token of its own, which the holder's release cancels
/// as it hands the lock over, and which the caller's token cancels too. So a
/// [`ManualClock`](tetera_core::ManualClock) drives its timeouts, and no wait polls.
#[derive(Clone)]
pub struct FairLock {
    inner: Arc<Inner>,
}

struct Inner {
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    held: Option<Holding>,
    queue: VecDeque<Waiter>,
    /// The last ticket given: each holding and each waiter has its own.
    tickets: u64,
    listeners: Listeners<LockEvent>,
    #[cfg(test)]
    quirk: Option<Quirk>,
}

struct Holding {
    held: Held,
    ticket: u64,
}

struct Waiter {
    claim: Claim,
    ticket: u64,
    wake: Cancel,
}

/// A way of being wrong, for the suite's own tests.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quirk {
    /// It hands the lock to the last waiter, not the first.
    Lifo,
    /// A cancelled waiter returns, but stays in the queue.
    KeepsCancelled,
}

impl FairLock {
    /// A free lock, timed on `clock`.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            inner: Arc::new(Inner {
                clock,
                state: Mutex::default(),
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_quirk(clock: Arc<dyn Clock>, quirk: Quirk) -> Self {
        let lock = Self::new(clock);
        locked(&lock.inner.state).quirk = Some(quirk);
        lock
    }

    fn guard(&self, ticket: u64) -> LockGuard {
        let inner = Arc::clone(&self.inner);
        LockGuard::new(move || inner.release(ticket))
    }
}

impl Inner {
    fn tell(&self, state: &mut State, event: LockEvent) {
        state.listeners.send(&event);
    }

    /// Gives the lock to `claim` under `ticket`, now.
    fn grant(&self, state: &mut State, claim: Claim, ticket: u64) {
        let since = self.clock.stamp();
        self.tell(
            state,
            LockEvent::Taken {
                claim: claim.clone(),
                at: since,
            },
        );
        state.held = Some(Holding {
            held: Held {
                claim,
                since,
                depth: 1,
            },
            ticket,
        });
    }

    /// Lets go of one taking of the holding `ticket`; at the last, hands it to the first
    /// waiter, whose wait it then wakes.
    fn release(&self, ticket: u64) {
        let wake = {
            let mut state = locked(&self.state);
            let Some(holding) = state.held.as_mut().filter(|h| h.ticket == ticket) else {
                return;
            };
            holding.held.depth -= 1;
            if holding.held.depth > 0 {
                return;
            }
            let claim = holding.held.claim.clone();
            state.held = None;
            let at = self.clock.stamp();
            self.tell(&mut state, LockEvent::Released { claim, at });
            #[cfg(test)]
            let next = if state.quirk == Some(Quirk::Lifo) {
                state.queue.pop_back()
            } else {
                state.queue.pop_front()
            };
            #[cfg(not(test))]
            let next = state.queue.pop_front();
            next.map(|waiter| {
                self.grant(&mut state, waiter.claim, waiter.ticket);
                waiter.wake
            })
        };
        // Outside the state's lock, as waking takes the clock's.
        if let Some(wake) = wake {
            wake.cancel();
        }
    }
}

impl InstrumentLock for FairLock {
    fn acquire(&self, claim: &Claim, timeout: Duration, cancel: &Cancel) -> Result<LockGuard> {
        let inner = &self.inner;
        let (ticket, wake) = {
            let mut state = locked(&inner.state);
            if cancel.is_cancelled() {
                return Err(Error::cancelled(format!(
                    "{}'s wait for the instrument lock was cancelled",
                    claim.kind
                )));
            }
            if state.held.is_none() && state.queue.is_empty() {
                state.tickets += 1;
                let ticket = state.tickets;
                inner.grant(&mut state, claim.clone(), ticket);
                return Ok(self.guard(ticket));
            }
            if let Some(h) = state
                .held
                .as_mut()
                .filter(|h| h.held.claim.work == claim.work)
            {
                h.held.depth += 1;
                let ticket = h.ticket;
                return Ok(self.guard(ticket));
            }
            if timeout.is_zero() {
                return Err(busy(claim, state.held.as_ref().map(|h| &h.held), timeout));
            }
            state.tickets += 1;
            let ticket = state.tickets;
            let wake = Cancel::new();
            state.queue.push_back(Waiter {
                claim: claim.clone(),
                ticket,
                wake: wake.clone(),
            });
            (ticket, wake)
        };
        let deadline = inner.clock.now().saturating_add(timeout);
        let _linked = cancel.on_cancel({
            let wake = wake.clone();
            move || wake.cancel()
        });
        // Woken by the hand-over or the cancel, or at the deadline: the state says which.
        let _ = inner.clock.wait_until(deadline, &wake);
        let mut state = locked(&inner.state);
        let handed = state.held.as_ref().is_some_and(|h| h.ticket == ticket);
        if cancel.is_cancelled() {
            if handed {
                drop(state);
                inner.release(ticket);
            } else {
                #[cfg(test)]
                let keep = state.quirk == Some(Quirk::KeepsCancelled);
                #[cfg(not(test))]
                let keep = false;
                if !keep {
                    state.queue.retain(|w| w.ticket != ticket);
                }
            }
            return Err(Error::cancelled(format!(
                "{}'s wait for the instrument lock was cancelled",
                claim.kind
            )));
        }
        if handed {
            return Ok(self.guard(ticket));
        }
        state.queue.retain(|w| w.ticket != ticket);
        Err(busy(claim, state.held.as_ref().map(|h| &h.held), timeout))
    }

    fn status(&self) -> LockStatus {
        let state = locked(&self.inner.state);
        LockStatus {
            holder: state.held.as_ref().map(|h| h.held.clone()),
            waiting: state.queue.iter().map(|w| w.claim.clone()).collect(),
        }
    }

    fn subscribe(&self) -> Receiver<LockEvent> {
        locked(&self.inner.state).listeners.subscribe()
    }
}

impl fmt::Debug for FairLock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FairLock")
            .field("status", &self.status())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::{ErrorKind, ManualClock};

    const SAFETY: Duration = Duration::from_secs(30);

    fn manual() -> (ManualClock, FairLock) {
        let clock = ManualClock::default();
        (clock.clone(), FairLock::new(Arc::new(clock)))
    }

    #[test]
    fn a_wait_ends_at_its_timeout_on_the_locks_clock() {
        let (clock, lock) = manual();
        let (a, b) = (
            Claim::action("move", "A", "app"),
            Claim::action("move", "B", "app"),
        );
        let held = lock.acquire(&a, Duration::ZERO, &Cancel::new()).unwrap();
        std::thread::scope(|s| {
            let waiter = s.spawn(|| lock.acquire(&b, Duration::from_secs(2), &Cancel::new()));
            assert!(clock.wait_for_waiters(1, SAFETY));
            assert!(lock.status().is_waiting(b.work));
            assert!(clock.advance(Duration::from_millis(1_999)).is_empty());
            assert_eq!(clock.advance(Duration::from_millis(1)).len(), 1, "at 2 s");
            let err = waiter.join().unwrap().unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Busy);
            assert_eq!(
                err.message(),
                format!("the instrument is in use by {a}: move can't take it, after 2s")
            );
        });
        assert!(!lock.status().is_waiting(b.work) && lock.status().is_held_by(a.work));
        drop(held);
        assert_eq!(lock.status(), LockStatus::default());
    }

    #[test]
    fn a_hand_over_is_stamped_on_the_locks_clock_and_told_in_order() {
        let (clock, lock) = manual();
        let events = lock.subscribe();
        let (a, b) = (
            Claim::action("scan", "A", "app"),
            Claim::action("move", "B", "app"),
        );
        clock.advance(Duration::from_secs(5));
        let held = lock.acquire(&a, Duration::ZERO, &Cancel::new()).unwrap();
        let again = lock.acquire(&a, Duration::ZERO, &Cancel::new()).unwrap();
        assert_eq!(lock.status().holder.unwrap().depth, 2);
        std::thread::scope(|s| {
            let waiter = s.spawn(|| lock.acquire(&b, Duration::MAX, &Cancel::new()));
            assert!(clock.wait_for_waiters(1, SAFETY));
            clock.advance(Duration::from_secs(1));
            drop(again);
            assert!(lock.status().is_held_by(a.work), "still, once");
            drop(held);
            let holder = lock.status().holder.unwrap();
            assert_eq!(
                (holder.claim, holder.since.mono.as_duration()),
                (b.clone(), Duration::from_secs(6))
            );
            drop(waiter.join().unwrap().unwrap());
        });
        let seen: Vec<_> = events.try_iter().collect();
        // A manual clock's UTC is its origin, the epoch, plus its monotonic time.
        let at = |s| Timestamp {
            mono: tetera_core::MonoTime::from_duration(Duration::from_secs(s)),
            utc: tetera_core::UtcTime::UNIX_EPOCH.saturating_add(Duration::from_secs(s)),
        };
        assert_eq!(
            seen,
            [
                LockEvent::Taken {
                    claim: a.clone(),
                    at: at(5)
                },
                LockEvent::Released {
                    claim: a,
                    at: at(6)
                },
                LockEvent::Taken {
                    claim: b.clone(),
                    at: at(6)
                },
                LockEvent::Released {
                    claim: b,
                    at: at(6)
                },
            ]
        );
        assert!(format!("{lock:?}").starts_with("FairLock"));
    }

    #[test]
    fn statuses_and_events_serialise_tagged() {
        let claim = Claim::new(WorkId::Job { id: JobId::new() }, "scan", "A", "app");
        let json = serde_json::to_value(&claim).unwrap();
        assert_eq!(json["work"]["type"], "job");
        let event = LockEvent::Released {
            claim,
            at: Timestamp::default(),
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["event"], "released");
        assert_eq!(serde_json::from_value::<LockEvent>(json).unwrap(), event);
        assert_eq!(serde_json::to_value(LockUse::OptOut).unwrap(), "opt_out");
        let status = serde_json::to_value(LockStatus::default()).unwrap();
        assert_eq!(status, serde_json::json!({"holder": null, "waiting": []}));
        assert!(format!("{:?}", LockGuard::new(|| ())).starts_with("LockGuard"));
    }
}
