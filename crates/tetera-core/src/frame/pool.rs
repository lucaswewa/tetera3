//! The frame pool (ADR-0006): a fixed number of buffers, all allocated when the pool is
//! made, so a running camera allocates nothing.
//!
//! [`FramePool::take`] lends a buffer as a [`FrameMut`], which a camera fills and then
//! [freezes](FrameMut::freeze) into a [`Frame`]. Frames share their buffer by reference
//! count; when the last clone drops, the buffer goes back to the pool. A take never
//! waits: with every buffer lent, it fails with [`Exhausted`], and the pool tells its
//! subscribers, so a camera drops the frame and counts it rather than stalling.
//!
//! ```
//! use tetera_core::frame::{FrameLayout, FramePool, HostAllocator, PixelFormat, PoolEvent};
//!
//! let layout = FrameLayout::new(PixelFormat::Mono8, 64, 48)?;
//! let pool = FramePool::new(layout, 2, &HostAllocator)?;
//! let events = pool.subscribe();
//! let (a, b) = (pool.take()?.freeze(), pool.take()?.freeze());
//! assert!(pool.take().is_err());
//! assert_eq!(events.try_recv(), Ok(PoolEvent::Exhausted { capacity: 2 }));
//! drop(a);
//! let c = pool.take()?;
//! assert_eq!(events.try_recv(), Ok(PoolEvent::Recovered { missed: 1 }));
//! # drop((b, c));
//! # Ok::<(), tetera_core::Error>(())
//! ```

use super::format::FrameLayout;
use super::meta::FrameMeta;
use crate::error::{Error, Result};
use crate::lock;
use std::fmt;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};

/// Every buffer starts on a multiple of this many bytes: a page, for DMA.
pub const BUFFER_ALIGN: usize = 4096;

/// Memory a frame's pixels live in.
pub trait BufferStorage: Send + Sync {
    /// Its bytes.
    fn bytes(&self) -> &[u8];
    /// Its bytes, to write.
    fn bytes_mut(&mut self) -> &mut [u8];
}

/// Where a pool's buffers come from: plain host memory here, pinned memory for CUDA later.
pub trait Allocator: Send + Sync {
    /// A zeroed buffer of `len` bytes, starting on a multiple of [`BUFFER_ALIGN`].
    fn allocate(&self, len: usize) -> Result<Box<dyn BufferStorage>>;
}

/// Plain host memory.
#[derive(Debug, Clone, Copy, Default)]
pub struct HostAllocator;

/// A host buffer, aligned by starting inside a slightly larger allocation: no unsafe code.
struct HostBuffer {
    bytes: Vec<u8>,
    start: usize,
    len: usize,
}

impl BufferStorage for HostBuffer {
    fn bytes(&self) -> &[u8] {
        &self.bytes[self.start..self.start + self.len]
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes[self.start..self.start + self.len]
    }
}

impl Allocator for HostAllocator {
    fn allocate(&self, len: usize) -> Result<Box<dyn BufferStorage>> {
        let total = len.checked_add(BUFFER_ALIGN - 1).ok_or_else(|| {
            Error::invalid_argument(format!("a buffer of {len} bytes is too large"))
        })?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(total).map_err(|e| {
            Error::internal(format!("{total} bytes for a frame aren't available: {e}"))
        })?;
        // The reservation holds, so the vector doesn't move as it fills.
        bytes.resize(total, 0);
        let start = (BUFFER_ALIGN - bytes.as_ptr() as usize % BUFFER_ALIGN) % BUFFER_ALIGN;
        Ok(Box::new(HostBuffer { bytes, start, len }))
    }
}

/// What a pool tells its subscribers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolEvent {
    /// A take found every buffer lent: the first such take since the pool last lent one.
    Exhausted {
        /// Buffers the pool holds in all.
        capacity: usize,
    },
    /// A take succeeded again after the pool ran out.
    Recovered {
        /// The takes that failed in between: frames a camera dropped.
        missed: u64,
    },
}

/// A take that found every buffer lent. It converts into an [`Error`] of kind
/// [`Busy`](crate::ErrorKind::Busy).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exhausted {
    /// Buffers the pool holds in all.
    pub capacity: usize,
}

impl fmt::Display for Exhausted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "all {} buffers of the frame pool are in use",
            self.capacity
        )
    }
}

impl std::error::Error for Exhausted {}

impl From<Exhausted> for Error {
    fn from(e: Exhausted) -> Self {
        Error::busy(e.to_string())
    }
}

/// A pool's counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolStats {
    /// Buffers it holds in all, all allocated when it was made.
    pub capacity: usize,
    /// Buffers lent out now.
    pub in_use: usize,
    /// Buffers lent since it was made.
    pub takes: u64,
    /// Takes that found every buffer lent.
    pub misses: u64,
}

struct State {
    free: Vec<Box<dyn BufferStorage>>,
    takes: u64,
    misses: u64,
    /// Takes missed since the pool last lent a buffer.
    missed_in_a_row: u64,
    subscribers: Vec<Sender<PoolEvent>>,
}

impl State {
    fn tell(&mut self, event: PoolEvent) {
        self.subscribers.retain(|s| s.send(event).is_ok());
    }
}

struct Shared {
    layout: FrameLayout,
    capacity: usize,
    state: Mutex<State>,
}

/// Hands a buffer back to its pool, or frees it if the pool is gone.
fn give_back(pool: &Weak<Shared>, buffer: Box<dyn BufferStorage>) {
    if let Some(shared) = pool.upgrade() {
        lock(&shared.state).free.push(buffer);
    }
}

/// A fixed set of frame buffers of one layout. Cloning it shares the same pool.
#[derive(Clone)]
pub struct FramePool {
    shared: Arc<Shared>,
}

impl FramePool {
    /// A pool of `count` buffers for frames of `layout`, all allocated now.
    pub fn new(layout: FrameLayout, count: usize, allocator: &dyn Allocator) -> Result<Self> {
        if count == 0 {
            return Err(Error::invalid_argument(
                "a frame pool needs at least one buffer",
            ));
        }
        let free = (0..count)
            .map(|_| allocator.allocate(layout.bytes()))
            .collect::<Result<Vec<_>>>()?;
        let state = State {
            free,
            takes: 0,
            misses: 0,
            missed_in_a_row: 0,
            subscribers: Vec::new(),
        };
        Ok(Self {
            shared: Arc::new(Shared {
                layout,
                capacity: count,
                state: Mutex::new(state),
            }),
        })
    }

    /// The layout of its frames.
    pub fn layout(&self) -> &FrameLayout {
        &self.shared.layout
    }

    /// Lends a buffer, without waiting: [`Exhausted`] if every buffer is lent. Its bytes are
    /// whatever the last frame left in them.
    pub fn take(&self) -> Result<FrameMut, Exhausted> {
        let shared = &self.shared;
        let mut state = lock(&shared.state);
        let Some(buffer) = state.free.pop() else {
            state.misses += 1;
            state.missed_in_a_row += 1;
            if state.missed_in_a_row == 1 {
                state.tell(PoolEvent::Exhausted {
                    capacity: shared.capacity,
                });
            }
            return Err(Exhausted {
                capacity: shared.capacity,
            });
        };
        state.takes += 1;
        let missed = std::mem::take(&mut state.missed_in_a_row);
        if missed > 0 {
            state.tell(PoolEvent::Recovered { missed });
        }
        Ok(FrameMut {
            buffer: Some(buffer),
            layout: shared.layout,
            meta: FrameMeta::default(),
            pool: Arc::downgrade(shared),
        })
    }

    /// A channel on which the pool tells its events from now on.
    pub fn subscribe(&self) -> Receiver<PoolEvent> {
        let (send, receive) = mpsc::channel();
        lock(&self.shared.state).subscribers.push(send);
        receive
    }

    /// Its counts now.
    pub fn stats(&self) -> PoolStats {
        let state = lock(&self.shared.state);
        PoolStats {
            capacity: self.shared.capacity,
            in_use: self.shared.capacity - state.free.len(),
            takes: state.takes,
            misses: state.misses,
        }
    }
}

impl fmt::Debug for FramePool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FramePool")
            .field("layout", self.layout())
            .field("stats", &self.stats())
            .finish()
    }
}

/// A frame being filled: one owner, its pixels writable. [`FrameMut::freeze`] makes it a
/// [`Frame`] to share. Dropped unfrozen, its buffer goes back to the pool.
pub struct FrameMut {
    buffer: Option<Box<dyn BufferStorage>>,
    layout: FrameLayout,
    meta: FrameMeta,
    pool: Weak<Shared>,
}

impl FrameMut {
    /// Its layout.
    pub fn layout(&self) -> &FrameLayout {
        &self.layout
    }

    /// Its metadata.
    pub fn meta(&self) -> &FrameMeta {
        &self.meta
    }

    /// Its metadata, to fill.
    pub fn meta_mut(&mut self) -> &mut FrameMeta {
        &mut self.meta
    }

    /// Its bytes, padding included.
    pub fn data(&self) -> &[u8] {
        self.buffer.as_deref().map_or(&[], BufferStorage::bytes)
    }

    /// Its bytes, to write.
    pub fn data_mut(&mut self) -> &mut [u8] {
        match self.buffer.as_deref_mut() {
            Some(buffer) => buffer.bytes_mut(),
            None => &mut [],
        }
    }

    /// Makes it a frame to share, read-only from now on.
    pub fn freeze(mut self) -> Frame {
        Frame(Arc::new(Frozen {
            buffer: self.buffer.take(),
            layout: self.layout,
            meta: std::mem::take(&mut self.meta),
            pool: std::mem::take(&mut self.pool),
        }))
    }
}

impl Drop for FrameMut {
    fn drop(&mut self) {
        if let Some(buffer) = self.buffer.take() {
            give_back(&self.pool, buffer);
        }
    }
}

impl fmt::Debug for FrameMut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FrameMut")
            .field("layout", &self.layout)
            .field("meta", &self.meta)
            .finish_non_exhaustive()
    }
}

struct Frozen {
    buffer: Option<Box<dyn BufferStorage>>,
    layout: FrameLayout,
    meta: FrameMeta,
    pool: Weak<Shared>,
}

impl Drop for Frozen {
    fn drop(&mut self) {
        if let Some(buffer) = self.buffer.take() {
            give_back(&self.pool, buffer);
        }
    }
}

/// A frame to share, between threads too: read-only, and cloning it is cheap and shares
/// its pixels. When the last clone drops, its buffer goes back to the pool.
#[derive(Clone)]
pub struct Frame(Arc<Frozen>);

impl Frame {
    /// Its layout.
    pub fn layout(&self) -> &FrameLayout {
        &self.0.layout
    }

    /// Its metadata.
    pub fn meta(&self) -> &FrameMeta {
        &self.0.meta
    }

    /// Its bytes, padding included.
    pub fn data(&self) -> &[u8] {
        self.0.buffer.as_deref().map_or(&[], BufferStorage::bytes)
    }

    /// How many clones share it now.
    pub fn shares(&self) -> usize {
        Arc::strong_count(&self.0)
    }
}

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("layout", self.layout())
            .field("meta", self.meta())
            .field("shares", &self.shares())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorKind;
    use crate::frame::format::{BayerPattern, PixelFormat};
    use std::collections::HashSet;
    use std::sync::mpsc::TryRecvError;

    fn pool(count: usize) -> FramePool {
        let raw = PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap();
        let layout = FrameLayout::new(raw, 64, 32).unwrap();
        FramePool::new(layout, count, &HostAllocator).unwrap()
    }

    #[test]
    fn buffers_are_aligned_and_zeroed() {
        for len in [1, 4_095, 4_096, 39_923_712] {
            let buffer = HostAllocator.allocate(len).unwrap();
            assert_eq!(buffer.bytes().len(), len);
            assert_eq!(buffer.bytes().as_ptr() as usize % BUFFER_ALIGN, 0, "{len}");
            assert!(buffer.bytes().iter().all(|&b| b == 0));
        }
        assert!(HostAllocator.allocate(usize::MAX).is_err());
        assert!(
            HostAllocator.allocate(usize::MAX - BUFFER_ALIGN).is_err(),
            "more than there is"
        );
    }

    #[test]
    fn a_warm_pool_reuses_its_buffers() {
        let pool = pool(4);
        let mut seen = HashSet::new();
        for i in 0..1_000u64 {
            let mut frame = pool.take().expect("a buffer came back");
            seen.insert(frame.data().as_ptr() as usize);
            frame.data_mut()[0] = i as u8;
            frame.meta_mut().seq = i;
            let shared = frame.freeze();
            let copy = shared.clone();
            assert_eq!((copy.meta().seq, copy.data()[0]), (i, i as u8));
        }
        assert!(seen.len() <= 4, "{} buffers for 1,000 frames", seen.len());
        let stats = pool.stats();
        assert_eq!(
            (stats.takes, stats.in_use, stats.misses, stats.capacity),
            (1_000, 0, 0, 4)
        );
    }

    #[test]
    fn a_buffer_comes_back_only_when_the_last_share_drops() {
        let pool = pool(2);
        let frame = pool.take().unwrap().freeze();
        let (a, b) = (frame.clone(), frame.clone());
        assert_eq!((frame.shares(), pool.stats().in_use), (3, 1));
        drop((frame, a));
        assert_eq!(pool.stats().in_use, 1, "one share is still out");
        drop(b);
        assert_eq!(pool.stats().in_use, 0);
        let unfrozen = pool.take().unwrap();
        assert_eq!(pool.stats().in_use, 1);
        drop(unfrozen);
        assert_eq!(pool.stats().in_use, 0, "an unfrozen frame comes back too");
    }

    #[test]
    fn running_out_is_an_event_and_an_error_not_a_panic() {
        let pool = pool(2);
        let events = pool.subscribe();
        let held: Vec<FrameMut> = (0..2).map(|_| pool.take().unwrap()).collect();
        for _ in 0..3 {
            assert_eq!(pool.take().unwrap_err(), Exhausted { capacity: 2 });
        }
        assert_eq!(events.try_recv(), Ok(PoolEvent::Exhausted { capacity: 2 }));
        assert_eq!(
            events.try_recv(),
            Err(TryRecvError::Empty),
            "told once, not per miss"
        );
        let err: Error = pool.take().unwrap_err().into();
        assert_eq!(err.kind(), ErrorKind::Busy);
        assert_eq!(
            err.to_string(),
            "all 2 buffers of the frame pool are in use"
        );
        drop(held);
        let _again = pool.take().unwrap();
        assert_eq!(events.try_recv(), Ok(PoolEvent::Recovered { missed: 4 }));
        assert_eq!(pool.stats().misses, 4);
        let _second = pool.take().unwrap();
        assert_eq!(events.try_recv(), Err(TryRecvError::Empty));
        let _third = pool.take().unwrap_err();
        assert_eq!(
            events.try_recv(),
            Ok(PoolEvent::Exhausted { capacity: 2 }),
            "and again"
        );
    }

    #[test]
    fn a_subscriber_that_left_is_forgotten() {
        let pool = pool(1);
        drop(pool.subscribe());
        let staying = pool.subscribe();
        let _held = pool.take().unwrap();
        assert!(pool.take().is_err());
        assert_eq!(staying.try_recv(), Ok(PoolEvent::Exhausted { capacity: 1 }));
        assert_eq!(lock(&pool.shared.state).subscribers.len(), 1);
    }

    #[test]
    fn a_frame_outliving_its_pool_frees_its_buffer() {
        let pool = pool(1);
        let frame = pool.take().unwrap().freeze();
        assert!(pool.clone().take().is_err(), "a clone is the same pool");
        drop(pool);
        assert_eq!(frame.data().len(), 64 * 2 * 32);
        drop(frame);
    }

    #[test]
    fn many_threads_take_share_and_return_without_losing_a_buffer() {
        let pool = pool(16);
        std::thread::scope(|s| {
            for t in 0..8u64 {
                let pool = &pool;
                s.spawn(move || {
                    for i in 0..500u64 {
                        let mut frame = pool.take().expect("a buffer for each thread, and more");
                        frame.meta_mut().seq = t * 1_000 + i;
                        let shared = frame.freeze();
                        let copy = shared.clone();
                        assert_eq!(copy.meta().seq, t * 1_000 + i);
                    }
                });
            }
        });
        let stats = pool.stats();
        assert_eq!((stats.in_use, stats.takes, stats.misses), (0, 4_000, 0));
    }

    #[test]
    fn an_empty_pool_is_refused_and_frames_describe_themselves() {
        let layout = FrameLayout::new(PixelFormat::Mono8, 8, 8).unwrap();
        assert!(FramePool::new(layout, 0, &HostAllocator).is_err());
        let pool = pool(1);
        let frame = pool.take().unwrap();
        assert!(format!("{frame:?}").starts_with("FrameMut"));
        let frame = frame.freeze();
        assert!(format!("{frame:?}").contains("shares: 1"));
        assert!(format!("{pool:?}").contains("in_use: 1"));
    }
}
