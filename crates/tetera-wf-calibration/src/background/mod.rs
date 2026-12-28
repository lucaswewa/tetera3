//! The background, `background_detection` (P3.04, ADR-0043): the empty view's colour
//! statistics, kept as the record `calibration.background`, for M4's scans to tell a sample
//! from glass with [`Background::test`].
//!
//! A run takes one raw frame of the empty view, exposed after it starts, and measures it as
//! a scan's fields are measured: binned to about 320 across, each colour divided by the
//! view's own mean, in CIE 1976 L\*u\*v\*. It refuses a view too dark to measure, one that
//! clips, and one in which a channel doesn't vary. Then it checks itself: the empty view,
//! tested against what it measured, must show no sample, and its summary says by how much.
//! The camera's calibration runs it last; Settings can run it alone (P3.12).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use tetera_calibration::background::{self, Background, Detection, Detector};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::ui::panel::{Button, Number, Select};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor, parse};

use crate::camera::take;

/// The workflow's ID.
pub const ID: &str = "background_detection";

/// The settings' version.
pub const VERSION: u32 = 1;

/// What the app says `background_detection` does.
const BLURB: &str = "Measures the empty view's colour and texture, for scans to tell a field \
                     with a sample in it from bare glass. Run it on a clear part of the \
                     slide, in the light, with the camera's exposure set.";

/// How a field is compared with the background, as the settings name it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DetectorSetting {
    /// By each pixel's colour: a tinted background is taken for sample, and a monochrome
    /// camera has no colour to compare.
    Colour,
    /// By each cell's texture, the default.
    #[default]
    Texture,
}

impl From<DetectorSetting> for Detector {
    fn from(setting: DetectorSetting) -> Self {
        match setting {
            DetectorSetting::Colour => Detector::Colour,
            DetectorSetting::Texture => Detector::Texture,
        }
    }
}

/// What the background's record says a scan tests each field with (ADR-0043, 18): a
/// scan may take these or its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct BackgroundSettings {
    /// How a field is compared with the background.
    pub detector: DetectorSetting,
    /// How far from the background a pixel's colour, or a cell's texture, is sample: in the
    /// background's deviations for the colour, as a factor of its median's for the texture.
    #[schemars(range(min = 0.1, max = 100.0))]
    pub tolerance: f64,
    /// The share of a field, in percent, that a sample must cover more than.
    #[schemars(range(min = 0.0, max = 100.0))]
    pub coverage: f64,
}

impl Default for BackgroundSettings {
    /// By texture, at a tolerance of 7, a sample covering more than 25 % of the field.
    fn default() -> Self {
        let detection = Detection::default();
        Self {
            detector: DetectorSetting::Texture,
            tolerance: detection.tolerance,
            coverage: detection.coverage,
        }
    }
}

impl BackgroundSettings {
    /// The detection they set.
    pub fn detection(&self) -> Detection {
        Detection {
            detector: self.detector.into(),
            tolerance: self.tolerance,
            coverage: self.coverage,
        }
    }
}

/// Registers `background_detection`.
pub fn register(r: &mut Registrar) -> Result<()> {
    r.workflow(Arc::new(BackgroundDetection::new()?))
}

/// The workflow `background_detection`.
struct BackgroundDetection {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl BackgroundDetection {
    fn new() -> Result<Self> {
        let settings = Settings::typed::<BackgroundSettings>(VERSION)?;
        let schema = settings.schema().clone();
        let descriptor =
            WorkflowDescriptor::new(ID, "Background detection", Category::Calibration, schema)
                .blurb(BLURB)
                .panel(panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for BackgroundDetection {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, values: &Values) -> Result<()> {
        let settings: BackgroundSettings = parse(values.clone())?;
        let problems = settings.detection().problems();
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Error::invalid_argument(problems.join("; ")))
        }
    }

    fn run(&self, ctx: &Context, values: Values) -> Result<JobResult> {
        let detection = parse::<BackgroundSettings>(values)?.detection();
        let camera = ctx.camera()?.clone();
        let setup = take::setup(ctx, &*camera)?;
        detection.check(background::is_monochrome(setup.format))?;
        ctx.progress(Progress::new("Taking a frame of the empty view").in_phase("background"));
        let frame = take::frame(ctx, &*camera)?;
        ctx.check()?;
        ctx.progress(Progress::new("Measuring the background").in_phase("background"));
        let measured = Background::measure(&frame, setup, ctx.clock().utc(), detection)?;
        let verdict = measured.test(&frame, &detection)?;
        if verdict.sample {
            return Err(Error::invalid_argument(format!(
                "the view isn't empty: tested against itself, it shows {verdict}: move to a \
                 clear part of the slide, and measure the background again"
            )));
        }
        tetera_calibration::save(&**ctx.settings(), &measured)?;
        let summary = format!(
            "Measured the background over {} × {} binned pixels; the empty view tests as {verdict}",
            measured.width, measured.height
        );
        let output = json!({
            "binning": measured.binning,
            "width": measured.width,
            "height": measured.height,
            "monochrome": measured.monochrome,
            "white": measured.white,
            "field": measured.field,
            "texture": measured.texture,
            "detection": measured.detection,
            "verdict": verdict,
        });
        Ok(JobResult::summary(summary).with_output(output))
    }
}

/// The panel: the detection a scan tests its fields with.
fn panel() -> Panel {
    let detectors = [("Texture", "texture"), ("Colour", "colour")];
    Panel::new(vec![
        Select::new("detector", "Detector", detectors).into(),
        Number::new("tolerance", "Tolerance")
            .range(0.1, 100.0)
            .step(0.1)
            .into(),
        Number::new("coverage", "Sample covers more than")
            .unit("%")
            .range(0.0, 100.0)
            .step(1.0)
            .into(),
        Button::new("run", "Measure the background").into(),
    ])
}
