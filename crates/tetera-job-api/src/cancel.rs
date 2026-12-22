//! Cancellation (ADR-0012): a [`CancelToken`] that a job's work checks, built on
//! `tetera-core`'s [`Cancel`], with the [`CancelReason`] it was cancelled for.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{Arc, OnceLock};
use tetera_core::{Cancel, Error, Result};

/// Why a job was cancelled. More reasons may come, so a `match` on it needs a last arm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum CancelReason {
    /// Someone asked: the owner, client or job that cancelled it.
    Requested {
        /// Who asked.
        by: String,
    },
    /// The job service is stopping, for a shutdown or a restart.
    Shutdown,
}

impl CancelReason {
    /// Cancelled because `by` asked.
    pub fn requested(by: impl Into<String>) -> Self {
        Self::Requested { by: by.into() }
    }
}

impl fmt::Display for CancelReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Requested { by } => write!(f, "cancelled by {by}"),
            Self::Shutdown => f.write_str("cancelled: the job service is stopping"),
        }
    }
}

/// A token that a job's work checks: cloned, it is the same token. Once cancelled, it stays
/// so, with the reason it was first cancelled for.
///
/// It wraps a [`Cancel`], which [`CancelToken::as_cancel`] lends to every wait that takes
/// one: [`Clock::wait_until`](tetera_core::Clock::wait_until), a device's `wait`, the
/// instrument lock's [`acquire`](crate::InstrumentLock::acquire). So cancelling the token
/// ends them all at once.
///
/// ```
/// use tetera_core::ErrorKind;
/// use tetera_job_api::{CancelReason, CancelToken};
///
/// let token = CancelToken::new();
/// assert!(token.check().is_ok());
/// assert!(token.cancel(CancelReason::requested("app")));
/// assert!(!token.cancel(CancelReason::Shutdown), "the first reason stays");
/// let err = token.check().unwrap_err();
/// assert_eq!((err.kind(), err.message()), (ErrorKind::Cancelled, "cancelled by app"));
/// assert!(token.as_cancel().is_cancelled());
/// ```
#[derive(Clone, Default)]
pub struct CancelToken {
    cancel: Cancel,
    reason: Arc<OnceLock<CancelReason>>,
}

impl CancelToken {
    /// A token not yet cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels it for `reason`, and wakes every wait on it: whether this call cancelled it.
    /// A token already cancelled keeps its first reason.
    pub fn cancel(&self, reason: CancelReason) -> bool {
        // The reason first, so whoever wakes finds it.
        let first = self.reason.set(reason).is_ok();
        self.cancel.cancel();
        first
    }

    /// Whether it has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Why it was cancelled, if it was, and for a reason: none if its [`Cancel`] was
    /// cancelled directly.
    pub fn reason(&self) -> Option<CancelReason> {
        self.reason.get().cloned()
    }

    /// The [`Cancel`] it wraps, for the waits that take one.
    pub fn as_cancel(&self) -> &Cancel {
        &self.cancel
    }

    /// The error a cancelled job ends with: of kind
    /// [`Cancelled`](tetera_core::ErrorKind::Cancelled), saying why.
    pub fn error(&self) -> Error {
        match self.reason.get() {
            Some(reason) => Error::cancelled(reason.to_string()),
            None => Error::cancelled("cancelled"),
        }
    }

    /// [`CancelToken::error`] once it has been cancelled: work `?`s it between its steps.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(self.error());
        }
        Ok(())
    }
}

impl fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancelToken")
            .field("cancelled", &self.is_cancelled())
            .field("reason", &self.reason.get())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tetera_core::{Clock, ErrorKind, ManualClock};

    #[test]
    fn a_token_ends_a_clocks_wait_and_keeps_its_first_reason() {
        let clock = ManualClock::default();
        let token = CancelToken::new();
        std::thread::scope(|s| {
            let waiter = s.spawn(|| clock.wait_for(Duration::from_secs(3_600), token.as_cancel()));
            assert!(clock.wait_for_waiters(1, Duration::from_secs(30)));
            assert!(
                token.clone().cancel(CancelReason::Shutdown),
                "a clone is the token"
            );
            assert!(waiter.join().unwrap().is_err());
        });
        assert!(!token.cancel(CancelReason::requested("app")));
        assert_eq!(token.reason(), Some(CancelReason::Shutdown));
        let err = token.check().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Cancelled);
        assert_eq!(err.message(), "cancelled: the job service is stopping");
        assert!(format!("{token:?}").contains("cancelled: true"));
    }

    #[test]
    fn a_token_cancelled_without_a_reason_still_says_so() {
        let token = CancelToken::new();
        assert_eq!(token.reason(), None);
        token.as_cancel().cancel();
        assert!(token.is_cancelled());
        assert_eq!(token.reason(), None);
        assert_eq!(token.check().unwrap_err().message(), "cancelled");
    }

    #[test]
    fn reasons_serialise_tagged_by_kind() {
        let reason = CancelReason::requested("app");
        let json = serde_json::to_value(&reason).unwrap();
        assert_eq!(json, serde_json::json!({"kind": "requested", "by": "app"}));
        assert_eq!(
            serde_json::from_value::<CancelReason>(json).unwrap(),
            reason
        );
        let shutdown = serde_json::to_value(CancelReason::Shutdown).unwrap();
        assert_eq!(shutdown, serde_json::json!({"kind": "shutdown"}));
    }
}
