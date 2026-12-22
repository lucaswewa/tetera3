//! Page-locked host memory, for frame pools (ADR-0017): copies between it and the device run
//! at the bus's full speed, with no copy between. Its buffers are portable, so any context
//! may copy from them, and cached for the CPU, not write-combined, since the CPU reads frames
//! too.

use super::hardware;
use cudarc::driver::sys;
use cudarc::driver::{CudaContext, PinnedHostSlice};
use std::fmt;
use std::sync::Arc;
use tetera_core::frame::pool::BUFFER_ALIGN;
use tetera_core::frame::{Allocator, BufferStorage};
use tetera_core::{Error, Result};

/// An allocator of pinned host memory on a device's context, for a
/// [`FramePool`](tetera_core::FramePool): its buffers are zeroed and start on a multiple of
/// [`BUFFER_ALIGN`], as every allocator's do.
#[derive(Clone)]
pub struct PinnedAllocator {
    ctx: Arc<CudaContext>,
}

impl fmt::Debug for PinnedAllocator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinnedAllocator")
            .field("device", &self.ctx.ordinal())
            .finish()
    }
}

impl PinnedAllocator {
    /// An allocator on `ctx`.
    pub(crate) fn new(ctx: Arc<CudaContext>) -> Self {
        Self { ctx }
    }

    /// `len` bytes of pinned memory, unset.
    #[allow(unsafe_code)]
    fn pinned(&self, len: usize) -> Result<PinnedHostSlice<u8>> {
        if len > isize::MAX as usize / 2 {
            return Err(Error::invalid_argument(format!(
                "a buffer of {len} bytes is too large"
            )));
        }
        // SAFETY: the memory comes unset; the caller zeroes it before anything reads it.
        let slice =
            unsafe { (self.ctx).alloc_pinned_with_flags::<u8>(len, sys::CU_MEMHOSTALLOC_PORTABLE) };
        slice.map_err(|e| hardware(&format!("{len} bytes of pinned memory"), e))
    }
}

/// A buffer of pinned memory, `len` bytes from `ptr`, inside the slice that owns them.
struct PinnedBuffer {
    /// Owns the memory; dropping it frees the memory.
    slice: PinnedHostSlice<u8>,
    ptr: *mut u8,
    len: usize,
}

// SAFETY: the memory is page-locked host memory owned by `slice`, which `cudarc` marks Send
// and Sync. `ptr` only points into it, and is reached through `&self` or `&mut self` alone,
// so Rust's borrows keep reads and writes apart as for any owned buffer.
#[allow(unsafe_code)]
unsafe impl Send for PinnedBuffer {}
// SAFETY: as for Send; a shared `PinnedBuffer` only ever hands out `&[u8]`.
#[allow(unsafe_code)]
unsafe impl Sync for PinnedBuffer {}

impl BufferStorage for PinnedBuffer {
    #[allow(unsafe_code)]
    fn bytes(&self) -> &[u8] {
        // SAFETY: `ptr` and `len` describe memory that `slice` keeps allocated while `self`
        // lives, zeroed when it was made, so every byte is initialised; `&self` rules out a
        // `&mut` to it for the slice's lifetime, and every copy that writes to it has
        // returned, done, before the caller had it back.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    #[allow(unsafe_code)]
    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as in `bytes`, and `&mut self` makes this the only reference.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for PinnedBuffer {
    /// The context is made current first, as for a device buffer: the memory may be let go
    /// on any thread.
    fn drop(&mut self) {
        let ctx = self.slice.context();
        ctx.record_err(ctx.bind_to_thread());
    }
}

impl Allocator for PinnedAllocator {
    #[allow(unsafe_code)]
    fn allocate(&self, len: usize) -> Result<Box<dyn BufferStorage>> {
        let mut slice = self.pinned(len.max(1))?;
        let mut base = slice
            .as_mut_ptr()
            .map_err(|e| hardware("pinned memory", e))?;
        let mut start = 0;
        if !(base as usize).is_multiple_of(BUFFER_ALIGN) {
            // The driver gives whole pages, so this is never expected; if it should, the
            // buffer starts inside a larger allocation.
            let padded = len.checked_add(BUFFER_ALIGN).ok_or_else(|| {
                Error::invalid_argument(format!("a buffer of {len} bytes is too large"))
            })?;
            slice = self.pinned(padded)?;
            base = slice
                .as_mut_ptr()
                .map_err(|e| hardware("pinned memory", e))?;
            start = (BUFFER_ALIGN - base as usize % BUFFER_ALIGN) % BUFFER_ALIGN;
        }
        // SAFETY: `base` points at `slice.len()` bytes that `slice` owns and nothing else uses
        // yet, and the buffer's `len` bytes from `start` are within them.
        let ptr = unsafe {
            std::ptr::write_bytes(base, 0, slice.len());
            base.add(start)
        };
        Ok(Box::new(PinnedBuffer { slice, ptr, len }))
    }
}
