//! The workflow `autofocus` (ADR-0042): the stage moved through z to where the camera's frames
//! are sharpest, by a sweep while the camera streams or by steps ([`search`]). It gives back
//! the z it found and the curve of sharpness against z ([`Focus`]), the job's output, which
//! P3.05's parasitic z reads as `z_um`.
//!
//! A run that finds no focus fails as [`ErrorKind::NotFound`](tetera_ext_api::core::ErrorKind),
//! saying why, the stage back where it started. One that fails otherwise, or is cancelled,
//! puts the stage back where it started too, from below, unless a move stopped short of its
//! target, as a halt stops one: then the stage is left where it stopped.

use crate::scope::Scope;
use crate::search::{Focus, Pass, Probe, search};
use crate::settings::{AutofocusSettings, MOST_RANGE_UM, MOST_TAKE_UP_UM, Mode, VERSION};
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::job::JobResult;
use tetera_ext_api::ui::panel::{Button, Group, Input, Number, Select};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor, parse};
use tetera_imaging::focus::Measure;

/// The workflow's id: P3.05 and P3.10 run it by it, and the smart stack between attempts.
pub const ID: &str = "autofocus";

/// What it does, in a line.
const BLURB: &str = "Moves the stage through z to where the camera's frames are sharpest";

/// The workflow `autofocus`.
pub(crate) struct Autofocus {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl Autofocus {
    /// `autofocus`, its settings at [`VERSION`].
    pub(crate) fn new() -> Result<Self> {
        let settings = Settings::typed::<AutofocusSettings>(VERSION)?;
        let descriptor =
            WorkflowDescriptor::new(ID, "Autofocus", Category::Focus, settings.schema().clone())
                .blurb(BLURB)
                .panel(panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for Autofocus {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<AutofocusSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: AutofocusSettings = parse(settings)?;
        settings.check()?;
        ctx.check()?;
        let mut scope = Scope::new(ctx, settings.measure)?;
        let focus = focused(&mut scope, &settings)?;
        let z = focus.found()?;
        let summary = format!(
            "In focus at {z:.2} µm, {:+.2} µm from where it started",
            z - focus.start_um
        );
        let output = serde_json::to_value(&focus)
            .map_err(|e| Error::internal(format!("autofocus's result as JSON: {e}")))?;
        Ok(JobResult::summary(summary).with_output(output))
    }
}

/// The search from where `scope`'s stage is, as `settings` say: the stage put back where it
/// started if it fails, and what it found said to the log. No focus is a [`Focus`] without
/// one, the stage back at its start.
pub(crate) fn focused(scope: &mut Scope, settings: &AutofocusSettings) -> Result<Focus> {
    let start = scope.z()?;
    let travel = scope.travel();
    let found = search(scope, settings, travel);
    let ctx = scope.ctx();
    match &found {
        Ok(focus) => ctx.info(said(focus, settings)),
        Err(e) => {
            ctx.warn(format!("autofocus from {start:.2} µm failed: {e}"));
            scope.put_back(start, settings.take_up_um, e);
        }
    }
    found
}

/// What a search found, in a line for the log.
fn said(focus: &Focus, settings: &AutofocusSettings) -> String {
    let how = match focus.mode {
        Mode::Fast => "sweeping",
        Mode::Looping => "by steps",
    };
    let fallen = match (settings.mode, focus.mode) {
        (Mode::Fast, Mode::Looping) => ", as the camera doesn't stream",
        _ => "",
    };
    let (coarse, fine) = (focus.of(Pass::Coarse).len(), focus.of(Pass::Fine).len());
    let found = match (focus.z_um, &focus.why_not) {
        (Some(z), _) => format!("in focus at {z:.2} µm"),
        (None, why) => format!("no focus, {}", why.as_deref().unwrap_or("none found")),
    };
    format!(
        "autofocus {how}{fallen} from {:.2} µm by the {}: {coarse} coarse and {fine} fine \
         frames, rising {:.1} %; {found}",
        focus.start_um,
        settings.measure.name().replace('_', " "),
        focus.rise * 100.0
    )
}

/// The measures, as a panel offers them.
pub(crate) fn measures() -> [(&'static str, &'static str); 4] {
    let label = |m: Measure| match m {
        Measure::Brenner => "Brenner's gradient",
        Measure::LaplacianVariance => "Laplacian's variance",
        Measure::NormalisedVariance => "Normalised variance",
        Measure::Tenengrad => "Tenengrad",
    };
    Measure::ALL.map(|m| (label(m), m.name()))
}

/// Its panel: how it searches, how far and how finely, and a button to run it.
fn panel() -> Panel {
    let most = MOST_RANGE_UM;
    Panel::new(vec![
        Select::new("mode", "Search", [("Sweep", "fast"), ("Steps", "looping")])
            .help("A sweep while the camera streams is quicker; steps take a still frame at each")
            .into(),
        Number::new("range_um", "Range")
            .unit("µm")
            .range(0.1, most)
            .step(1.0)
            .help("How far it searches, centred on where the stage is")
            .into(),
        Group::section(
            "More",
            vec![
                Number::new("step_um", "Step")
                    .unit("µm")
                    .range(0.05, most)
                    .step(0.5)
                    .into(),
                Number::new("fine_range_um", "Fine range")
                    .unit("µm")
                    .range(0.05, most)
                    .step(1.0)
                    .into(),
                Number::new("fine_step_um", "Fine step")
                    .unit("µm")
                    .range(0.05, most)
                    .step(0.1)
                    .into(),
                Number::new("take_up_um", "Take-up")
                    .unit("µm")
                    .range(0.0, MOST_TAKE_UP_UM)
                    .step(1.0)
                    .help("How far below each position the stage goes first, past its play")
                    .into(),
                Select::new("measure", "Sharpness", measures()).into(),
            ],
        )
        .fold(tetera_ext_api::ui::panel::Fold::Closed)
        .into(),
        Button::new("run", "Autofocus").into(),
    ])
}
