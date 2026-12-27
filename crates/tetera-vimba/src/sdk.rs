//! [`Vimba`]: Vimba X as the core's [`GenicamSdk`], over a session this process started.

use crate::device::VimbaDevice;
use crate::vimba::Session;
use std::sync::Arc;
use tetera_core::Result;
use tetera_genicam::{CameraInfo, GenicamDevice, GenicamSdk, Lost};

/// Vimba X's cameras, through a [`Session`]: the SDK
/// [`GenicamCamera`](tetera_genicam::GenicamCamera) drives.
#[derive(Debug, Clone)]
pub struct Vimba {
    session: Arc<Session>,
}

impl Vimba {
    /// The cameras `session` finds.
    pub fn new(session: Arc<Session>) -> Self {
        Self { session }
    }

    /// The session it lists and opens cameras through.
    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }
}

impl GenicamSdk for Vimba {
    fn name(&self) -> &str {
        crate::load::SDK
    }

    fn cameras(&self) -> Result<Vec<CameraInfo>> {
        self.session.cameras()
    }

    fn open(&self, camera: &CameraInfo, lost: Lost) -> Result<Box<dyn GenicamDevice>> {
        Ok(Box::new(VimbaDevice::open(&self.session, camera, lost)?))
    }
}
