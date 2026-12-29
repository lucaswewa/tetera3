//! The camera–stage mapping's record and its arithmetic (P3.02, ADR-0041): how a move of the
//! stage moves the image, as the workflow `camera_stage_mapping` measured it, kept as
//! `calibration.camera_stage_mapping`; and what it says for the camera as it is set now.
//!
//! # The matrix
//!
//! [`CameraStageMapping::image_to_stage`], by rows, is the stage's move that moves the image's
//! content by a pixel of the frames it was measured with: µm, in the frame the workflows'
//! stage and the `stage` Thing count in; its first column for the content moving a pixel
//! right, its second for a pixel down. P3.08's `truths.image_to_stage` has the same sense.
//! Pixels are counted from a frame's top left corner, as a continuous plane: a frame `w` × `h`
//! has its middle at (`w`/2, `h`/2).
//!
//! So the content at `p` comes to the middle `c` when the stage moves by
//! `image_to_stage · (c − p)`, [`Mapping::to_middle`]; and a move `v` of the stage moves the
//! content by `image_to_stage⁻¹ · v`, [`Mapping::stage_to_image`].
//!
//! # For the camera as it is set now
//!
//! A record holds for any binning and region, scaled, where the camera, its serial, its mode
//! and its format, and the objective, are the record's; otherwise it is stale
//! ([`CameraStageMapping::is_stale`]), and taken as missing. A pixel now is
//! `binning now / binning then` of the pixels measured, along each axis. [`current`] gives
//! the record's [`Mapping`] for the setup now, where it holds.
//!
//! # The app's double-click (P3.10)
//!
//! A point at the shares (`fx`, `fy`) of the camera's frame now, across and down from its top
//! left corner, the frames `w` × `h` and binned (`bx`, `by`) now, and (`Bx`, `By`) as the
//! record's setup has it, comes to the middle when the stage moves by
//!
//! ```text
//! image_to_stage · ( (0.5 − fx) · w · bx / Bx ,  (0.5 − fy) · h · by / By )
//! ```
//!
//! µm, through the `stage` Thing's `move_relative`. With the record stale, it doesn't move.
//!
//! # Its JSON
//!
//! As the app reads it through the `settings` Thing:
//!
//! ```json
//! {
//!   "setup": {"camera": "…", "mode": 0, "binning": {"x": 1, "y": 1}, "roi": null, "width": 1600, "height": 1200, "…": "…"},
//!   "made": "2026-12-28T21:04:05.5Z",
//!   "image_to_stage": [[-0.2078, -0.12], [0.12, -0.2078]],
//!   "step_um": 0.3125,
//!   "geometry": {"pixel_um": 0.24, "rotation_deg": -30.0, "mirrored": false, "anisotropy": 0.0, "skew_deg": 0.0},
//!   "residual": 0.004,
//!   "axes": [
//!     {"axis": "x", "move_um": 28.75, "kept": 18, "unsure": 0, "play": 2, "backlash_um": 4.9},
//!     {"axis": "y", "move_um": 28.75, "kept": 20, "unsure": 0, "play": 0, "backlash_um": 0.0}
//!   ],
//!   "moves": [
//!     {"axis": "x", "run": 0, "stage": {"x": 28.75, "y": 0.0}, "shift": {"x": -103.7, "y": -59.9}, "ratio": 31.2, "left_out": null},
//!     {"axis": "x", "run": 1, "stage": {"x": -28.75, "y": 0.0}, "shift": {"x": 86.1, "y": 49.7}, "ratio": 30.1, "left_out": "play"}
//!   ]
//! }
//! ```
//!
//! ```
//! use tetera_calibration::Setup;
//! use tetera_calibration::mapping::{self, CameraStageMapping, Geometry};
//! use tetera_core::frame::{Binning, PixelFormat};
//! use tetera_core::{PointPx, UtcTime};
//! use tetera_ui_api::MemorySettings;
//!
//! // A camera turned 30° on its mount, a pixel 0.24 µm, as P3.08's simulator can have it.
//! let (sin, cos) = 30f64.to_radians().sin_cos();
//! let image_to_stage = [[-0.24 * cos, 0.24 * sin], [-0.24 * sin, -0.24 * cos]];
//! let setup = Setup {
//!     camera: "Tetera virtual camera".into(),
//!     serial: None,
//!     mode: 0,
//!     format: PixelFormat::Mono8,
//!     binning: Binning::NONE,
//!     roi: None,
//!     width: 1600,
//!     height: 1200,
//!     objective: Some("10x".into()),
//! };
//! let record = CameraStageMapping {
//!     setup: setup.clone(),
//!     made: UtcTime::UNIX_EPOCH,
//!     image_to_stage,
//!     step_um: 0.3125,
//!     geometry: Geometry::of(&image_to_stage),
//!     residual: 0.0,
//!     axes: Vec::new(),
//!     moves: Vec::new(),
//! };
//! assert!((record.geometry.rotation_deg - 30.0).abs() < 1e-9);
//! let settings = MemorySettings::new();
//! tetera_calibration::save(&settings, &record)?;
//!
//! // What the frames show at (400, 300) comes to their middle, (800, 600), by this move.
//! let mapping = mapping::current(&settings, &setup)?.expect("kept, and it holds");
//! let p = PointPx::new(400.0, 300.0);
//! let v = mapping.to_middle(p);
//! assert!((p + mapping.stage_to_image(v)).distance(mapping.middle()) < 1e-9);
//!
//! // Binned 2 × 2 now, the same point of the field is at (200, 150), and moves the same.
//! let binned = Setup { binning: Binning::new(2, 2)?, width: 800, height: 600, ..setup.clone() };
//! let binned = mapping::current(&settings, &binned)?.expect("it follows the binning");
//! assert!((binned.to_middle(PointPx::new(200.0, 150.0)) - v).length() < 1e-9);
//!
//! // Under another objective, it is stale.
//! let other = Setup { objective: Some("20x".into()), ..setup };
//! assert!(mapping::current(&settings, &other)?.is_none());
//! # Ok::<(), tetera_core::Error>(())
//! ```

mod arithmetic;
mod geometry;

pub use arithmetic::{FieldOfView, Mapping};
pub use geometry::Geometry;

use crate::{Record, Setup};
use serde::{Deserialize, Serialize};
use tetera_core::geometry::{Micrometres, Pixels};
use tetera_core::{Affine2, Result, UtcTime, VectorPx, VectorUm};
use tetera_hal::stage::Axis;
use tetera_ui_api::SettingsStore;

/// The camera–stage mapping, as its last run that succeeded left it. Kept as
/// `calibration.camera_stage_mapping`, version 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraStageMapping {
    /// What it was measured with: the camera as it was set, and the objective.
    pub setup: Setup,
    /// When it was made.
    pub made: UtcTime,
    /// The matrix, by rows: the stage's move, µm in the frame the workflows' stage counts
    /// in, that moves the image's content by a pixel of the frames measured, its first column
    /// for a pixel right, its second for one down.
    pub image_to_stage: [[f64; 2]; 2],
    /// The stage's step, µm, as it was measured: its resolution, so that a move in steps is
    /// its µm over this.
    pub step_um: f64,
    /// What the matrix says of the camera against the stage: [`Geometry::of`] it.
    pub geometry: Geometry,
    /// How far the moves the fit kept strayed from it: the root mean square of the residuals,
    /// µm, as a share of the stage's moves' mean length.
    pub residual: f64,
    /// What was measured on each axis, x and then y.
    pub axes: Vec<AxisMeasured>,
    /// Every move measured, the sizing's aside, in the order they were made.
    pub moves: Vec<Move>,
}

impl Record for CameraStageMapping {
    const OWNER: &'static str = "calibration.camera_stage_mapping";
    const VERSION: u32 = 1;
}

impl CameraStageMapping {
    /// Whether it is stale with the instrument set up as `now`: unless the camera, its
    /// serial, its mode and its format, and the objective, are the same. The binning and the
    /// region it follows ([`Mapping`]), and so the frames' size.
    pub fn is_stale(&self, now: &Setup) -> bool {
        let then = &self.setup;
        (
            &then.camera,
            &then.serial,
            then.mode,
            &then.format,
            &then.objective,
        ) != (
            &now.camera,
            &now.serial,
            now.mode,
            &now.format,
            &now.objective,
        )
    }

    /// Its mapping for the camera set up as `now`: none where it is stale there.
    pub fn for_setup(&self, now: &Setup) -> Option<Mapping> {
        Mapping::new(self.clone(), now)
    }

    /// Its matrix as a map from the frames measured to the stage, with no offset.
    pub fn matrix(&self) -> Affine2<Pixels, Micrometres> {
        let [[a, b], [c, d]] = self.image_to_stage;
        Affine2::new(a, b, 0.0, c, d, 0.0)
    }

    /// What was measured on `axis`, if it was.
    pub fn axis(&self, axis: Axis) -> Option<&AxisMeasured> {
        self.axes.iter().find(|measured| measured.axis == axis)
    }
}

/// What was measured on one axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AxisMeasured {
    /// The axis, x or y.
    pub axis: Axis,
    /// The move it sized and made on it, µm.
    pub move_um: f64,
    /// How many of its moves the fit kept.
    pub kept: u32,
    /// How many were left out, their registration unsure.
    pub unsure: u32,
    /// How many were left out, taking up the stage's play.
    pub play: u32,
    /// The stage's backlash on it, µm, as the runs after the first estimated it: none unless
    /// one of them was followed throughout.
    pub backlash_um: Option<f64>,
}

/// A move measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Move {
    /// The axis it moved along.
    pub axis: Axis,
    /// Its run on the axis, from 0: the even ones go up the axis, the odd ones down.
    pub run: u32,
    /// The stage's displacement, µm, as its readings before and after say.
    pub stage: VectorUm,
    /// How far the image's content moved, pixels of the frames measured.
    pub shift: VectorPx,
    /// How sure its registration was: its peak against the rest's highest (ADR-0040).
    pub ratio: f64,
    /// Why the fit left it out: none if it was kept.
    pub left_out: Option<LeftOut>,
}

/// Why a move was left out of the fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOut {
    /// Its registration wasn't sure.
    Unsure,
    /// It was among a run's leading moves, which fell short taking up the stage's play.
    Play,
}

/// The mapping kept in `store`, for the camera set up as `now`: none if none is kept, or if
/// the one kept is stale there, of another version, or doesn't read.
pub fn current(store: &dyn SettingsStore, now: &Setup) -> Result<Option<Mapping>> {
    Ok(crate::load::<CameraStageMapping>(store)?.and_then(|kept| Mapping::new(kept, now)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tetera_core::Rect;
    use tetera_core::frame::{Binning, PixelFormat};
    use tetera_ui_api::{MemorySettings, OwnerId, Stored};

    /// The setup the tests' record was measured with.
    pub(crate) fn setup() -> Setup {
        Setup {
            camera: "Tetera virtual camera".into(),
            serial: Some("SIM-1".into()),
            mode: 0,
            format: PixelFormat::Mono8,
            binning: Binning::NONE,
            roi: None,
            width: 1600,
            height: 1200,
            objective: Some("10x".into()),
        }
    }

    /// A record: a camera turned −30°, a pixel 0.24 µm, as P3.08's truth has it for a camera
    /// turned 30° and mirrored, over a stage whose x runs the other way.
    pub(crate) fn record() -> CameraStageMapping {
        let (sin, cos) = 30f64.to_radians().sin_cos();
        let image_to_stage = [[-0.24 * cos, -0.24 * sin], [0.24 * sin, -0.24 * cos]];
        CameraStageMapping {
            setup: setup(),
            made: UtcTime::from_unix_nanos(1_798_493_045_500_000_000),
            image_to_stage,
            step_um: 0.3125,
            geometry: Geometry::of(&image_to_stage),
            residual: 0.004,
            axes: vec![
                AxisMeasured {
                    axis: Axis::X,
                    move_um: 28.75,
                    kept: 18,
                    unsure: 0,
                    play: 2,
                    backlash_um: Some(4.9),
                },
                AxisMeasured {
                    axis: Axis::Y,
                    move_um: 28.75,
                    kept: 19,
                    unsure: 1,
                    play: 0,
                    backlash_um: None,
                },
            ],
            moves: vec![
                Move {
                    axis: Axis::X,
                    run: 0,
                    stage: VectorUm::new(28.75, 0.0),
                    shift: VectorPx::new(-103.7, -59.9),
                    ratio: 31.2,
                    left_out: None,
                },
                Move {
                    axis: Axis::X,
                    run: 1,
                    stage: VectorUm::new(-28.75, 0.0),
                    shift: VectorPx::new(86.1, 49.7),
                    ratio: 30.1,
                    left_out: Some(LeftOut::Play),
                },
            ],
        }
    }

    #[test]
    fn its_json_is_what_the_app_reads() {
        let record = record();
        let value = serde_json::to_value(&record).unwrap();
        let mut keys: Vec<&str> = (value.as_object().unwrap().keys())
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "axes",
                "geometry",
                "image_to_stage",
                "made",
                "moves",
                "residual",
                "setup",
                "step_um"
            ]
        );
        assert_eq!(value["made"], json!("2026-12-28T21:24:05.5Z"));
        assert_eq!(value["step_um"], json!(0.3125));
        assert_eq!(value["axes"][1]["axis"], json!("y"));
        assert_eq!(value["axes"][1]["backlash_um"], Value::Null);
        assert_eq!(
            value["moves"][1],
            json!({
                "axis": "x", "run": 1, "stage": {"x": -28.75, "y": 0.0},
                "shift": {"x": 86.1, "y": 49.7}, "ratio": 30.1, "left_out": "play"
            })
        );
        assert_eq!(value["moves"][0]["left_out"], Value::Null);
        let rows = value["image_to_stage"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(value["geometry"]["mirrored"], json!(false));
        assert_eq!(
            serde_json::from_value::<CameraStageMapping>(value).unwrap(),
            record
        );
    }

    #[test]
    fn it_is_kept_as_its_owner_and_read_back_where_it_holds() {
        let store = MemorySettings::new();
        assert_eq!(current(&store, &setup()).unwrap(), None, "none kept");
        crate::save(&store, &record()).unwrap();
        let owner = OwnerId::new("calibration.camera_stage_mapping").unwrap();
        assert_eq!(store.load(&owner).unwrap().map(|s| s.version), Some(1));
        let mapping = current(&store, &setup()).unwrap().expect("it holds");
        assert_eq!(mapping.record(), &record());
        assert_eq!(mapping.setup(), &setup());
        let stale = Setup {
            objective: None,
            ..setup()
        };
        assert_eq!(current(&store, &stale).unwrap(), None, "stale");
        let older = Stored::new(0, serde_json::to_value(record()).unwrap()).unwrap();
        store.save(&owner, older).unwrap();
        assert_eq!(current(&store, &setup()).unwrap(), None, "another version");
    }

    #[test]
    fn it_is_stale_unless_the_camera_its_mode_its_format_and_the_objective_are_its() {
        let record = record();
        let changes: [fn(&mut Setup); 6] = [
            |s| s.camera = "Allied Vision 1800 U-507m".into(),
            |s| s.serial = None,
            |s| s.mode = 1,
            |s| {
                s.format = PixelFormat::Mono16 {
                    significant_bits: 12,
                }
            },
            |s| s.objective = Some("20x".into()),
            |s| s.objective = None,
        ];
        for change in changes {
            let mut now = setup();
            change(&mut now);
            assert!(record.is_stale(&now), "{now:?}");
            assert_eq!(record.for_setup(&now), None, "{now:?}");
        }
        let followed: [fn(&mut Setup); 3] = [
            |s| s.binning = Binning::new(2, 2).unwrap(),
            |s| s.roi = Some(Rect::new(0, 0, 800, 600)),
            |s| (s.width, s.height) = (800, 600),
        ];
        for change in followed {
            let mut now = setup();
            change(&mut now);
            assert!(!record.is_stale(&now), "{now:?}");
            assert!(record.for_setup(&now).is_some(), "{now:?}");
        }
    }

    #[test]
    fn its_matrix_and_its_axes_are_read_as_kept() {
        let record = record();
        let matrix = record.matrix();
        let [[a, b], [c, d]] = record.image_to_stage;
        assert_eq!((matrix.xx, matrix.xy, matrix.yx, matrix.yy), (a, b, c, d));
        assert_eq!((matrix.x0, matrix.y0), (0.0, 0.0));
        assert_eq!(record.axis(Axis::Y).map(|a| a.unsure), Some(1));
        assert_eq!(record.axis(Axis::Z), None);
        assert!((record.geometry.rotation_deg + 30.0).abs() < 1e-9);
    }
}
