//! The instrument lock, as actions take it (ADR-0012, ADR-0021).
//!
//! - **A workflow's run takes it as its job:** the job service holds it while the job runs,
//!   as the workflow's descriptor says ([`LockUse`]).
//! - **An action that drives the instrument outside a job,** such as a move, takes it for
//!   itself with [`hold`], waiting at most [`ACTION_WAIT`]: 50 ms, as teta-wot's global lock
//!   waits. Past that it fails as busy, 409, saying who holds the lock.
//! - **An action that opts out,** such as a jog or a halt, takes nothing, and runs beside
//!   whoever holds it.
//! - **Its claim is its invocation's,** by the invocation the call began in ([`claim`]): an
//!   action that another calls in process, while the other holds the lock, takes it again
//!   at once, as teta-wot's children share their parent's lock.
//!
//! A property's setter that drives the instrument takes the lock in its own thread, with
//! [`take`], and answers busy through [`error::property`].

use crate::error;
use std::sync::Arc;
use std::time::Duration;
use teta_wot::prelude::{ActionCtx, ActionError};
use tetera_core::{Cancel, Result};
use tetera_job_api::{Claim, InstrumentLock, LockGuard, LockUse, WorkId};

/// How long an action outside a job waits for the instrument lock, on the lock's clock,
/// before it fails as busy: 50 ms, as teta-wot's global lock waits.
pub const ACTION_WAIT: Duration = Duration::from_millis(50);

/// The claim of the action `ctx` runs for: of `kind`, as `stage.move_absolute`, titled
/// `title` for people, for `owner`. Its work is the invocation the call began in, so that
/// an action called in process by another that holds the lock takes it again at once.
pub fn claim(ctx: &ActionCtx, kind: &str, title: &str, owner: &str) -> Claim {
    let work = WorkId::Action {
        id: ctx.scope().lock_owner(),
    };
    Claim::new(work, kind, title, owner)
}

/// Takes `lock` for `claim`, in this thread, waiting at most [`ACTION_WAIT`] on the lock's
/// clock: the guard, which lets it go when it drops.
/// [`ErrorKind::Busy`](tetera_core::ErrorKind) past the wait, naming who holds it.
pub fn take(lock: &dyn InstrumentLock, claim: &Claim) -> Result<LockGuard> {
    lock.acquire(claim, ACTION_WAIT, &Cancel::new())
}

/// Holds `lock` for `claim`, as `uses` says, for an action: the guard, which lets it go when
/// it drops, for exclusive work; nothing for work that opts out. Waited for off the async
/// threads. Busy past [`ACTION_WAIT`] fails as teta-wot's lock-busy error, 409, saying who
/// holds the lock.
pub async fn hold(
    lock: Arc<dyn InstrumentLock>,
    uses: LockUse,
    claim: Claim,
) -> std::result::Result<Option<LockGuard>, ActionError> {
    if uses == LockUse::OptOut {
        return Ok(None);
    }
    let taken = tokio::task::spawn_blocking(move || take(&*lock, &claim))
        .await
        .map_err(ActionError::from)?;
    taken.map(Some).map_err(error::action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::{Clock, ManualClock};
    use tetera_job_api::FairLock;

    /// How long a test waits for what it expects, in real time, before it fails: a safety
    /// net, never a measure.
    const NET: Duration = Duration::from_secs(10);

    fn lock() -> (ManualClock, Arc<FairLock>) {
        let clock = ManualClock::default();
        let time: Arc<dyn Clock> = Arc::new(clock.clone());
        (clock, Arc::new(FairLock::new(time)))
    }

    fn action(kind: &str) -> Claim {
        Claim::action(kind, "a test", "test")
    }

    #[tokio::test]
    async fn exclusive_work_holds_the_lock_and_work_that_opts_out_takes_nothing() {
        let (_clock, lock) = lock();
        let moved = action("stage.move_absolute");
        let guard = hold(lock.clone(), LockUse::Exclusive, moved.clone())
            .await
            .unwrap();
        assert!(guard.is_some());
        assert!(lock.status().is_held_by(moved.work));
        // A jog runs beside it.
        let jog = hold(lock.clone(), LockUse::OptOut, action("stage.jog")).await;
        assert!(jog.unwrap().is_none());
        drop(guard);
        assert_eq!(lock.status().holder, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wait_past_50_ms_on_the_locks_clock_fails_with_409_naming_the_holder() {
        let (clock, lock) = lock();
        let scan = action("smart_scan");
        let held = take(&*lock, &scan).unwrap();
        let moved = action("stage.move_absolute");
        let waiting = tokio::spawn(hold(lock.clone(), LockUse::Exclusive, moved.clone()));
        // Its wait ends at 50 ms on the lock's clock, which moves only when it is told.
        assert!(clock.wait_for_waiters(1, NET));
        assert!(lock.status().is_waiting(moved.work));
        assert!(
            clock
                .advance(ACTION_WAIT - Duration::from_millis(1))
                .is_empty()
        );
        assert_eq!(clock.advance(Duration::from_millis(1)).len(), 1, "at 50 ms");
        let refused = waiting.await.unwrap().unwrap_err();
        let problem = refused.problem();
        assert_eq!(problem.status, Some(409), "{problem:?}");
        let detail = problem.detail.unwrap_or_default();
        assert!(detail.contains("smart_scan"), "{detail}");
        drop(held);
    }
}
