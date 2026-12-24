//! The simulation Thing, `simulation`: what the simulated camera shows, and how the
//! simulated stage and camera fail, changed as the instrument runs, and the ground truth to
//! measure against (P1.25).
//!
//! It is served only if the host's stage or camera is the simulator's ([`things`]), and
//! reaches each device that is, through its `as_any`: the stage through the frame the server
//! puts over it.
//!
//! - **The slide** ([`slide`]): `sample_type`, blobs, tissue, a picture or clear glass, each
//!   kind with its own settings (the blobs' `blob_density`, `colour` and `repeating`; the
//!   tissue's `tissue_nuclei`, `tissue_haematoxylin` and `tissue_eosin`; the picture's
//!   `sample_image_scale` and `sample_image_layout`); `sample_loaded`, with `remove_sample`
//!   and `load_sample`. They show from the camera's next frame.
//! - **A picture is uploaded** to `PUT /api/v1/simulation/sample_image` ([`upload`]), and the
//!   read-only `sample_image` shows it.
//! - **The camera's noise,** `noise_level`.
//! - **Faults on demand** ([`faults`]): `inject` shows each of the stage's and the camera's;
//!   `clear` reconnects what has gone and resumes a stalled camera; `faults` shows them.
//! - **The ground truth** ([`truth`]): `stage_truth`, where the stage truly is beside where
//!   it says it is, and `camera_truth`, what a frame truly sees: the view, the focal plane,
//!   the z in focus, and the nuclei in view. Both are in the simulated stage's own
//!   coordinates.
//! - **Its panel,** `settings_ui`, for the Settings tab (P1.28).
//!
//! Nothing here takes the instrument lock, so a fault or a new specimen comes beside
//! whatever runs; and nothing is kept: the simulated devices' own settings say how they
//! start. Ported from microscope's simulated camera's sample controls and Tetera's
//! simulation Thing (the notes, `docs/notes/P1.25.md`).

pub mod faults;
mod panel;
pub mod slide;
mod thing;
pub mod truth;
pub mod upload;

pub use faults::{AlarmInfo, CameraFaults, Controller, Fault, Faults, Inject, StageFaults};
pub use slide::{PictureInfo, SampleType};
pub use thing::Simulated;
pub use truth::{CameraTruthInfo, NucleusInfo, ObjectiveInfo, StageTruthInfo, ViewInfo};

use tetera_api_core::{Host, ThingSet, names};

/// The Things this crate serves for `host`: [`names::SIMULATION`], if the host's stage or
/// camera is the simulator's, and none otherwise.
pub fn things(host: &Host) -> ThingSet {
    match thing::Simulation::of(host) {
        Ok(Some(simulation)) => ThingSet::new().thing(names::SIMULATION, simulation),
        Ok(None) => {
            tracing::debug!("neither the stage nor the camera is the simulator's: no simulation");
            ThingSet::new()
        }
        Err(e) => {
            tracing::error!("the simulation isn't served: {e}");
            ThingSet::new()
        }
    }
}
