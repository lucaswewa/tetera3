//! How the stage ends its motions on time, and how its waits wait: the HAL fakes' own helpers,
//! which are the HAL's to keep, so the stage has its copy.

use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, MonoTime, Result};

/// Calls `then` with the time, on a thread named `name`, once `clock` reaches `end`, unless
/// `cancel` is cancelled first.
pub(crate) fn on_time(
    clock: &Arc<dyn Clock>,
    end: MonoTime,
    cancel: Cancel,
    name: &str,
    then: impl FnOnce(MonoTime) + Send + 'static,
) -> Result<()> {
    let clock = clock.clone();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            if let Ok(now) = clock.wait_until(end, &cancel) {
                then(now);
            }
        })
        .map(drop)
        .map_err(|e| Error::internal(format!("couldn't start the {name}'s timer: {e}")))
}

/// What a wait finds when it looks at the stage.
pub(crate) enum Look<T> {
    /// It is still: what the wait gives.
    Done(Result<T>),
    /// Still `doing` it, until `end` at the latest; `wake` is cancelled when anything
    /// changes.
    NotYet {
        /// What it is doing, as a wait that runs out says.
        doing: String,
        /// When the motion ends, if nothing changes.
        end: MonoTime,
        /// Cancelled on any change.
        wake: Cancel,
    },
}

/// Waits until `look` finds the motion done; past `timeout` on `clock`, a `Timeout` error
/// saying what `device` was still doing; once `cancel` is cancelled, `Cancelled`. Between
/// looks it waits on the clock until the motion's end, the deadline or a change, whichever
/// comes first.
pub(crate) fn wait<T>(
    clock: &Arc<dyn Clock>,
    device: &str,
    timeout: Duration,
    cancel: &Cancel,
    mut look: impl FnMut() -> Look<T>,
) -> Result<T> {
    let deadline = clock.now().saturating_add(timeout);
    loop {
        let (doing, end, wake) = match look() {
            Look::Done(result) => return result,
            Look::NotYet { doing, end, wake } => (doing, end, wake),
        };
        if cancel.is_cancelled() {
            return Err(Error::cancelled(format!(
                "the wait for the {device} was cancelled"
            )));
        }
        if clock.now() >= deadline {
            return Err(Error::timeout(format!(
                "the {device} was still {doing} after {timeout:?}"
            )));
        }
        let _woken = cancel.on_cancel({
            let wake = wake.clone();
            move || wake.cancel()
        });
        // Ended early by any change or the cancel, or on time: either way, it looks again.
        let _ = clock.wait_until(end.min(deadline), &wake);
    }
}
