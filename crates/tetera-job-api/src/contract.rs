//! The contract suite (ADR-0012): public checks that a lock and a job service behave as
//! [`InstrumentLock`](crate::InstrumentLock) and [`JobService`] promise, each with an
//! implementation flawed on purpose that its check must catch.
//!
//! A suite runs on the implementation's own time, as ADR-0008 has it for the HAL's: in
//! tests, on one built with a `SystemClock`. No check sleeps a set time. A check that waits
//! for something waits through a `wait`, a channel, or by polling its condition, with the
//! safety net it is given, `net`: [`WAIT`] for an implementation that keeps its rules, less
//! for one flawed on purpose, so that its test fails soon. A check that something has not
//! happened, that a job is still queued or a waiter still waits, is made at a point the
//! trait promises: once the lock lists a waiter, once a guard's drop has returned, once a
//! job is seen ended.

pub mod jobs;
pub mod lock;

use crate::JobService;
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, SystemClock};

/// The safety net to give a suite for an implementation that keeps its rules: the longest a
/// check waits for anything before it fails.
pub const WAIT: Duration = Duration::from_secs(10);
/// How often a check looks again, while it polls.
const POLL: Duration = Duration::from_millis(1);
/// A wait that only its cancel or a hand-over ends.
const NEVER: Duration = Duration::from_secs(3_600);

/// Every check, each on a fresh service from `make`, each failing past `net`: the lock's, on
/// the service's lock, then the jobs'.
pub fn all(make: &dyn Fn() -> Box<dyn JobService>, net: Duration) {
    lock::all(&|| make().lock(), net);
    jobs::all(make, net);
}

/// The kind of error `result` is, if it is one.
fn kind<T>(result: tetera_core::Result<T>) -> Option<ErrorKind> {
    result.err().map(|e| e.kind())
}

/// What `what` gives once it gives something, polling; a panic naming `waiting_for` if it
/// gives nothing for `net`.
fn until<T>(waiting_for: &str, net: Duration, mut what: impl FnMut() -> Option<T>) -> T {
    let host = SystemClock::new();
    let cancel = Cancel::new();
    loop {
        if let Some(t) = what() {
            return t;
        }
        assert!(
            host.now().as_duration() < net,
            "{waiting_for}: not after {net:?}"
        );
        // Only a poll's interval: what ends the wait is what it waits for.
        let _ = host.wait_for(POLL, &cancel);
    }
}
