//! Acquisition (ADR-0023): the frame bus, from the camera's sink, with lossless and
//! latest-wins subscribers; a preview session for each client, at its own size and rate,
//! through a live recipe; the capture buffer; and the frames workflows take, as a
//! [`FrameSource`].
//!
//! The server starts one [`Acquisition`] at start (ADR-0015), on the instrument's camera,
//! and gives it the preview's recipe, P1.14's default, with
//! [`Acquisition::set_preview_recipe`]: this crate can't depend on the nodes that make it.
//! The camera streams into the [`FrameBus`] from then on, until the stream is turned off.
//!
//! - [`bus`]: the frame bus and its subscribers.
//! - [`preview`]: preview sessions, one for each client.
//! - [`protocol`]: the messages a preview's client and the server exchange, with no
//!   network, which P1.23 sends.
//! - [`capture`]: captures held in memory until they are saved, each told as it is taken.

pub mod bus;
pub mod capture;
pub mod preview;
pub mod protocol;

pub use bus::{FrameBus, Latest, Lossless};
pub use capture::{CaptureBuffer, Captured};
pub use preview::{
    Link, Preview, PreviewParams, PreviewRecipe, SESSION_VRAM, Session, SessionStats, Shape,
    StageTimes,
};

use bus::lock;
use preview::Recipes;
use std::fmt;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, ErrorKind, Frame, Result};
use tetera_hal::camera::Camera;
use tetera_pipeline::Engine;
use tetera_workflow_api::FrameSource;

/// The instrument's acquisition: one, started once, at start, and shared. Dropped, it
/// turns its camera's stream off.
pub struct Acquisition {
    camera: Option<Arc<dyn Camera>>,
    engine: Arc<Engine>,
    clock: Arc<dyn Clock>,
    bus: Arc<FrameBus>,
    recipes: Arc<Recipes>,
    captures: CaptureBuffer,
    /// Why the stream last failed to start, until it starts.
    stream_error: Mutex<Option<String>>,
}

impl fmt::Debug for Acquisition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Acquisition")
            .field("camera", &self.camera.is_some())
            .field("streaming", &self.is_streaming())
            .field("bus", &self.bus)
            .field("captures", &self.captures)
            .finish_non_exhaustive()
    }
}

impl Acquisition {
    /// Acquisition on the instrument's `camera`, if it has one, its live recipes run by
    /// `engine`, its time from `clock`: the assembly's entry point (ADR-0015). The camera
    /// streams into the frame bus from now on. A camera whose stream won't start doesn't
    /// stop the instrument starting: [`Acquisition::stream_error`] says why, and
    /// [`Acquisition::start_stream`] tries again.
    pub fn start(
        camera: Option<Arc<dyn Camera>>,
        engine: Arc<Engine>,
        clock: Arc<dyn Clock>,
    ) -> Result<Acquisition> {
        let acquisition = Acquisition {
            camera,
            engine,
            bus: FrameBus::new(clock.clone()),
            clock,
            recipes: Arc::default(),
            captures: CaptureBuffer::new(),
            stream_error: Mutex::new(None),
        };
        if acquisition.camera.is_some() {
            // Kept in `stream_error`, for whoever shows the instrument's state.
            let _ = acquisition.start_stream();
        }
        Ok(acquisition)
    }

    /// The frames workflows take, for their instrument: the frame bus, with a camera; none
    /// without one. The newest frame exposed since a time, or the first to come; a wait for
    /// one ends at its timeout while the stream is off.
    pub fn frames(&self) -> Option<Arc<dyn FrameSource>> {
        self.camera.as_ref()?;
        Some(self.bus.clone())
    }

    /// The frame bus: P1.23's streams and P1.24's captures subscribe to it.
    pub fn bus(&self) -> &Arc<FrameBus> {
        &self.bus
    }

    /// The camera, if the instrument has one.
    pub fn camera(&self) -> Option<&Arc<dyn Camera>> {
        self.camera.as_ref()
    }

    /// The clock it is timed on.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    fn the_camera(&self) -> Result<&Arc<dyn Camera>> {
        (self.camera.as_ref()).ok_or_else(|| Error::not_found("the instrument has no camera"))
    }

    /// Sets what makes the preview's recipe, for every session from its next frame: the
    /// server gives P1.14's default. Its contract is [`PreviewRecipe`]'s. Until one is set,
    /// a session's every frame fails, and says so.
    pub fn set_preview_recipe(&self, recipe: impl PreviewRecipe + 'static) {
        self.recipes.set(Arc::new(recipe));
    }

    /// Whether the preview's recipe has been set.
    pub fn has_preview_recipe(&self) -> bool {
        self.recipes.is_set()
    }

    /// A preview session for one client, making previews as `params` asks, each handed to
    /// `deliver` on the session's own thread: a client slow to take them holds up its own
    /// session alone. Stopped, or dropped, it ends.
    pub fn preview(
        &self,
        params: PreviewParams,
        deliver: impl FnMut(Preview) + Send + 'static,
    ) -> Result<Session> {
        Session::start(
            &self.bus,
            self.engine.clone(),
            self.recipes.clone(),
            params,
            deliver,
        )
    }

    /// Turns the camera's stream on, into the frame bus: nothing if it is on already. The
    /// acquisition owns the camera's stream: nothing else starts it.
    pub fn start_stream(&self) -> Result<()> {
        let camera = self.the_camera()?;
        let started = match camera.start(self.bus.clone()) {
            Err(e) if e.kind() == ErrorKind::Busy && camera.is_streaming() => Ok(()),
            started => started,
        };
        *lock(&self.stream_error) = started.as_ref().err().map(|e| e.to_string());
        started.map_err(|e| e.context("starting the camera's stream"))
    }

    /// Turns the camera's stream off: no frame reaches the bus once it returns, and the
    /// bus forgets its newest, so waits for a frame wait for the next stream's.
    pub fn stop_stream(&self) -> Result<()> {
        self.the_camera()?
            .stop()
            .map_err(|e| e.context("stopping the camera's stream"))?;
        self.bus.ended();
        Ok(())
    }

    /// Whether the camera streams.
    pub fn is_streaming(&self) -> bool {
        self.camera.as_ref().is_some_and(|c| c.is_streaming())
    }

    /// Why the stream last failed to start, if it hasn't started since.
    pub fn stream_error(&self) -> Option<String> {
        lock(&self.stream_error).clone()
    }

    /// OpenFlexure's `capture_to_memory`: a frame exposed from now on, copied into the
    /// capture buffer, which then holds at most `buffer_max` (at least 1), the oldest going
    /// to make room: its id. The first frame the stream exposes from now, if it is on; a
    /// snap, if it is off. [`Acquisition::subscribe_captures`]'s subscribers are told.
    pub fn capture_to_memory(
        &self,
        buffer_max: usize,
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<u64> {
        let camera = self.the_camera()?;
        let frame = if camera.is_streaming() {
            self.bus.first_after(self.clock.now(), timeout, cancel)
        } else {
            camera.snap(timeout, cancel)
        };
        let frame = frame.map_err(|e| e.context("capturing to memory"))?;
        self.captures.add(&frame, buffer_max)
    }

    /// OpenFlexure's `save_from_memory`: the capture `id`, or with none the latest, handed
    /// to `save` with its id, which writes it, outside the buffer's lock. It leaves the
    /// buffer once `save` succeeds: a save that fails loses nothing. The latest's save
    /// takes those before it too. [`ErrorKind::NotFound`](tetera_core::ErrorKind) if there
    /// is no such capture.
    pub fn save_from_memory<T>(
        &self,
        id: Option<u64>,
        save: impl FnOnce(u64, &Frame) -> Result<T>,
    ) -> Result<T> {
        self.captures.save(id, save)
    }

    /// The capture buffer.
    pub fn captures(&self) -> &CaptureBuffer {
        &self.captures
    }

    /// Each capture taken into memory from now on, by [`Acquisition::capture_to_memory`] or
    /// added to the buffer by any other, told once it is held, whoever asked for it: the
    /// `preview` Thing's `captured` event, which the app's live image flashes at, passes
    /// them on (P1.23). A capture that fails is told to no one.
    pub fn subscribe_captures(&self) -> Receiver<Captured> {
        self.captures.subscribe()
    }
}

impl Drop for Acquisition {
    fn drop(&mut self) {
        if self.is_streaming() {
            let _ = self.stop_stream();
        }
    }
}
