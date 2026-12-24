//! The ground truth, to measure against: where the simulated stage truly is, beside where it
//! says it is, and what a frame of the simulated camera truly sees.
//!
//! **Both are in the stage's own coordinates,** the simulated stage's, as the camera images
//! where that stage reports it is. The instrument's stage, as the `stage` Thing and the
//! workflows see it, may be framed: its origin moved, or an axis turned the other way. This
//! crate's layer can't reach the frame (`tetera-api-devices`), so the truth isn't put in it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::{PointUm, StagePos, Timestamp};
use tetera_sim_camera::FieldTruth;
use tetera_sim_camera::optics::Optics;
use tetera_sim_sample::Nucleus;
use tetera_sim_stage::StageTruth;

use crate::faults::{AlarmInfo, Controller};

/// Where the simulated stage truly is, beside where it says it is, at one moment: in its own
/// coordinates, µm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StageTruthInfo {
    /// When, by the stage's clock.
    pub at: Timestamp,
    /// Where it says it is, as its reading does: its motors' position, on whole steps, µm.
    #[schemars(extend("unit" = "µm"))]
    pub reported: StagePos,
    /// Where its carriage, and the slide on it, truly is: its motors' position through each
    /// axis's play, µm.
    #[schemars(extend("unit" = "µm"))]
    pub position: StagePos,
    /// What its controller is doing.
    pub state: Controller,
    /// Why it is in alarm, if it is.
    pub alarm: Option<AlarmInfo>,
    /// Whether it answers.
    pub connected: bool,
}

impl From<StageTruth> for StageTruthInfo {
    fn from(truth: StageTruth) -> Self {
        Self {
            at: truth.at,
            reported: truth.reported,
            position: truth.position,
            state: truth.state.into(),
            alarm: truth.alarm.map(AlarmInfo::from),
            connected: truth.connected,
        }
    }
}

/// The frame on the slide, as the specimen draws it: in the stage's own coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ViewInfo {
    /// Its first pixel's corner on the slide, µm.
    #[schemars(extend("unit" = "µm"))]
    pub origin: PointUm,
    /// Its width, pixels.
    pub width: u32,
    /// Its height, pixels.
    pub height: u32,
    /// The side of its pixels on the slide, µm.
    #[schemars(extend("unit" = "µm"))]
    pub pixel: f64,
}

/// The objective that shapes the field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ObjectiveInfo {
    /// Its magnification, with the tube lens it was made for.
    pub magnification: f64,
    /// Its numerical aperture.
    pub numerical_aperture: f64,
    /// The refractive index between it and the specimen: 1 for air, about 1.52 for oil.
    pub immersion_index: f64,
}

impl From<Optics> for ObjectiveInfo {
    fn from(optics: Optics) -> Self {
        Self {
            magnification: optics.magnification,
            numerical_aperture: optics.numerical_aperture,
            immersion_index: optics.immersion_index,
        }
    }
}

/// A nucleus, or a blob standing for one, as the specimen drew it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NucleusInfo {
    /// Its centre on the slide, µm.
    #[schemars(extend("unit" = "µm"))]
    pub centre: PointUm,
    /// Its centre's depth above the section's lower face, µm.
    #[schemars(extend("unit" = "µm"))]
    pub depth: f32,
    /// Its semi-axes, µm: along its orientation, across it, and in depth.
    #[schemars(extend("unit" = "µm"))]
    pub axes: [f32; 3],
    /// Its orientation, radians, from the slide's x toward its y.
    #[schemars(extend("unit" = "rad"))]
    pub angle: f32,
}

impl From<&Nucleus> for NucleusInfo {
    fn from(nucleus: &Nucleus) -> Self {
        Self {
            centre: nucleus.centre,
            depth: nucleus.depth,
            axes: nucleus.axes,
            angle: nucleus.angle,
        }
    }
}

/// What a frame of the simulated camera would truly see now, as it is set, where the stage
/// is: in the stage's own coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraTruthInfo {
    /// Where the stage is, as the camera reads it: the frame's middle looks at its x and y,
    /// µm.
    #[schemars(extend("unit" = "µm"))]
    pub stage: StagePos,
    /// The frame on the slide.
    pub view: ViewInfo,
    /// The objective in place: none while there is none, or the turret turns.
    pub objective: Option<ObjectiveInfo>,
    /// The focal plane's height above the slide's plane at the specimen's pivot, µm.
    #[schemars(extend("unit" = "µm"))]
    pub focal_plane: f64,
    /// The stage's z that puts the specimen in focus at the frame's middle, halfway through
    /// its thickness there, µm.
    #[schemars(extend("unit" = "µm"))]
    pub in_focus_z: f64,
    /// The nuclei the frame holds, every one in view, or what stands for them: a section's
    /// nuclei, or the blobs; none of a picture, of glass, or of a slide off the stage.
    pub nuclei: Vec<NucleusInfo>,
}

impl From<FieldTruth> for CameraTruthInfo {
    fn from(truth: FieldTruth) -> Self {
        Self {
            stage: truth.stage,
            view: ViewInfo {
                origin: truth.view.origin,
                width: truth.view.width,
                height: truth.view.height,
                pixel: truth.view.pixel,
            },
            objective: truth.optics.map(ObjectiveInfo::from),
            focal_plane: truth.focal_plane,
            in_focus_z: truth.in_focus_z,
            nuclei: truth.nuclei.iter().map(NucleusInfo::from).collect(),
        }
    }
}
