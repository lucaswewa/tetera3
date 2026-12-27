//! A camera's stream through VmbC (P0.05's spike, `vimba.rs`): frames announced, queued to
//! its capture engine, and handed by VmbC to [`frame_done`] on a thread of its own, which
//! lends each to the core and queues it again.
//!
//! **Stopping.** `AcquisitionStop`, then `VmbCaptureEnd`, which waits for a callback that runs
//! to return; then the queue is flushed and every frame revoked. Only then are the frames
//! and their buffers freed. Should VmbC refuse to end the capture or to revoke them, they are
//! left to it, never freed, as it may still write to them.

#![allow(unsafe_code)]

use crate::api::{
    COMPLETE, Frame, FrameCallback, Functions, HAS_FRAME_ID, HAS_IMAGE_DATA, HAS_TIMESTAMP, Handle,
    c, check,
};
use crate::device::CameraHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_core::{Error, Result};
use tetera_genicam::{Deliver, Delivery, Grabbed, Grabbing, pixels};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many frames grabs have left to VmbC, as it wouldn't let them go: for the tests.
#[cfg(test)]
pub(crate) static LEFT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What the frame callback shares with the grab: the core's deliverer, while the grab runs.
struct Shared {
    deliver: Mutex<Option<Deliver>>,
    /// Set as the grab stops: the callback delivers nothing more, and queues nothing back.
    stopping: AtomicBool,
    /// Set once a frame couldn't be queued again: the grab has failed, and said so.
    failed: AtomicBool,
    queue: unsafe extern "system" fn(Handle, *const Frame, Option<FrameCallback>) -> i32,
}

/// Starts a grab of `camera` into `buffers` frames, at least 2, of its payload's size, each
/// lent to `deliver` and queued again once it returns: frames announced, the capture engine
/// started, the frames queued, then `AcquisitionStart`.
pub(crate) fn start(
    camera: &Arc<CameraHandle>,
    buffers: usize,
    deliver: Deliver,
) -> Result<Box<dyn Grabbing>> {
    let (f, raw) = (camera.f(), camera.raw);
    let mut size = 0;
    // SAFETY: the camera is open; `size` is a u32 to write.
    let code = unsafe { (f.payload_size)(raw, &mut size) };
    check("VmbPayloadSizeGet", code)?;
    if size == 0 {
        return Err(Error::hardware("Vimba X gives a payload of no bytes"));
    }
    let shared = Box::new(Shared {
        deliver: Mutex::new(Some(deliver)),
        stopping: AtomicBool::new(false),
        failed: AtomicBool::new(false),
        queue: f.queue,
    });
    let mut grab = VimbaGrabbing {
        camera: Arc::clone(camera),
        frames: Vec::new(),
        shared: Box::into_raw(shared).cast_const(),
        capturing: false,
        finished: false,
    };
    grab.begin(f, raw, size, buffers.max(2))?;
    Ok(Box::new(grab))
}

/// A camera grabbing, until it is stopped or dropped.
///
/// Its frames, their buffers and what their callback shares are made by `Box::into_raw`, so
/// that VmbC, and the callback, may write to them through the pointers they are given: no
/// `Box` of ours is used meanwhile. They are freed by `Box::from_raw` once VmbC has let
/// them go.
struct VimbaGrabbing {
    camera: Arc<CameraHandle>,
    /// The frames announced, each with its buffer.
    frames: Vec<(*mut Frame, *mut [u8])>,
    /// What the frames' callback shares: each frame's context. Null once freed, or left to
    /// VmbC.
    shared: *const Shared,
    capturing: bool,
    finished: bool,
}

// SAFETY: the frames, their buffers and `Shared` are on the heap, the grab's alone but for
// VmbC and the callback, and `Shared` is Sync; VmbC's functions may be called from any
// thread.
unsafe impl Send for VimbaGrabbing {}

impl VimbaGrabbing {
    /// What the callback shares, until it is freed.
    fn shared(&self) -> Option<&Shared> {
        // SAFETY: null, or made by `Box::into_raw` and freed only as `finish` ends.
        unsafe { self.shared.as_ref() }
    }

    /// Announces `count` frames of `size` bytes, starts the capture engine, queues them, and
    /// starts the acquisition. What fails is undone by [`VimbaGrabbing::finish`], as the
    /// grab drops.
    fn begin(&mut self, f: &Functions, raw: Handle, size: u32, count: usize) -> Result<()> {
        for _ in 0..count {
            let buffer = Box::into_raw(vec![0u8; size as usize].into_boxed_slice());
            // SAFETY: a Frame is plain data, pointers and numbers; zero is a valid value of
            // each.
            let mut frame: Box<Frame> = Box::new(unsafe { std::mem::zeroed() });
            frame.buffer = buffer.cast();
            frame.buffer_size = size;
            frame.context[0] = self.shared.cast_mut().cast();
            let frame = Box::into_raw(frame);
            self.frames.push((frame, buffer));
            // SAFETY: the frame and its buffer stay where they are until the grab has
            // revoked every frame.
            let code = unsafe { (f.announce)(raw, frame, size_of::<Frame>() as u32) };
            check("VmbFrameAnnounce", code)?;
        }
        // SAFETY: the camera is open, with its frames announced.
        let code = unsafe { (f.capture_start)(raw) };
        check("VmbCaptureStart", code)?;
        self.capturing = true;
        for &(frame, _) in &self.frames {
            // SAFETY: the frame is announced, and not queued.
            let code = unsafe { (f.queue)(raw, frame, Some(frame_done)) };
            check("VmbCaptureFrameQueue", code)?;
        }
        let start = c("AcquisitionStart");
        // SAFETY: the camera is open, and `start` a C string.
        let code = unsafe { (f.command_run)(raw, start.as_ptr()) };
        check("VmbFeatureCommandRun", code)?;
        Ok(())
    }

    /// Stops the acquisition and the capture engine, waits for a callback that runs, and
    /// frees the frames once VmbC has let them go; the deliverer is dropped. The first of
    /// `AcquisitionStop`'s and `VmbCaptureEnd`'s failures, if they fail.
    fn finish(&mut self) -> Result<()> {
        if std::mem::replace(&mut self.finished, true) {
            return Ok(());
        }
        if let Some(shared) = self.shared() {
            shared.stopping.store(true, Ordering::Release);
        }
        let (f, raw) = (self.camera.f(), self.camera.raw);
        let stop = c("AcquisitionStop");
        // SAFETY: the camera is open, and `stop` a C string.
        let code = unsafe { (f.command_run)(raw, stop.as_ptr()) };
        let mut first = check("VmbFeatureCommandRun", code).map_err(Error::from);
        let mut free = true;
        if std::mem::take(&mut self.capturing) {
            // SAFETY: capturing; it waits for the last callback to return.
            let code = unsafe { (f.capture_end)(raw) };
            let ended = check("VmbCaptureEnd", code).map_err(Error::from);
            free &= ended.is_ok();
            first = first.and(ended);
        }
        // SAFETY: no callback runs now, or VmbC still holds the frames, and flushing hands
        // back every queued frame.
        let _ = unsafe { (f.flush)(raw) };
        // SAFETY: as above.
        let code = unsafe { (f.revoke_all)(raw) };
        free &= check("VmbFrameRevokeAll", code).is_ok();
        // The deliverer goes now, waiting for a delivery that runs.
        let deliver = self.shared().and_then(|s| lock(&s.deliver).take());
        drop(deliver);
        if free {
            self.free();
        } else {
            // VmbC may still write to them, and call back with them: they are its, now.
            #[cfg(test)]
            LEFT.fetch_add(self.frames.len(), Ordering::Relaxed);
            self.frames.clear();
            self.shared = std::ptr::null();
        }
        first
    }

    /// Frees the frames, their buffers and what the callback shares: VmbC has let them go.
    fn free(&mut self) {
        for (frame, buffer) in self.frames.drain(..) {
            // SAFETY: made by `Box::into_raw`, and let go by VmbC: revoked.
            drop(unsafe { Box::from_raw(frame) });
            // SAFETY: as above.
            drop(unsafe { Box::from_raw(buffer) });
        }
        let shared = std::mem::replace(&mut self.shared, std::ptr::null());
        if !shared.is_null() {
            // SAFETY: made by `Box::into_raw`; the capture has ended, so no callback runs,
            // nor will.
            drop(unsafe { Box::from_raw(shared.cast_mut()) });
        }
    }
}

impl Grabbing for VimbaGrabbing {
    fn stop(mut self: Box<Self>) -> Result<()> {
        self.finish()
    }
}

impl Drop for VimbaGrabbing {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// A filled frame, as the core takes it: its image, if it came whole and lies within its
/// buffer, and what VmbC says of it. VmbC's frames carry no padding: their rows follow one
/// another, as P0.05 found.
pub(crate) fn grabbed(frame: &Frame) -> Grabbed<'_> {
    let has = |flag| frame.receive_flags & flag != 0;
    let complete = frame.receive_status == COMPLETE;
    let start = if has(HAS_IMAGE_DATA) && !frame.image_data.is_null() {
        frame.image_data
    } else {
        frame.buffer.cast()
    };
    let size = pixels::row_bytes(frame.pixel_format, frame.width) * frame.height as usize;
    let offset = (start as usize).checked_sub(frame.buffer as usize);
    let fits = offset.is_some_and(|at| at.saturating_add(size) <= frame.buffer_size as usize);
    let data: &[u8] = if complete && fits && !frame.buffer.is_null() && size > 0 {
        // SAFETY: the image lies in the frame's buffer, of `buffer_size` bytes, which VmbC
        // filled, and is ours until it's queued again, after the frame's delivery.
        unsafe { std::slice::from_raw_parts(start, size) }
    } else {
        &[]
    };
    Grabbed {
        width: frame.width,
        height: frame.height,
        pixel_format: frame.pixel_format,
        padding: 0,
        frame_id: has(HAS_FRAME_ID).then_some(frame.frame_id),
        timestamp: if has(HAS_TIMESTAMP) {
            frame.timestamp
        } else {
            0
        },
        complete,
        data,
    }
}

/// Where VmbC hands each frame, on a thread of its own: it lends the frame to the core, then
/// queues it again. A frame that can't be queued again fails the grab, which says so once and
/// delivers nothing more.
unsafe extern "system" fn frame_done(camera: Handle, _stream: Handle, frame: *mut Frame) {
    if frame.is_null() {
        return;
    }
    // SAFETY: VmbC gives a frame of ours, announced and filled, for the callback's time.
    let frame = unsafe { &*frame };
    let context = frame.context[0].cast::<Shared>().cast_const();
    if context.is_null() {
        return;
    }
    // SAFETY: its context is the grab's `Shared`, which outlives every callback, as the grab
    // ends the capture, which waits for the last callback, before freeing it.
    let shared = unsafe { &*context };
    if shared.stopping.load(Ordering::Acquire) || shared.failed.load(Ordering::Acquire) {
        return;
    }
    {
        let mut deliver = lock(&shared.deliver);
        let Some(deliver) = deliver.as_mut() else {
            return;
        };
        deliver(Delivery::Frame(grabbed(frame)));
    }
    if shared.stopping.load(Ordering::Acquire) {
        return;
    }
    // SAFETY: the frame is ours again, announced and not queued; queueing it from its own
    // callback is allowed.
    let code = unsafe { (shared.queue)(camera, frame, Some(frame_done)) };
    if let Err(error) = check("VmbCaptureFrameQueue", code)
        && !shared.failed.swap(true, Ordering::AcqRel)
        && let Some(deliver) = lock(&shared.deliver).as_mut()
    {
        let why = Error::from(error).context("Vimba X's stream can't go on");
        deliver(Delivery::Failed(why));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{HAS_DIMENSION, INCOMPLETE};

    /// A frame of `buffer`, as VmbC fills one: Mono8 by default, 4 × 2.
    fn frame(buffer: &mut [u8]) -> Frame {
        // SAFETY: a Frame is plain data; zero is a valid value of each field.
        let mut frame: Frame = unsafe { std::mem::zeroed() };
        frame.buffer = buffer.as_mut_ptr().cast();
        frame.buffer_size = buffer.len() as u32;
        frame.image_data = buffer.as_mut_ptr();
        frame.receive_flags = HAS_DIMENSION | HAS_FRAME_ID | HAS_TIMESTAMP | HAS_IMAGE_DATA;
        frame.pixel_format = 0x0108_0001;
        frame.width = 4;
        frame.height = 2;
        frame.frame_id = 7;
        frame.timestamp = 80_685_500;
        frame
    }

    #[test]
    fn a_whole_frame_is_lent_with_its_number_and_stamp() {
        let mut buffer: Vec<u8> = (0..8).collect();
        let raw = frame(&mut buffer);
        let got = grabbed(&raw);
        assert!(got.complete);
        assert_eq!((got.width, got.height, got.padding), (4, 2, 0));
        assert_eq!((got.frame_id, got.timestamp), (Some(7), 80_685_500));
        assert_eq!(got.data, &(0..8).collect::<Vec<u8>>()[..]);
    }

    #[test]
    fn what_vmbc_doesnt_say_isnt_taken() {
        let mut buffer = vec![1u8; 8];
        let mut raw = frame(&mut buffer);
        raw.receive_flags = HAS_DIMENSION;
        let got = grabbed(&raw);
        assert_eq!((got.frame_id, got.timestamp), (None, 0));
        // Without the image's start, it starts at its buffer's.
        assert_eq!(got.data.len(), 8);
    }

    #[test]
    fn a_frame_incomplete_or_too_big_for_its_buffer_lends_no_bytes() {
        let mut buffer = vec![1u8; 8];
        let mut raw = frame(&mut buffer);
        raw.receive_status = INCOMPLETE;
        let got = grabbed(&raw);
        assert!(!got.complete && got.data.is_empty());
        raw.receive_status = COMPLETE;
        raw.height = 3;
        assert!(grabbed(&raw).data.is_empty(), "12 bytes don't fit in 8");
        raw.height = 1;
        raw.image_data = raw.image_data.wrapping_add(6);
        assert!(grabbed(&raw).data.is_empty(), "from 6, 4 bytes don't fit");
        raw.image_data = raw.image_data.wrapping_sub(2);
        assert_eq!(grabbed(&raw).data, [1, 1, 1, 1]);
        // A packed format's row is its bits': Mono12p, 4 × 12 bits, 6 bytes.
        raw.image_data = raw.buffer.cast();
        raw.pixel_format = 0x010C_0047;
        assert_eq!(grabbed(&raw).data.len(), 6);
    }
}
