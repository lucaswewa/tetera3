//! GenICam cameras, L2 (plan §4.3, P2.03, ADR-0025): one camera driver for every camera
//! whose vendor's SDK speaks GenICam, written once over a trait each SDK implements, so that
//! `tetera-pylon` and `tetera-vimba` write only their SDK's calls.
//!
//! - [`GenicamSdk`] and [`GenicamDevice`] are the calls a vendor's C API gives: its cameras
//!   listed, one opened, its features read and written by their GenICam names, and a stream
//!   into buffers the driver owns.
//! - [`GenicamCamera`] is the HAL's [`Camera`](tetera_hal::Camera) over any of them:
//!   GenICam's standard features mapped to the HAL, packed formats unpacked, BGR given as
//!   RGB, frames stamped from the camera's ticks where it has them, a camera opened once in
//!   this process, and a keeper that watches the stream and opens the camera again once it
//!   answers.
//! - [`Search`] finds an SDK's library, in P0.05's order, for its crate to load.
//! - [`kept`] names what a camera keeps through its power, which Tetera never sets or runs
//!   (ADR-0038): the core offers none of it to set, and each SDK's device refuses it.
//! - [`fake::FakeSdk`] is an SDK with a camera that isn't there, every fault on demand, on
//!   any clock.
//!
//! The core holds no unsafe code: a vendor's crate loads its library and calls it.

mod camera;
pub mod fake;
pub mod kept;
mod load;
mod map;
pub mod pixels;
mod sdk;

pub use camera::{GenicamCamera, Settings};
pub use load::{
    Loaded, PYLON_LIBRARY, PYLON_VARIABLE, Place, SdkError, Search, VIMBA_LIBRARY, VIMBA_VARIABLE,
    env, folder, one_at_a_time,
};
pub use sdk::{
    CameraInfo, Deliver, Delivery, FeatureInfo, FeatureType, FeatureValue, GenicamDevice,
    GenicamSdk, Grabbed, Grabbing, Lost,
};
