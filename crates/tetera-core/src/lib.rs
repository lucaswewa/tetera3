//! The types every Tetera crate shares, at layer 0 (plan §4.1). It does no I/O and has no
//! async code.
//!
//! **Frozen** at the extension API's `1.0.0-alpha.1`, with the contracts, by P0.14 on
//! 2026-12-22, as extensions build against it through `tetera_ext_api::core`, and at its
//! `1.0.0`, for every 1.x, by P2.23 on 2026-12-27 (ADR-0035): a 1.x may add to what this
//! crate makes public, as a pixel format, and keeps what it has. Each change is a phase of
//! its own: it bumps that version, and updates every caller with it (plan §7.5). Every
//! phase uses this crate, so that phase runs between waves. A phase that needs something
//! new here keeps it in its own crate until then, and says so in its notes.
//!
//! - [`units`]: lengths in micrometres, times as durations, and their conversions at the
//!   API's edge;
//! - [`geometry`]: points and vectors typed by their space (pixels, the stage's µm), affine
//!   maps with their inverses, pixel rectangles, XYZ stage positions;
//! - [`id`]: typed IDs that sort by creation;
//! - [`error`]: one error type, with a kind and a chain of context;
//! - [`time`]: monotonic time, UTC, and a timestamp pairing both;
//! - [`clock`]: the [`Clock`] all time comes from: the system's, and a manual one for tests;
//! - [`frame`]: pixel formats, layouts with their stride, metadata, the pool, and views;
//! - [`digest`]: SHA-256, for provenance;
//! - [`schema`]: a value checked against a JSON Schema, within the subset `schemars` writes,
//!   saying where each problem is: a node's parameters, and settings given as a schema alone.
//!
//! The decisions behind them are ADR-0005 (units, coordinates and the clock) and ADR-0006
//! (the frame model and its pool). The schema subset is ADR-0009's.

pub mod clock;
pub mod digest;
pub mod error;
pub mod frame;
pub mod geometry;
pub mod id;
pub mod schema;
pub mod time;
pub mod units;

pub use clock::{Cancel, Cancelled, Clock, ManualClock, SystemClock};
pub use error::{Error, ErrorKind, Result, ResultExt};
pub use frame::{Frame, FrameLayout, FrameMeta, FrameMut, FramePool, PixelFormat, PixelView};
pub use geometry::{Affine2, PointPx, PointUm, Rect, StagePos, VectorPx, VectorUm};
pub use id::Id;
pub use time::{MonoTime, Timestamp, UtcTime};
pub use units::Um;

/// The value behind `mutex`, even if a thread panicked while holding it: every state this
/// crate guards stays whole between its statements.
pub(crate) fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
