//! Acquisition: the frame bus, from the camera's sink, with lossless and latest-wins
//! subscribers; a preview session for each client, at its own size and rate, through a live
//! recipe; the capture buffer; and the frames workflows take, as a
//! [`FrameSource`].
//!
//! P1.00 made this skeleton, with [`Acquisition::start`], the assembly's entry point
//! (ADR-0015); P1.15 fills it.

use std::sync::Arc;
use tetera_core::{Clock, Result};
use tetera_hal::camera::Camera;
use tetera_pipeline::Engine;
use tetera_workflow_api::FrameSource;

/// The instrument's acquisition: one, started once, at start, and shared.
pub struct Acquisition {
    _private: (),
}

impl Acquisition {
    /// Acquisition on the instrument's `camera`, if it has one, its live recipes run by
    /// `engine`, its time from `clock`: the assembly's entry point (ADR-0015). Until P1.15
    /// fills it, nothing is acquired.
    pub fn start(
        camera: Option<Arc<dyn Camera>>,
        engine: Arc<Engine>,
        clock: Arc<dyn Clock>,
    ) -> Result<Acquisition> {
        let _ = (camera, engine, clock);
        Ok(Acquisition { _private: () })
    }

    /// The frames workflows take, for their instrument: none until P1.15 fills it.
    pub fn frames(&self) -> Option<Arc<dyn FrameSource>> {
        None
    }
}
