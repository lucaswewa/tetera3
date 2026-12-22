//! Fakes of each kind of device, with faults on demand, for the contract suites and for other
//! crates' tests.
//!
//! Each fake takes all its time from the [`Clock`] it is given (ADR-0008, rule 6), and paces
//! its work on it, so a test on a [`ManualClock`](tetera_core::ManualClock) drives it step by
//! step. The helpers here end each fake's timed work on time, and make its waits. Each fake
//! and its faults are re-exported here, so `fake::FakeCamera` names what
//! `fake::camera::FakeCamera` does.

pub mod camera;
pub mod illumination;
pub mod objective;
pub mod stage;

pub use camera::{CameraFault, FakeCamera};
pub use illumination::{FakeIllumination, IlluminationFault};
pub use objective::{FakeTurret, TurretFault};
pub use stage::{FakeStage, Pace, StageFault};

use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, MonoTime, Result};

/// Calls `then` with the time, on a thread named `name`, once `clock` reaches `end`, unless
/// `cancel` is cancelled first: how each fake ends its timed work on time.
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

/// What a fake finds when a wait looks at it.
pub(crate) enum Look<T> {
    /// Its work has ended: what the wait gives.
    Done(Result<T>),
    /// Still `doing` it, until `end` at the latest; `wake` is cancelled when anything
    /// changes.
    NotYet {
        /// What it is doing, as a wait that runs out says.
        doing: String,
        /// When the work ends, if nothing changes.
        end: MonoTime,
        /// Cancelled on any change.
        wake: Cancel,
    },
}

/// How each fake waits: until `look` finds its work done; past `timeout` on `clock`, a
/// `Timeout` error saying what `device` was still doing; once `cancel` is cancelled,
/// `Cancelled`. Between looks it waits on the clock until the work's end, the deadline or a
/// change, whichever comes first.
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
