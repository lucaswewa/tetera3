//! The workflow `recentre`: x and y to the middle of the measured range, z where it is; the
//! range measured first, by `range_of_motion` within the same job, where the record has none
//! of this stage (ADR-0044). The app then makes the middle the zero, through the `stage`
//! Thing's `set_zero_position`, with the user's word (ADR-0039, 10).

use crate::RANGE_OF_MOTION;
use crate::rig::{patience, um};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_calibration::stage::{Framing, StageCalibration, StageId};
use tetera_ext_api::core::{Error, Result, StagePos, Um};
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::serde_json::json;
use tetera_ext_api::ui::panel::{Button, Toggle};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::workflow::parse;
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor};

/// The workflow's ID.
pub const RECENTRE: &str = "recentre";

/// The settings' version.
pub const VERSION: u32 = 1;

/// What the app says `recentre` does.
const BLURB: &str = "Moves the stage to the middle of its measured range, measuring the range \
                     first where it hasn't been, for the app to make that the zero.";

/// What a run of `recentre` takes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RecentreSettings {
    /// Whether the range is measured again first, as `range_of_motion` is set, where the
    /// record keeps one: off, so that it is measured only where it isn't.
    pub measure_again: bool,
}

/// The workflow `recentre`.
pub(crate) struct Recentre {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl Recentre {
    /// `recentre`.
    pub(crate) fn new() -> Result<Self> {
        let settings = Settings::typed::<RecentreSettings>(VERSION)?;
        let descriptor = WorkflowDescriptor::new(
            RECENTRE,
            "Recentre",
            Category::Calibration,
            settings.schema().clone(),
        )
        .blurb(BLURB)
        .panel(Panel::new(vec![
            Toggle::new("measure_again", "Measure the range again first").into(),
            Button::new("run", "Recentre").into(),
        ]));
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for Recentre {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: RecentreSettings = parse(settings)?;
        let stage = ctx.stage()?.clone();
        let id = StageId::of(&stage.capabilities());
        let store = &**ctx.settings();
        let kept = StageCalibration::load(store, &id)?.and_then(|r| r.range);
        if kept.is_none() || settings.measure_again {
            ctx.progress(Progress::new("Measuring the range").in_phase(RANGE_OF_MOTION));
            ctx.run(RANGE_OF_MOTION, Values::new())?;
        }
        let mut record = StageCalibration::load_or_new(store, &id)?;
        let Some(range) = record.range.as_mut() else {
            return Err(Error::internal(format!(
                "`{RANGE_OF_MOTION}` succeeded but kept no range of this stage"
            )));
        };
        let now = Framing::now(&*stage, store)?;
        let (x, y) = range.middle(&now);
        ctx.progress(Progress::new("Moving to the middle").with_fraction(0.9));
        let here = stage.reading()?.position;
        let middle = StagePos::new(Um(x), Um(y), here.z);
        ctx.check()?;
        stage.move_to(middle, None)?;
        stage.wait(
            patience(&stage.capabilities(), &here, &middle),
            ctx.cancel(),
        )?;
        range.recentred = Some(ctx.clock().utc());
        record.save(store)?;
        let summary = format!("Moved to the middle of the range, x {}, y {}", um(x), um(y));
        Ok(JobResult::summary(summary).with_output(json!({"x": x, "y": y})))
    }
}
