//! The contract suites: public functions that check a device of each kind behaves as its trait
//! promises, each with a device flawed on purpose that its check must catch (ADR-0008,
//! rule 7).
//!
//! Each suite is `all(make, net)`: every check, each on a fresh device from `make`. A check
//! that waits for something fails past `net`, its safety net: [`WAIT`] for a device that
//! keeps its rules, longer for a device whose work takes longer, such as a real stage
//! homing, and shorter for a device flawed on purpose, so that its test fails soon. The
//! checks never wait a fixed time, and the net is no measure of how fast a device is.

use std::time::Duration;

pub mod camera;
pub mod illumination;
pub mod objective;
pub mod stage;

/// The safety net to give a suite for a device that keeps its rules: the longest a check
/// waits for a frame, an event or a move to end, before it fails.
pub const WAIT: Duration = Duration::from_secs(10);
