//! The workflow `z_direction`: the user's word, taken in the wizard (P3.09). The app moves z
//! up through the `stage` Thing; the user says which way they saw the stage go; and this
//! keeps that, with what the `stage` owner's `axis_inverted.z` must be for a move up to go
//! up, from what it is now. It moves nothing, as no image says which way is up (ADR-0044).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_calibration::stage::{Seen, StageCalibration, StageId, ZDirection, inverted};
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::job::JobResult;
use tetera_ext_api::ui::panel::{Button, Select};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::workflow::parse;
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor};

/// The workflow's ID.
pub const Z_DIRECTION: &str = "z_direction";

/// The settings' version.
pub const VERSION: u32 = 1;

/// What the app says `z_direction` does.
const BLURB: &str = "Keeps which way the stage went along z when it was moved up, as you saw \
                     it, and whether its z must be counted the other way.";

/// What a run of `z_direction` takes: the user's word, given for that run alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ZDirectionSettings {
    /// Which way the user saw the stage go along z when it was asked to move up: none until
    /// they say, and a run is refused without it.
    pub seen: Option<SeenWay>,
}

/// Which way the stage went, as the user saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SeenWay {
    /// Up.
    Up,
    /// Down.
    Down,
}

impl From<SeenWay> for Seen {
    fn from(way: SeenWay) -> Seen {
        match way {
            SeenWay::Up => Seen::Up,
            SeenWay::Down => Seen::Down,
        }
    }
}

/// The workflow `z_direction`.
pub(crate) struct ZDirectionWorkflow {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl ZDirectionWorkflow {
    /// `z_direction`.
    pub(crate) fn new() -> Result<Self> {
        let settings = Settings::typed::<ZDirectionSettings>(VERSION)?;
        let descriptor = WorkflowDescriptor::new(
            Z_DIRECTION,
            "Z direction",
            Category::Calibration,
            settings.schema().clone(),
        )
        .blurb(BLURB)
        .panel(Panel::new(vec![
            Select::new(
                "seen",
                "Which way the stage went, moved up",
                [("Up", "up"), ("Down", "down")],
            )
            .into(),
            Button::new("run", "Keep it").into(),
        ]));
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for ZDirectionWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        seen(&parse::<ZDirectionSettings>(settings.clone())?).map(drop)
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let seen = seen(&parse::<ZDirectionSettings>(settings)?)?;
        let stage = ctx.stage()?;
        let id = StageId::of(&stage.capabilities());
        let store = &**ctx.settings();
        let z = ZDirection::new(ctx.clock().utc(), seen, inverted(store)?.z);
        let mut record = StageCalibration::load_or_new(store, &id)?;
        record.z_direction = Some(z);
        record.save(store)?;
        let output = serde_json::to_value(z)
            .map_err(|e| Error::internal(format!("the z direction as JSON: {e}")))?;
        Ok(JobResult::summary(summary(&z)).with_output(output))
    }
}

/// What a run says it kept, in words, as the wizard's first answer says it: which way z went
/// for a move up, and whether the stage's z is inverted for a move up to go up, or must be.
fn summary(z: &ZDirection) -> &'static str {
    match (z.seen, z.inverted) {
        (Seen::Up, true) => {
            "z went up for a move up, so the stage's z is still inverted: a move up goes up"
        }
        (Seen::Up, false) => {
            "z went up for a move up, so the stage's z still isn't inverted: a move up goes up"
        }
        (Seen::Down, true) => {
            "z went down for a move up, so the stage's z must be inverted for a move up to go up"
        }
        (Seen::Down, false) => {
            "z went down for a move up, so the stage's z must not be inverted for a move up to \
             go up"
        }
    }
}

/// The way the user saw, from `settings`: refused if they didn't say.
fn seen(settings: &ZDirectionSettings) -> Result<Seen> {
    settings.seen.map(Seen::from).ok_or_else(|| {
        Error::invalid_argument(
            "seen: say which way the stage went along z when it was moved up, `up` or `down`",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tetera_ext_api::core::UtcTime;

    #[test]
    fn a_run_without_the_users_word_is_refused() {
        let refused = seen(&ZDirectionSettings::default()).unwrap_err();
        assert!(refused.message().starts_with("seen: "), "{refused}");
        let said: ZDirectionSettings = serde_json::from_value(json!({"seen": "down"})).unwrap();
        assert_eq!(seen(&said).unwrap(), Seen::Down);
        assert!(serde_json::from_value::<ZDirectionSettings>(json!({"seen": "sideways"})).is_err());
    }

    #[test]
    fn what_it_kept_is_said_in_words_each_way_naming_no_setting() {
        let said = |seen, was| summary(&ZDirection::new(UtcTime::UNIX_EPOCH, seen, was));
        let up = "a move up goes up";
        assert!(said(Seen::Up, true).ends_with(&format!("is still inverted: {up}")));
        assert!(said(Seen::Up, false).ends_with(&format!("still isn't inverted: {up}")));
        let must = "for a move up to go up";
        assert!(said(Seen::Down, false).ends_with(&format!("must be inverted {must}")));
        assert!(said(Seen::Down, true).ends_with(&format!("must not be inverted {must}")));
        for (seen, was) in [(Seen::Up, true), (Seen::Up, false), (Seen::Down, true)] {
            let words = said(seen, was);
            assert!(
                !words.contains('`') && !words.contains("axis_inverted"),
                "{words}"
            );
            assert!(
                !words.ends_with('.'),
                "a summary ends without a stop: {words}"
            );
        }
    }
}
