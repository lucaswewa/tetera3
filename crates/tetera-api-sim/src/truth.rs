//! The ground truth, to measure against: where the simulated stage truly is, beside where it
//! says it is; what a frame of the simulated camera truly sees; and each condition's truth,
//! what calibration is to find (P3.08).
//!
//! **All are in the stage's own coordinates,** the simulated stage's, as its motors count
//! them; the camera images where its carriage truly is. The instrument's stage, as the
//! `stage` Thing and the workflows see it, may be framed: its origin moved, or an axis turned
//! the other way. This crate's layer can't reach the frame (`tetera-api-devices`), so the
//! truth isn't put in it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::{PointUm, Result, StagePos, Timestamp};
use tetera_ext_api::hal::span::Span;
use tetera_ext_api::hal::stage::Axis;
use tetera_sim_camera::optics::Optics;
use tetera_sim_camera::{FieldTruth, VirtualCamera};
use tetera_sim_sample::targets::{
    self, CHART, CHART_COLUMNS, CHART_ROWS, MICROMETER_HALF, MICROMETER_LINE, MICROMETER_PITCH,
    PATCH,
};
use tetera_sim_sample::{Area, Nucleus, Surface, TargetKind};
use tetera_sim_stage::{StageTruth, VirtualStage};

use crate::faults::{AlarmInfo, Controller};
use crate::slide::{SampleType, Slide};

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
    /// axis's play and its conditions, µm.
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
/// truly is: in the stage's own coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraTruthInfo {
    /// Where the stage is, as the camera finds it: the frame's middle looks at its x and y,
    /// µm. A simulated stage's is where its carriage truly is.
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

/// Each condition's truth, what calibration is to find (P3.08), from the simulator's own
/// settings: each off unless a configuration turns it on through the devices' settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Truths {
    /// The camera's: null if the camera isn't the simulator's.
    pub camera: Option<CameraConditionsInfo>,
    /// The stage's, each axis's, x, y and z: null if the stage isn't the simulator's.
    pub stage: Option<Vec<AxisConditionsInfo>>,
    /// The slide's surface, as the specimen on it lies: its tilt, µm a mm about its pivot,
    /// and its bow. Null if the camera isn't the simulator's.
    pub surface: Option<Surface>,
    /// The calibration target on the slide, if one lies there, on the stage or off it.
    pub target: Option<TargetInfo>,
    /// How far the stage moves, as its motors count, µm, for the image to move a pixel of the
    /// camera's frame: its first column for a pixel along the image's rows, to the right, its
    /// second for one down its columns. A move `d` of the image's pixels is a move of the
    /// stage of this matrix times `d`: the mount's turn and mirror, the true pixel, and the
    /// axes that run the other way, together. Null if the camera isn't the simulator's.
    pub image_to_stage: Option<[[f64; 2]; 2]>,
}

/// The simulated camera's conditions, and the light's and the vignetting's, which P1.13 drew
/// already.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraConditionsInfo {
    /// Its turn on its mount against the stage, degrees: a pixel's offset (u, v) from the
    /// sensor's middle looks at R(θ)·(u, v) on the slide, x to the right and y down.
    #[schemars(extend("unit" = "°"))]
    pub mount_rotation_deg: f64,
    /// Whether its image is mirrored on its mount, before the turn: its columns run the other
    /// way.
    pub mount_flipped: bool,
    /// Every objective's true magnification, as a share of its nominal.
    pub magnification_factor: f64,
    /// The true magnification of the objective in place: null while none is, or the turret
    /// turns.
    pub magnification: Option<f64>,
    /// A frame pixel's true side on the slide, at the frame's binning, µm.
    #[schemars(extend("unit" = "µm"))]
    pub pixel: f64,
    /// How much darker the field's corners are than its middle: k in 1 − k(u² + v²)/2, u and
    /// v from −1 to 1 across the sensor.
    pub vignetting: f32,
    /// How uneven its own light is: e in 1 + e(0.6u − 0.3v + 0.1uv), u and v as for the
    /// vignetting.
    pub light_unevenness: f32,
    /// Its sensor's fixed pattern.
    pub fixed_pattern: FixedPatternInfo,
    /// Each colour of the mosaic's row, red, green and blue: the light's red, green and blue
    /// it sees.
    pub crosstalk: [[f32; 3]; 3],
    /// The dust on the optics, fixed on the sensor.
    pub optics_dust: Vec<SpeckInfo>,
    /// How much dust is on the slide, specks a mm², moving with it.
    #[schemars(extend("unit" = "1/mm²"))]
    pub slide_dust_per_mm2: f64,
    /// The specks of the slide's dust about the frame now: those whose middles lie within
    /// the box it covers.
    pub slide_dust: Vec<SlideSpeckInfo>,
    /// How fast the focus drifts, µm a minute: the stage's z in focus rises by it.
    #[schemars(extend("unit" = "µm/min"))]
    pub focus_drift_um_min: f64,
    /// How far it has drifted since the camera was made, µm.
    #[schemars(extend("unit" = "µm"))]
    pub focus_drift: f64,
}

/// A sensor's fixed pattern: each site's offset and response, and its hot sites.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FixedPatternInfo {
    /// Its sites' offsets, a Gaussian's σ, electrons.
    pub offset_e: f32,
    /// Its sites' responses, a Gaussian's σ about 1.
    pub response: f32,
    /// The share of its sites that are hot.
    pub hot_fraction: f32,
    /// A hot site's dark current, electrons a second.
    pub hot_dark_current_e_s: f32,
}

/// A speck of dust on the optics, on the sensor's sites, x across and y down.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeckInfo {
    /// Its middle, sites.
    pub centre: [f32; 2],
    /// Its radius, its shadow's σ, sites.
    pub radius: f32,
    /// How much of the light it stops at its middle, 0 to 1.
    pub depth: f32,
}

/// A speck of dust on the slide.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlideSpeckInfo {
    /// Its middle on the slide, µm.
    #[schemars(extend("unit" = "µm"))]
    pub centre: PointUm,
    /// Its radius, its shadow's σ, µm.
    #[schemars(extend("unit" = "µm"))]
    pub radius: f32,
    /// How much of the light it stops at its middle, 0 to 1.
    pub depth: f32,
}

/// One axis of the simulated stage's conditions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AxisConditionsInfo {
    /// Which: `x`, `y` or `z`.
    pub axis: Axis,
    /// Its end of travel, µm as its motors count, if it has one: its carriage stops there,
    /// with no alarm, while its motors count on.
    pub end: Option<Span>,
    /// Whether its carriage is held at its end now.
    pub at_end: bool,
    /// Whether it runs the other way: its carriage moves against its motors' count, about
    /// its home.
    pub reversed: bool,
    /// How fast it creeps, µm a minute as its motors count.
    #[schemars(extend("unit" = "µm/min"))]
    pub creep_um_min: f64,
    /// The play in its drive, µm.
    #[schemars(extend("unit" = "µm"))]
    pub play_um: f64,
}

/// A calibration target on the slide: where its lines or its patches are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TargetInfo {
    /// Which: `micrometer` or `colour_chart`.
    pub kind: SampleType,
    /// Its centre on the slide, µm: a crossing of the micrometer's lines, or the chart's
    /// middle.
    #[schemars(extend("unit" = "µm"))]
    pub centre: PointUm,
    /// The micrometer's lines: null for the chart.
    pub lines: Option<LinesInfo>,
    /// The chart's patches, row by row from its top left: none for the micrometer.
    pub patches: Vec<PatchInfo>,
}

/// A stage micrometer's lines, across and down: one through its centre each way, and one
/// every pitch from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LinesInfo {
    /// How far apart they are, µm.
    #[schemars(extend("unit" = "µm"))]
    pub pitch: f64,
    /// How wide each is, µm.
    #[schemars(extend("unit" = "µm"))]
    pub width: f32,
    /// How far they reach either way of its centre, µm.
    #[schemars(extend("unit" = "µm"))]
    pub reach: f64,
}

/// One of a colour chart's patches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PatchInfo {
    /// Its column, from 0 on the left.
    pub column: u32,
    /// Its row, from 0 at the top.
    pub row: u32,
    /// Its middle on the slide, µm.
    #[schemars(extend("unit" = "µm"))]
    pub centre: PointUm,
    /// Its side, µm: a square.
    #[schemars(extend("unit" = "µm"))]
    pub side: f32,
    /// The light it lets through, red, green and blue, from 0 to 1.
    pub transmittance: [f32; 3],
}

impl Truths {
    /// The truths of `camera` and `stage`, where they are the simulator's, and of `slide`,
    /// the camera's.
    pub(crate) fn of(
        camera: Option<&VirtualCamera>,
        stage: Option<&VirtualStage>,
        slide: &Slide,
    ) -> Result<Self> {
        let stage_truth = stage.map(VirtualStage::truth);
        let axes = stage.zip(stage_truth).map(|(stage, truth)| {
            let config = stage.config();
            (Axis::ALL.iter().zip(&config.axes).zip(truth.at_end))
                .map(|((&axis, a), at_end)| AxisConditionsInfo {
                    axis,
                    end: a.end,
                    at_end,
                    reversed: a.reversed,
                    creep_um_min: a.creep_um_min,
                    play_um: a.play_um,
                })
                .collect::<Vec<_>>()
        });
        let (camera_conditions, image_to_stage) = match camera {
            Some(camera) => {
                let (conditions, pixel) = camera_conditions(camera)?;
                // The stage's axes that run the other way, x and y.
                let along = |k: usize| match &axes {
                    Some(axes) if axes[k].reversed => -1.0,
                    _ => 1.0,
                };
                let m = camera.conditions().mount.matrix();
                let matrix = [0, 1].map(|r| [0, 1].map(|c| -pixel * along(r) * m[r][c]));
                (Some(conditions), Some(matrix))
            }
            None => (None, None),
        };
        Ok(Self {
            camera: camera_conditions,
            stage: axes,
            surface: camera.map(|_| slide.surface()),
            target: slide
                .target()
                .map(|(kind, config)| target(kind, config.centre)),
            image_to_stage,
        })
    }
}

/// `camera`'s conditions, and the side of its frame's pixel, µm.
fn camera_conditions(camera: &VirtualCamera) -> Result<(CameraConditionsInfo, f64)> {
    let truth = camera.truth()?;
    let c = camera.conditions();
    let (optics, light) = camera.own();
    let view = truth.view;
    // The box the frame covers, turned or not.
    let (w, h) = (
        f64::from(view.width) * view.pixel,
        f64::from(view.height) * view.pixel,
    );
    let corners = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)]
        .map(|(u, v)| c.mount.turn(u, v))
        .map(|(x, y)| (view.origin.x + x, view.origin.y + y));
    let fold = |pick: fn(&(f64, f64)) -> f64, f: fn(f64, f64) -> f64, from: f64| {
        corners.iter().map(pick).fold(from, f)
    };
    let low = PointUm::new(
        fold(|p| p.0, f64::min, f64::INFINITY),
        fold(|p| p.1, f64::min, f64::INFINITY),
    );
    let high = PointUm::new(
        fold(|p| p.0, f64::max, f64::NEG_INFINITY),
        fold(|p| p.1, f64::max, f64::NEG_INFINITY),
    );
    let slide_dust = (c
        .slide_dust
        .specks(&Area::new(low, high), view.pixel)
        .into_iter())
    .filter(|s| (low.x..=high.x).contains(&s.centre.x) && (low.y..=high.y).contains(&s.centre.y))
    .map(|s| SlideSpeckInfo {
        centre: s.centre,
        radius: s.radius,
        depth: s.depth,
    })
    .collect();
    let info = CameraConditionsInfo {
        mount_rotation_deg: c.mount.rotation_deg,
        mount_flipped: c.mount.flipped,
        magnification_factor: c.magnification_factor,
        magnification: truth.optics.map(|o| o.magnification),
        pixel: view.pixel,
        vignetting: optics.vignetting,
        light_unevenness: light.unevenness,
        fixed_pattern: FixedPatternInfo {
            offset_e: c.fixed.offset,
            response: c.fixed.response,
            hot_fraction: c.fixed.hot_fraction,
            hot_dark_current_e_s: c.fixed.hot_dark_current,
        },
        crosstalk: c.crosstalk,
        optics_dust: (c.optics_dust.iter())
            .map(|s| SpeckInfo {
                centre: [s.centre.0, s.centre.1],
                radius: s.radius,
                depth: s.depth,
            })
            .collect(),
        slide_dust_per_mm2: c.slide_dust.density,
        slide_dust,
        focus_drift_um_min: c.focus_drift_um_min,
        focus_drift: truth.focus_drift,
    };
    Ok((info, view.pixel))
}

/// A target of `kind` centred at `centre`: where its lines or patches are.
fn target(kind: TargetKind, centre: [f64; 2]) -> TargetInfo {
    let middle = PointUm::new(centre[0], centre[1]);
    match kind {
        TargetKind::Micrometer => TargetInfo {
            kind: SampleType::Micrometer,
            centre: middle,
            lines: Some(LinesInfo {
                pitch: MICROMETER_PITCH,
                width: MICROMETER_LINE,
                reach: MICROMETER_HALF,
            }),
            patches: Vec::new(),
        },
        TargetKind::ColourChart => TargetInfo {
            kind: SampleType::ColourChart,
            centre: middle,
            lines: None,
            patches: (0..CHART_ROWS)
                .flat_map(|row| (0..CHART_COLUMNS).map(move |column| (column, row)))
                .map(|(column, row)| PatchInfo {
                    column: column as u32,
                    row: row as u32,
                    centre: targets::patch_centre(centre, column, row),
                    side: PATCH,
                    transmittance: CHART[row * CHART_COLUMNS + column],
                })
                .collect(),
        },
    }
}
