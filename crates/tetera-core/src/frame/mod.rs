//! The frame model (ADR-0006): one way to hold a frame from any camera, real or simulated,
//! that every later stage shares without copying.
//!
//! - [`format`](mod@format): pixel formats, Bayer patterns and their phase after a crop,
//!   layouts with their stride, and binning;
//! - [`meta`]: what a frame carries besides its pixels;
//! - [`pool`]: the fixed pool of buffers, frames being filled, and frames shared;
//! - [`view`]: read-only views of planes, rows, samples and Bayer sites.

pub mod format;
pub mod meta;
pub mod pool;
pub mod view;

pub use format::{BayerPattern, Binning, Channel, FrameLayout, PixelFormat, ROW_ALIGN};
pub use meta::{Device, FrameMeta};
pub use pool::{
    Allocator, BufferStorage, Exhausted, Frame, FrameMut, FramePool, HostAllocator, PoolEvent,
    PoolStats,
};
pub use view::PixelView;
