//! The simulated camera (plan §4.3, ADR-0016): a [`Camera`](tetera_ext_api::hal::camera::Camera)
//! that draws the simulated specimen lying under the stage, through the objective in place,
//! in the instrument's light, onto a Bayer sensor with its noise, paced on the clock, with
//! faults on demand and its ground truth beside each frame.
//!
//! - [`camera`]: [`VirtualCamera`], its stream, its faults and its truth.
//! - [`provider`]: the device `sim-camera`, its settings and its panel.
//! - [`field`]: what reaches the sensor, the light through the specimen, focused or not,
//!   smeared as the stage moves; [`levels`], the heights a tilted slide is drawn at.
//! - [`optics`] and [`light`]: the objective's magnification, blur and depth of field, and
//!   the light's level, colour and evenness.
//! - [`sensor`]: the mosaic, the exposure, the noise, the well and the bits.
//! - [`render`]: a frame from what it sees to its raw counts, on the CPU, or by a
//!   [`Renderer`](render::Renderer) from [`gpu`], the GPU's, which P1.22 fills.
//!
//! ```
//! use std::sync::Arc;
//! use std::time::Duration;
//! use tetera_ext_api::hal::camera::Camera;
//! use tetera_ext_api::hal::fake::stage::{FakeStage, Pace};
//! use tetera_ext_api::prelude::*;
//! use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
//!
//! let clock: Arc<dyn Clock> = Arc::new(tetera_ext_api::core::SystemClock::new());
//! let stage = Arc::new(FakeStage::new(clock.clone(), Pace::Instant));
//! let settings = SimCameraSettings {
//!     width: 128,
//!     height: 96,
//!     ..SimCameraSettings::default()
//! };
//! let camera = VirtualCamera::new(clock, Rig::stage(stage), &settings).unwrap();
//! let frame = camera.snap(Duration::from_secs(10), &Cancel::new()).unwrap();
//! assert_eq!((frame.layout().width, frame.layout().height), (128, 96));
//! let truth = camera.truth().unwrap();
//! assert_eq!(truth.stage, StagePos::default());
//! ```

pub mod camera;
pub mod field;
pub mod gpu;
pub mod levels;
pub mod light;
pub mod optics;
pub mod provider;
pub mod render;
pub mod sensor;

pub use camera::{CameraFault, FieldTruth, Rig, Timing, VirtualCamera};
pub use provider::{KIND, SimCameraSettings, SimCameras};

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers what this crate provides, as the server installs it: as the extension
/// `tetera.sim-camera` (ADR-0015), the device `sim-camera`.
pub fn register(r: &mut Registrar) -> Result<()> {
    r.device(Arc::new(SimCameras::new()?))
}
