//! The camera–stage mapping, `camera_stage_mapping` (P3.02, ADR-0041): how a move of the stage
//! moves the image, measured with a specimen in focus, and kept as the record
//! `calibration.camera_stage_mapping` ([`CameraStageMapping`]), which `tetera-calibration`'s
//! [`mapping`](tetera_calibration::mapping) turns into moves for the camera as it is set.
//!
//! **What it asks of the view:** a specimen in focus, with detail across the field, which the
//! frames show as the stage moves it; and nothing else moving. A blank slide, or one with
//! nothing but a pattern fixed in the frame, is refused.
//!
//! **What it does, in one job holding the instrument lock,** as OpenFlexure's mapping does
//! (P3.02's notes, "The behaviour"):
//! 1. **On each axis, x and then y, it sizes a step,** by moves of the stage's step, two,
//!    four, doubling, until the image has moved half of [`move_share`] of the frames' shorter
//!    side from where it was: then the step that would move it the whole share.
//! 2. **Then four runs of five moves** of that step, back and forth, each frame registered
//!    against the one before by P3.01's [`register`](tetera_imaging::register::register).
//! 3. **It leaves out the moves it couldn't follow,** and each run's leading moves taking up
//!    the stage's play, from which it estimates the backlash.
//! 4. **It fits the matrix** by least squares, and refuses a fit of too few moves kept, one
//!    whose residuals are past 10 %, or one the camera can't use, saying why.
//! 5. **It goes back to where it started,** after each axis and at the end, whether it
//!    succeeded or not; cancelled, it halts the stage where it is.
//! 6. **It keeps the record,** once it has succeeded, and so one that holds for the camera as
//!    it is: a run that fails keeps none.
//!
//! Ported from microscope's `microscope-things/src/mapping.rs` and `microscope-core`'s.
//!
//! [`move_share`]: MappingSettings::move_share

mod fit;
mod measure;
mod settings;

pub use measure::{LEAST_KEPT, LEAST_MOTION_PX, MOVES, RUNS, SEARCH_UM, SLACK, STAGE_WAIT};
pub use settings::{MOST_SETTLE_MS, MappingSettings, SHARES, VERSION};

use fit::{Fitted, fit};
use measure::{Measured, Rig};
use std::sync::Arc;
use tetera_calibration::Setup;
use tetera_calibration::mapping::{CameraStageMapping, Geometry, Mapping};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Error, ErrorKind, Result, StagePos};
use tetera_ext_api::job::JobResult;
use tetera_ext_api::ui::{Settings, Values};
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor, parse};
use tetera_imaging::register::Options;

/// The workflow's ID.
pub const ID: &str = "camera_stage_mapping";

/// The largest residual a fit may have, as a share of the stage's moves' mean length.
pub const MOST_RESIDUAL: f64 = 0.1;

/// What the app says `camera_stage_mapping` does.
const BLURB: &str = "Moves the stage along x and then y, following the image as it moves, to \
                     find how a move of the stage moves the image: for double-click to move, \
                     and for scans. Run it with a specimen in focus, with detail across the \
                     field.";

/// Registers `camera_stage_mapping`.
pub fn register(r: &mut Registrar) -> Result<()> {
    r.workflow(workflow()?)
}

/// The workflow `camera_stage_mapping`, as [`register`] registers it.
pub fn workflow() -> Result<Arc<dyn Workflow>> {
    Ok(Arc::new(MappingWorkflow::new()?))
}

/// The workflow `camera_stage_mapping`.
struct MappingWorkflow {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl MappingWorkflow {
    fn new() -> Result<Self> {
        let settings = Settings::typed::<MappingSettings>(VERSION)?;
        let schema = settings.schema().clone();
        let descriptor =
            WorkflowDescriptor::new(ID, "Camera–stage mapping", Category::Calibration, schema)
                .blurb(BLURB)
                .panel(settings::panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for MappingWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, values: &Values) -> Result<()> {
        let settings: MappingSettings = parse(values.clone())?;
        match settings.problems() {
            problems if problems.is_empty() => Ok(()),
            problems => Err(Error::invalid_argument(problems.join("; "))),
        }
    }

    fn run(&self, ctx: &Context, values: Values) -> Result<JobResult> {
        let settings: MappingSettings = parse(values)?;
        let problems = settings.problems();
        if !problems.is_empty() {
            return Err(Error::invalid_argument(problems.join("; ")));
        }
        let camera = ctx.camera()?.clone();
        let stage = ctx.stage()?.clone();
        let setup = Setup::of(&*camera, objective(ctx)?.as_deref())?;
        let resolution = stage.capabilities().resolution.0;
        let rig = Rig {
            ctx,
            camera: &*camera,
            stage: &*stage,
            step_um: if resolution.is_finite() && resolution > 0.0 {
                resolution
            } else {
                1.0
            },
            settle: settings.settle(),
            share: settings.move_share,
            options: Options::default(),
        };
        let start = rig.still()?.position;
        let measured = finish(&rig, start, measure::measure(&rig, start))?;
        let fitted = fitted(&measured)?;
        let record = CameraStageMapping {
            setup,
            made: ctx.clock().utc(),
            image_to_stage: fitted.matrix,
            step_um: rig.step_um,
            geometry: Geometry::of(&fitted.matrix),
            residual: fitted.residual,
            axes: measured.axes,
            moves: measured.moves,
        };
        // A record kept is one the camera can use: its matrix turns back.
        if Mapping::new(record.clone(), &record.setup).is_none() {
            return Err(one_way());
        }
        tetera_calibration::save(&**ctx.settings(), &record)?;
        let output = serde_json::to_value(&record)
            .map_err(|e| Error::internal(format!("the mapping as JSON: {e}")))?;
        Ok(JobResult::summary(summary(&record)).with_output(output))
    }
}

/// `outcome`, with the stage back at `start`, where the run began, unless the run was
/// cancelled: then halted where it is. An error going back is the run's, unless the
/// outcome was one already, which the log then says beside it.
fn finish<T>(rig: &Rig, start: StagePos, outcome: Result<T>) -> Result<T> {
    if let Err(e) = &outcome
        && e.kind() == ErrorKind::Cancelled
    {
        rig.halt();
        return outcome;
    }
    match (outcome, rig.go_to(start)) {
        (Ok(done), Ok(())) => Ok(done),
        (Ok(_), Err(back)) => {
            if back.kind() == ErrorKind::Cancelled {
                rig.halt();
                return Err(back);
            }
            Err(back.context("the stage going back to where the mapping began"))
        }
        (Err(e), Ok(())) => Err(e),
        (Err(e), Err(back)) => {
            rig.ctx.warn(format!(
                "the stage didn't go back to where the mapping began: {back}"
            ));
            Err(e)
        }
    }
}

/// The matrix fitted to the moves `measured` kept: refused if they don't span the plane, or
/// stray from it by more than [`MOST_RESIDUAL`].
fn fitted(measured: &Measured) -> Result<Fitted> {
    let pairs: Vec<([f64; 2], [f64; 2])> = (measured.moves.iter())
        .filter(|m| m.left_out.is_none())
        .map(|m| ([m.shift.x, m.shift.y], [m.stage.x, m.stage.y]))
        .collect();
    let fitted = fit(&pairs).ok_or_else(one_way)?;
    if fitted.residual > MOST_RESIDUAL {
        return Err(Error::invalid_argument(format!(
            "the stage didn't move as the image did: its moves strayed from the fit by {:.1} % \
             of their length, past {:.0} %: check that the stage moves freely, and that \
             nothing else in the view moves",
            100.0 * fitted.residual,
            100.0 * MOST_RESIDUAL
        )));
    }
    Ok(fitted)
}

/// The refusal of moves that don't span the plane, or a matrix that doesn't turn back.
fn one_way() -> Error {
    Error::invalid_argument(
        "the image moved one way whichever axis the stage moved along: check that both of the \
         stage's axes move",
    )
}

/// The objective in place, by its name: none if the instrument has no turret, or if it is
/// turning or hasn't been told.
fn objective(ctx: &Context) -> Result<Option<String>> {
    match ctx.objective() {
        Ok(turret) => Ok(turret.reading()?.objective.map(|o| o.name)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// What the run found, in a sentence.
fn summary(record: &CameraStageMapping) -> String {
    let geometry = &record.geometry;
    let kept: u32 = record.axes.iter().map(|a| a.kept).sum();
    format!(
        "Mapped the camera to the stage: a pixel is {:.4} µm on it, the image turned {:.1}°{}, \
         from {kept} of {} moves, which stray from the fit by {:.1} %",
        geometry.pixel_um,
        geometry.rotation_deg,
        if geometry.mirrored {
            " and mirrored"
        } else {
            ""
        },
        record.moves.len(),
        100.0 * record.residual
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_a_calibration_holding_the_lock_with_its_settings() {
        let workflow = workflow().unwrap();
        let descriptor = workflow.descriptor();
        assert_eq!(descriptor.category, Category::Calibration);
        assert_eq!(descriptor.lock, tetera_ext_api::job::LockUse::Exclusive);
        assert!(descriptor.check().is_ok(), "{:?}", descriptor.problems());
        let defaults = workflow.settings().schema().defaults.clone();
        assert_eq!(
            parse::<MappingSettings>(defaults.clone()).unwrap(),
            MappingSettings::default()
        );
        assert!(workflow.check(&defaults).is_ok());
        let mut wrong = defaults;
        wrong.insert("move_share".into(), serde_json::json!(0.5));
        let refused = workflow.check(&wrong).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidArgument);
        assert!(refused.to_string().contains("move_share"), "{refused}");
    }
}
