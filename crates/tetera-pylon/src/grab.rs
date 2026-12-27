//! A camera's stream through pylon's stream grabber: buffers of the driver's own registered
//! and queued, `AcquisitionStart` run, and each frame lent to the core for its call on a
//! thread of the grab's own, then queued again, until the grab is stopped.
//!
//! Every frame is delivered, whole or not, with its block ID, its status, its padding and
//! its timestamp, as the grab result says. A call to pylon that fails is the grab's failure,
//! said once, and nothing more is delivered.

#![allow(unsafe_code)]

use crate::device::Device;
use crate::pylon::{GrabResult, Handle};
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use tetera_ext_api::core::{Error, Result};
use tetera_genicam::{Deliver, Delivery, Grabbed, Grabbing, SdkError};

/// How long the grab waits for a frame before it looks for a stop.
const WAIT_MS: u32 = 200;
/// `EPylonGrabStatus`'s `Grabbed`.
const GRABBED: i32 = 2;
/// A grab result's block ID when the camera gives none.
const NO_BLOCK_ID: u64 = u64::MAX;

/// The camera's number for a frame, as a grab result's block ID gives it.
fn frame_id(block_id: u64) -> Option<u64> {
    (block_id != NO_BLOCK_ID).then_some(block_id)
}

/// How many of a buffer's `len` bytes a frame fills, as its grab result's payload says.
fn filled(payload: u64, len: usize) -> usize {
    usize::try_from(payload).map_or(len, |payload| payload.min(len))
}

/// Starts grabbing from `device` into `buffers` buffers, each frame lent to `deliver`.
pub(crate) fn start(
    device: &Arc<Device>,
    buffers: usize,
    deliver: Deliver,
) -> Result<Box<dyn Grabbing>> {
    let grab = Grab::prepare(device, buffers.max(1))?;
    let stop = Arc::new(AtomicBool::new(false));
    let thread = std::thread::Builder::new()
        .name("pylon grab".to_owned())
        .spawn({
            let stop = Arc::clone(&stop);
            move || grab.run(&stop, deliver)
        })
        .map_err(|e| Error::internal(format!("pylon's grab thread didn't start: {e}")))?;
    Ok(Box::new(PylonGrabbing {
        stop,
        thread: Some(thread),
    }))
}

/// A camera grabbing, until it's stopped or dropped.
struct PylonGrabbing {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl PylonGrabbing {
    /// Stops the grab, and waits for its thread, which stops the camera and gives the
    /// buffers back as it ends.
    fn finish(&mut self) -> Result<()> {
        self.stop.store(true, Ordering::Release);
        match self.thread.take().map(JoinHandle::join) {
            Some(Err(_)) => Err(Error::internal("pylon's grab thread panicked")),
            _ => Ok(()),
        }
    }
}

impl Grabbing for PylonGrabbing {
    fn stop(mut self: Box<Self>) -> Result<()> {
        self.finish()
    }
}

impl Drop for PylonGrabbing {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// A stream grabber, ready to grab into its buffers.
struct Grab {
    device: Arc<Device>,
    grabber: Handle,
    wait: Handle,
    buffers: Vec<(Vec<u8>, Handle)>,
    /// Whether `AcquisitionStart` ran, so that its drop runs `AcquisitionStop`.
    acquiring: bool,
}

// SAFETY: the grabber, its wait object and its buffers are used only by the grab's thread,
// once it's moved there.
unsafe impl Send for Grab {}

impl Grab {
    fn prepare(device: &Arc<Device>, count: usize) -> Result<Grab, SdkError> {
        let (pylon, f, handle) = (device.pylon(), device.f(), device.handle());
        let (mut grabber, mut wait, mut size) = (std::ptr::null_mut(), std::ptr::null_mut(), 0);
        // SAFETY: the device is open; channel 0 is its first stream.
        let code = unsafe { (f.grabber)(handle, 0, &mut grabber) };
        pylon.check("PylonDeviceGetStreamGrabber", code)?;
        // SAFETY: `grabber` is the device's, not yet open.
        let code = unsafe { (f.grabber_open)(grabber) };
        pylon.check("PylonStreamGrabberOpen", code)?;
        // From here, the grab's drop closes the grabber, whatever fails.
        let mut grab = Grab {
            device: Arc::clone(device),
            grabber,
            wait: std::ptr::null_mut(),
            buffers: Vec::new(),
            acquiring: false,
        };
        // SAFETY: the grabber is open; `wait` is a handle to write.
        let code = unsafe { (f.wait_object)(grabber, &mut wait) };
        pylon.check("PylonStreamGrabberGetWaitObject", code)?;
        grab.wait = wait;
        // SAFETY: as above; `size` is a size_t to write.
        let code = unsafe { (f.payload_size)(handle, grabber, &mut size) };
        pylon.check("PylonStreamGrabberGetPayloadSize", code)?;
        // SAFETY: the grabber is open, and not yet prepared.
        let code = unsafe { (f.max_buffers)(grabber, count) };
        pylon.check("PylonStreamGrabberSetMaxNumBuffer", code)?;
        // SAFETY: as above.
        let code = unsafe { (f.max_buffer_size)(grabber, size) };
        pylon.check("PylonStreamGrabberSetMaxBufferSize", code)?;
        // SAFETY: as above.
        let code = unsafe { (f.prepare)(grabber) };
        pylon.check("PylonStreamGrabberPrepareGrab", code)?;
        for index in 0..count {
            let mut buffer = vec![0u8; size];
            let mut registered = std::ptr::null_mut();
            // SAFETY: the buffer lives, unmoved, in `buffers` until it's deregistered; its
            // length is `size`.
            let code =
                unsafe { (f.register)(grabber, buffer.as_mut_ptr().cast(), size, &mut registered) };
            pylon.check("PylonStreamGrabberRegisterBuffer", code)?;
            grab.buffers.push((buffer, registered));
            // SAFETY: it's registered; the context is the buffer's index.
            let code = unsafe { (f.queue)(grabber, registered, index as *const c_void) };
            pylon.check("PylonStreamGrabberQueueBuffer", code)?;
        }
        // SAFETY: the grabber is prepared, with its buffers queued.
        let code = unsafe { (f.start_streaming)(grabber) };
        pylon.check("PylonStreamGrabberStartStreamingIfMandatory", code)?;
        grab.acquiring = true;
        device.execute("AcquisitionStart")?;
        Ok(grab)
    }

    /// Delivers each frame until `stop`; or, if a call to pylon fails, says so once and
    /// delivers nothing more. The grab is dropped as it returns, stopping the camera.
    fn run(self, stop: &AtomicBool, mut deliver: Deliver) {
        while !stop.load(Ordering::Acquire) {
            if let Err(error) = self.next(&mut deliver) {
                deliver(Delivery::Failed(error.into()));
                return;
            }
        }
    }

    /// Waits a while for a frame, and delivers it if one comes.
    fn next(&self, deliver: &mut Deliver) -> Result<(), SdkError> {
        let (pylon, f) = (self.device.pylon(), self.device.f());
        let mut ready = false;
        // SAFETY: `wait` is the grabber's wait object; `ready` a _Bool to write.
        let code = unsafe { (f.wait)(self.wait, WAIT_MS, &mut ready) };
        pylon.check("PylonWaitObjectWait", code)?;
        if !ready {
            return Ok(());
        }
        // SAFETY: a GrabResult is plain data, of integers and pointers; zero is a value.
        let mut result: GrabResult = unsafe { std::mem::zeroed() };
        // SAFETY: the grabber is grabbing; `result` and `ready` are to write.
        let code = unsafe { (f.retrieve)(self.grabber, &mut result, &mut ready) };
        pylon.check("PylonStreamGrabberRetrieveResult", code)?;
        if !ready {
            return Ok(());
        }
        let index = result.context as usize;
        let Some((buffer, _)) = self.buffers.get(index) else {
            return Err(SdkError::Failed {
                sdk: crate::pylon::SDK,
                function: "PylonStreamGrabberRetrieveResult",
                code: 0,
                detail: format!("it gave back a buffer it wasn't given, {index}"),
            });
        };
        let complete = result.status == GRABBED;
        let data: &[u8] = if complete && result.data == buffer.as_ptr().cast() {
            let len = filled(result.payload_size, buffer.len());
            // SAFETY: pylon filled the result's buffer, the one of ours its context names,
            // with `payload_size` bytes, of which `len` are within it, and it isn't queued
            // again until `deliver` is done with the frame.
            unsafe { std::slice::from_raw_parts(result.data.cast::<u8>(), len) }
        } else {
            &[]
        };
        deliver(Delivery::Frame(Grabbed {
            width: u32::try_from(result.size_x).unwrap_or(0),
            height: u32::try_from(result.size_y).unwrap_or(0),
            pixel_format: result.pixel_type,
            padding: usize::try_from(result.padding_x).unwrap_or(0),
            frame_id: frame_id(result.block_id),
            timestamp: result.time_stamp,
            complete,
            data,
        }));
        // SAFETY: the result's buffer is one of ours, and the frame lent from it is done.
        let code = unsafe { (f.queue)(self.grabber, result.buffer, result.context) };
        pylon.check("PylonStreamGrabberQueueBuffer", code)
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        let f = self.device.f();
        if self.acquiring {
            let _ = self.device.execute("AcquisitionStop");
        }
        // SAFETY: the grabber is open; cancelling gives back every buffer queued.
        let _ = unsafe { (f.cancel)(self.grabber) };
        loop {
            let mut ready = false;
            // SAFETY: a GrabResult is plain data, of integers and pointers; zero is a value.
            let mut result: GrabResult = unsafe { std::mem::zeroed() };
            // SAFETY: as in `next`, emptying the grabber's results.
            let code = unsafe { (f.retrieve)(self.grabber, &mut result, &mut ready) };
            if code != 0 || !ready {
                break;
            }
        }
        // SAFETY: the grabber is cancelled and empty.
        let _ = unsafe { (f.stop_streaming)(self.grabber) };
        // SAFETY: as above.
        let _ = unsafe { (f.finish)(self.grabber) };
        for (_, registered) in &self.buffers {
            // SAFETY: each buffer was registered once, and is no longer queued.
            let _ = unsafe { (f.deregister)(self.grabber, *registered) };
        }
        // SAFETY: the grabber is finished, its buffers deregistered.
        let _ = unsafe { (f.grabber_close)(self.grabber) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_id_counts_frames_unless_the_camera_gives_none() {
        assert_eq!(frame_id(0), Some(0));
        assert_eq!(frame_id(41), Some(41));
        assert_eq!(frame_id(u64::MAX), None);
    }

    #[test]
    fn a_frame_fills_what_its_payload_says_within_its_buffer() {
        assert_eq!(filled(1_064_960, 1_064_960), 1_064_960);
        assert_eq!(filled(100, 1_000), 100);
        assert_eq!(filled(u64::MAX, 1_000), 1_000, "never past the buffer");
    }
}
