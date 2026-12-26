//! A fixture for the ABI's tests (P2.12): the extension `org.example.workflows`, whose
//! workflows run on the instrument, with a panel and a card type, as ABI 1 carries them. It
//! is written against `tetera-ext-api` as an extension built into the server is, and
//! exported as a library with `tetera_ext_sdk::export!`. Each thing shows one thing the
//! boundary must keep:
//!
//! - `walk`: a run on the instrument, which moves the stage its steps in x, snaps a frame
//!   at each into a dataset it writes, says how far it has got, and logs, through its
//!   context and through the server's log. Its settings are checked by their schema and by
//!   its own check, which refuses a walk of no steps; the panel gives the step's unit.
//! - `dwell`: a run that says it waits, and waits an hour on the clock, which only its
//!   cancel ends.
//! - The panel `workflows.walk`, in the view, and the card type `workflows.walks`, of the
//!   walks' datasets.

use std::sync::Arc;
use std::time::Duration;
use tetera_ext_api::data::FrameShape;
use tetera_ext_api::prelude::*;
use tetera_ext_api::schemars::JsonSchema;
use tetera_ext_api::serde::{Deserialize, Serialize};
use tetera_ext_api::ui::{Button, Integer, Number};

/// The extension's ID, as its package's manifest says it.
pub const ID: &str = "org.example.workflows";

/// How long a walk waits for the stage to settle, and for a frame, on the instrument's clock.
const WAIT: Duration = Duration::from_secs(10);

/// Longer than any test runs: a wait only a cancel ends.
const HOUR: Duration = Duration::from_secs(3600);

/// Registers the fixture's workflows, its panel and its card type, saying so in the
/// server's log.
pub fn register(r: &mut Registrar) -> Result<()> {
    tetera_ext_sdk::log::info!("{ID} registers its workflows");
    r.workflow(Arc::new(Walking::new("walk", "Walk", walk)))?;
    r.workflow(Arc::new(Walking::new("dwell", "Dwell", dwell)))?;
    r.panel(panel())?;
    r.card_type(card())
}

tetera_ext_sdk::export!(About::new(ID, "Workflows", Version::new(0, 1, 0)), register);

/// A walk's settings: how many steps, and how far each goes in x.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", default, deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Steps {
    /// How many steps.
    #[schemars(range(min = 0, max = 100))]
    steps: u32,
    /// How far each goes, in µm.
    dx: f64,
}

impl Default for Steps {
    fn default() -> Self {
        Self { steps: 2, dx: 10.0 }
    }
}

/// A workflow of the fixture's: its descriptor and settings, and what it runs.
struct Walking {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    body: fn(&Context, Values) -> Result<JobResult>,
}

impl Walking {
    /// The workflow `id`, titled `title`, with the settings [`Steps`], running `body`.
    fn new(id: &str, title: &str, body: fn(&Context, Values) -> Result<JobResult>) -> Self {
        let settings = Settings::typed::<Steps>(1).expect("the steps' schema");
        let panel = Panel::new(vec![
            Integer::new("steps", "Steps").into(),
            Number::new("dx", "Step").unit("µm").into(),
        ]);
        let descriptor =
            WorkflowDescriptor::new(id, title, Category::Scan, settings.schema().clone())
                .blurb("A fixture's walk along x.")
                .panel(panel);
        Self {
            descriptor,
            settings,
            body,
        }
    }
}

impl Workflow for Walking {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        match settings.get("steps") {
            Some(steps) if steps == 0 => Err(Error::invalid_argument("steps: a walk takes one")),
            _ => Ok(()),
        }
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        (self.body)(ctx, settings)
    }
}

/// Walks the stage its steps in x, snapping a frame at each, into a dataset of the job's.
fn walk(ctx: &Context, settings: Values) -> Result<JobResult> {
    let Steps { steps, dx } = parse(settings)?;
    tetera_ext_sdk::log::info!("{ID} walks {steps} steps");
    let stage = ctx.stage()?;
    let mut writer = None;
    for step in 1..=steps {
        stage.move_by(StagePos::new(Um(dx), Um(0.0), Um(0.0)), None)?;
        stage.wait(WAIT, ctx.cancel())?;
        let frame = ctx.snap(WAIT)?;
        let writer = match &mut writer {
            Some(writer) => writer,
            None => {
                let shape = FrameShape::of(frame.layout());
                let spec = DatasetSpec::new("Walk", DatasetKind::Burst).with_shape(shape);
                writer.insert(ctx.begin(spec)?)
            }
        };
        writer.write(&frame, ctx.record(&frame, Place::burst(step - 1))?)?;
        let progress = Progress::new(format!("step {step} of {steps}"));
        ctx.progress(progress.with_fraction(f64::from(step) / f64::from(steps)));
    }
    if let Some(mut writer) = writer {
        writer.finish()?;
    }
    ctx.info(format!("walked {steps} steps"));
    Ok(JobResult::summary(format!("Walked {steps} steps")))
}

/// Says it waits, and waits an hour on the clock: its cancel ends it.
fn dwell(ctx: &Context, _: Values) -> Result<JobResult> {
    ctx.progress(Progress::new("waiting"));
    ctx.sleep(HOUR)?;
    Ok(JobResult::summary("Dwelt an hour"))
}

/// The fixture's panel: the walk, run from the view.
fn panel() -> PanelEntry {
    let panel = Panel::new(vec![Button::new("run", "Walk").into()]);
    PanelEntry::new("workflows.walk", "Walk", PanelPlace::View, "walk", panel)
}

/// The fixture's card type: a walk's dataset.
fn card() -> CardType {
    let mut card = CardType::standard(DatasetKind::Burst);
    card.name = "workflows.walks".into();
    card.title = "Walks".into();
    card.workflow = Some("walk".into());
    card
}
