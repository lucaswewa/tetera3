//! The camera's calibration, `camera_calibration` (P3.04, ADR-0043): on an empty view in the
//! light, its exposure and gain set, then `white_balance`, `flat` and `background_detection`
//! run by their IDs, and the record `calibration.camera` kept.
//!
//! **What it asks of the view:** empty, a clear part of the slide or the light through the
//! stage with none; lit as it will be used; near focus; and still while it runs. It can't
//! see whether the view is empty, so the app asks for it (P3.09); the background's own
//! check finds a view that shows a sample where its texture says so.
//!
//! **What it does, in one job:**
//! 1. **The exposure, then the gain,** so that the bright end of a raw frame, the
//!    [`percentile`] of its brightest colour's sites, sits at the settings' [`level`] of
//!    full scale. The camera's own automatic exposure, where it has one, is a first guess.
//! 2. **`white_balance`** (P3.07), for a colour camera: skipped for a monochrome one.
//! 3. **`flat`** (P3.06).
//! 4. **`background_detection`** ([`crate::background`]).
//! 5. **The record,** [`CameraCalibration`]: the setup, the exposure it settled on, and how
//!    each step went.
//!
//! Each step is run by its ID through [`Context::run`], as part of the same job, with the
//! settings the calibration's give it. A step not registered is skipped, and the record says
//! so; one that fails ends the run, its error naming it. A run that fails or is cancelled
//! puts the camera's exposure, gain and automatic exposure back as they were, and keeps no
//! record.
//!
//! [`percentile`]: CameraCalibrationSettings::percentile
//! [`level`]: CameraCalibrationSettings::level

mod exposure;
mod settings;
mod steps;
pub(crate) mod take;

pub use settings::{CameraCalibrationSettings, MOST_TRIES, VERSION};
pub use take::SLACK;

use std::sync::Arc;
use tetera_calibration::camera::{CameraCalibration, Exposure, Skip, Step};
use tetera_calibration::{Setup, background};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::hal::camera::{Camera, CameraConfig};
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::ui::{Settings, Values};
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor, parse};

/// The workflow's ID.
pub const ID: &str = "camera_calibration";

/// The white balance's workflow, by its ID (P3.07).
pub const WHITE_BALANCE: &str = "white_balance";

/// The flat field's workflow, by its ID (P3.06).
pub const FLAT: &str = "flat";

/// What the app says `camera_calibration` does.
const BLURB: &str = "Sets the camera's exposure and gain on an empty view in the light, then \
                     runs its white balance, flat field and background, each where the \
                     instrument has it, and keeps what it found. Run it on a clear part of \
                     the slide, near focus, with nothing moving.";

/// Registers `camera_calibration`.
pub fn register(r: &mut Registrar) -> Result<()> {
    r.workflow(Arc::new(CameraCalibrationWorkflow::new()?))
}

/// The workflow `camera_calibration`.
struct CameraCalibrationWorkflow {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl CameraCalibrationWorkflow {
    fn new() -> Result<Self> {
        let settings = Settings::typed::<CameraCalibrationSettings>(VERSION)?;
        let schema = settings.schema().clone();
        let descriptor =
            WorkflowDescriptor::new(ID, "Camera calibration", Category::Calibration, schema)
                .blurb(BLURB)
                .panel(settings::panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for CameraCalibrationWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, values: &Values) -> Result<()> {
        let settings: CameraCalibrationSettings = parse(values.clone())?;
        let problems = settings.problems();
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Error::invalid_argument(problems.join("; ")))
        }
    }

    fn run(&self, ctx: &Context, values: Values) -> Result<JobResult> {
        let settings: CameraCalibrationSettings = parse(values)?;
        let camera = ctx.camera()?.clone();
        let before = camera.config();
        let setup = take::setup(ctx, &*camera)?;
        let kept = calibrate(ctx, &*camera, &settings, setup).and_then(|record| {
            tetera_calibration::save(&**ctx.settings(), &record)?;
            Ok(record)
        });
        match kept {
            Ok(record) => {
                let output = serde_json::to_value(&record)
                    .map_err(|e| Error::internal(format!("the record as JSON: {e}")))?;
                Ok(JobResult::summary(summary(&record)).with_output(output))
            }
            Err(e) => {
                restore(ctx, &*camera, &before);
                Err(e)
            }
        }
    }
}

/// The calibration, step by step, as the record it keeps.
fn calibrate(
    ctx: &Context,
    camera: &dyn Camera,
    settings: &CameraCalibrationSettings,
    setup: Setup,
) -> Result<CameraCalibration> {
    ctx.progress(Progress::new("Setting the exposure").in_phase("exposure"));
    let settled = exposure::set(ctx, camera, settings)?;
    ctx.info(format!(
        "The exposure is set to {} ms{}, its bright end at {:.0} % of full scale, in {} frames",
        take::shown(settled.exposure.as_secs_f64() * 1e3),
        (settled.gain).map_or(String::new(), |g| format!(
            " at a gain of {}",
            take::shown(g)
        )),
        100.0 * settled.level,
        settled.frames
    ));
    let mut steps = Vec::new();
    steps.push(if background::is_monochrome(setup.format) {
        ctx.info(format!(
            "{} is skipped: {}",
            capitalised(named(WHITE_BALANCE)),
            Skip::Monochrome
        ));
        Step::skipped(WHITE_BALANCE, Skip::Monochrome)
    } else {
        steps::run(ctx, WHITE_BALANCE, settings.white_balance.clone())?
    });
    steps.push(steps::run(ctx, FLAT, settings.flat.clone())?);
    steps.push(steps::run(
        ctx,
        crate::background::ID,
        settings.background.clone(),
    )?);
    Ok(CameraCalibration {
        setup,
        made: ctx.clock().utc(),
        exposure: Exposure {
            exposure: settled.exposure,
            gain: settled.gain,
            level: settled.level,
            target: settings.level,
            tolerance: settings.tolerance,
            percentile: settings.percentile,
            camera_auto: settled.camera_auto,
            frames: settled.frames,
        },
        steps,
    })
}

/// Puts `camera`'s exposure, gain and automatic exposure back as they were `before`: what a
/// run that fails or is cancelled does. One the camera refuses is said in the run's log.
fn restore(ctx: &Context, camera: &dyn Camera, before: &CameraConfig) {
    let mut config = camera.config();
    config.exposure = before.exposure;
    config.gain = before.gain;
    config.exposure_auto = before.exposure_auto;
    if let Err(e) = camera.configure(&config) {
        ctx.warn(format!(
            "the camera's exposure couldn't be put back as it was before the calibration: {e}"
        ));
    }
}

/// A step's workflow, `id`, in words, as the app names it: the white balance, the flat field,
/// the background; another by its ID.
fn named(id: &str) -> &str {
    match id {
        WHITE_BALANCE => "the white balance",
        FLAT => "the flat field",
        crate::background::ID => "the background",
        other => other,
    }
}

/// `text` with its first letter a capital, as a sentence begins.
fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// `names` as a sentence lists them: `a`, `a and b`, `a, b and c`.
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What the run did, in a sentence: the exposure it set, and each step, in words.
fn summary(record: &CameraCalibration) -> String {
    let exposure = &record.exposure;
    let gain = (exposure.gain).map_or(String::new(), |g| {
        format!(" at a gain of {}", take::shown(g))
    });
    let mut said = format!(
        "Set the exposure to {} ms{gain}, its bright end at {:.0} % of full scale",
        take::shown(exposure.exposure.as_secs_f64() * 1e3),
        100.0 * exposure.level
    );
    let names = |ran: bool| -> Vec<&str> {
        (record.steps.iter())
            .filter(|step| step.has_run() == ran)
            .map(|step| named(&step.workflow))
            .collect()
    };
    let (ran, skipped) = (names(true), names(false));
    if !ran.is_empty() {
        said.push_str(&format!("; measured {}", listed(&ran)));
    }
    if !skipped.is_empty() {
        said.push_str(&format!("; skipped {}", listed(&skipped)));
    }
    said
}
