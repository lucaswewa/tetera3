//! P0.05's spike: Basler's pylon and Allied Vision's Vimba X, through their C APIs,
//! loaded at run time on Windows, and their simulated cameras measured, for the HAL's
//! review (P0.14) and for the drivers that port from it (P2.03 to P2.05).
//!
//! - [`pylon`] loads `PylonC_v10.dll` and drives pylon's camera emulator.
//! - [`vimba`] loads `VmbC.dll` and drives Vimba X's Camera Simulator TL.
//! - Both give a [`Camera`]: features by their GenICam names, as text, and frames.
//! - [`probe`] runs the measurements on either; [`measure`] tallies a grab.
//!
//! This is a spike, outside the workspace (`spikes/README.md`). Its code is ported from
//! microscope's `microscope-sdk` (`docs/notes/P0.05.md` names each file's source).

mod camera;
mod load;
pub mod measure;
pub mod probe;
pub mod pylon;
pub mod vimba;

pub use camera::{
    Camera, CameraInfo, Deliver, Feature, Grabbed, Grabbing, Kind, bits_per_pixel, row_bytes,
};
pub use load::{Place, SdkError, file_version};
