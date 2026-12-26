//! `ext-hello`: an extension of Tetera3, as a library that the server loads. It is written
//! against `tetera-ext-api`, and `tetera-ext-sdk` exports it (docs/extensions/README.md).
//!
//! - **The node `samples.hello`** multiplies each sample of an image by a gain. It is quick, so it
//!   may run on every frame of the live view.
//! - **The workflow `samples_hello`** takes frames along x from where the stage is, a step
//!   apart, into a dataset, and goes back: the preview's newest at each step while the
//!   camera streams for the live view, or else one snapped. Its Thing is
//!   `/api/v1/samples_hello`; the app shows its settings in its panel, each with its unit.
//!
//! Made by `tetera-kit new rust org.tetera.samples.hello`.

use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tetera_ext_api::data::FrameShape;
use tetera_ext_api::node::node::{parameters, wrong_at};
use tetera_ext_api::node::{self, AnyImage, Image, PortSpec, PortType, Sample, Value};
use tetera_ext_api::prelude::*;
use tetera_ext_api::schemars::JsonSchema;
use tetera_ext_api::serde::{Deserialize, Serialize};
use tetera_ext_api::serde_json;
use tetera_ext_api::ui::{Button, Integer, Number};

/// The extension's ID, as its manifest gives it.
pub const ID: &str = "org.tetera.samples.hello";

/// Its name, for people.
pub const NAME: &str = "Hello";

/// Its version, as its manifest gives it: the server loads the library only if they agree.
pub const VERSION: Version = Version::new(0, 1, 0);

/// The node's ID: lower-case words joined by dots.
pub const NODE: &str = "samples.hello";

/// The workflow's ID, which names its Thing, its jobs and its settings.
pub const WORKFLOW: &str = "samples_hello";

/// How long a run waits for the stage to settle, and for a frame.
const WAIT: Duration = Duration::from_secs(10);

/// Registers what the extension provides, as its manifest lists it: the node and the
/// workflow.
pub fn register(r: &mut Registrar) -> Result<()> {
    tetera_ext_sdk::log::info!("{ID} registers {NODE} and {WORKFLOW}");
    r.node(Arc::new(Gain))?;
    r.workflow(Arc::new(Walk::new()?))
}

tetera_ext_sdk::export!(About::new(ID, NAME, VERSION), register);

/// The node's parameters, which its users set, and their defaults.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", default, deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
pub struct GainParameters {
    /// What each sample is multiplied by, from 0. A product past the samples' largest value
    /// is the largest.
    #[schemars(range(min = 0.0, max = 1000.0))]
    pub gain: f64,
}

impl Default for GainParameters {
    fn default() -> Self {
        Self { gain: 2.0 }
    }
}

/// The node: each sample of an image, multiplied by a gain.
#[derive(Debug, Clone, Copy)]
pub struct Gain;

static DESCRIPTOR: LazyLock<NodeDescriptor> = LazyLock::new(|| {
    let summary = "Multiplies each sample of an image by a gain.";
    NodeDescriptor::new(NODE, Version::new(1, 0, 0), summary)
        .input(PortSpec::new(
            "image",
            PortType::ANY_IMAGE,
            "An image, of u8, u16 or f32 samples.",
        ))
        .output(
            PortSpec::new(
                "image",
                PortType::ANY_IMAGE,
                "It multiplied, its channels and its samples' type kept.",
            )
            .following("image"),
        )
        .parameters::<GainParameters>()
        // Quick, so it may run on every frame of the live view.
        .live()
});

impl Node for Gain {
    fn descriptor(&self) -> &NodeDescriptor {
        &DESCRIPTOR
    }

    /// Checks the parameters, once, before any image comes.
    fn prepare(&self, given: &serde_json::Value) -> Result<Box<dyn Step>> {
        let GainParameters { gain } = parameters(given)?;
        if !(gain.is_finite() && gain >= 0.0) {
            let why = format!("a gain is a number from 0, not {gain}");
            return Err(wrong_at("/gain", why));
        }
        Ok(Box::new(Multiplying { gain }))
    }
}

/// The node, prepared with its gain.
struct Multiplying {
    gain: f64,
}

impl Step for Multiplying {
    /// Runs on one image.
    fn run(&mut self, _: &node::Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Image(image)] = inputs else {
            // The checks before a step runs give it one image, its input's.
            return Err(Error::internal(format!(
                "{NODE} was given other than one image"
            )));
        };
        let gain = self.gain;
        // A float `as` an integer saturates: a product past the largest is the largest.
        let out: AnyImage = match image {
            AnyImage::U8(image) => times(image, |v| (f64::from(v) * gain).round() as u8)?.into(),
            AnyImage::U16(image) => times(image, |v| (f64::from(v) * gain).round() as u16)?.into(),
            AnyImage::F32(image) => times(image, |v| v * gain as f32)?.into(),
        };
        Ok(vec![Value::Image(out)])
    }
}

/// `image` with `multiplied` of each of its samples, its rows packed.
fn times<T: Sample>(image: &Image<T>, multiplied: impl Fn(T) -> T) -> Result<Image<T>> {
    let row = image.width() as usize * image.channels().count();
    let mut samples = Vec::with_capacity(row * image.height() as usize);
    for row in image.rows() {
        samples.extend(row.iter().map(|&v| multiplied(v)));
    }
    Image::new(image.width(), image.height(), image.channels(), samples)
}

/// The workflow's settings, at version 1: how many frames, and how far apart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", default, deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
pub struct WalkSettings {
    /// How many frames it takes, the first where the stage is.
    #[schemars(range(min = 1, max = 100))]
    pub frames: u32,
    /// How far apart they are along x, in µm: the panel gives the unit, as the schema of a
    /// library's settings has none.
    #[schemars(range(min = -10000.0, max = 10000.0))]
    pub step_um: f64,
}

impl Default for WalkSettings {
    fn default() -> Self {
        Self {
            frames: 5,
            step_um: 100.0,
        }
    }
}

/// What a run gives back: the dataset it wrote, and how many frames it holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "tetera_ext_api::serde")]
pub struct WalkOutput {
    /// The dataset's ID.
    pub dataset: String,
    /// How many frames it holds.
    pub frames: u64,
}

/// The workflow: frames along x from where the stage is, into a dataset; then back there.
pub struct Walk {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl Walk {
    /// The workflow, its settings' schema made from [`WalkSettings`].
    pub fn new() -> Result<Self> {
        let settings = Settings::typed::<WalkSettings>(1)?;
        let panel = Panel::new(vec![
            Integer::new("frames", "Frames").range(1, 100).into(),
            Number::new("step_um", "Step").unit("µm").into(),
            Button::new("run", "Walk").into(),
        ]);
        let blurb = "Takes frames along x from where the stage is, into a dataset.";
        let schema = settings.schema().clone();
        let descriptor = WorkflowDescriptor::new(WORKFLOW, NAME, Category::Scan, schema)
            .blurb(blurb)
            .panel(panel);
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for Walk {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Takes a frame at each step, from where the stage is, into a dataset that begins with
    /// the first; then goes back. A run that fails or is cancelled keeps what it took, as
    /// the job's dataset, marked incomplete.
    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let WalkSettings { frames, step_um } = parse(settings)?;
        let stage = ctx.stage()?;
        let start = stage.wait(WAIT, ctx.cancel())?.position;
        let mut writer = None;
        for n in 0..frames {
            ctx.check()?;
            let x = start.x + Um(step_um * f64::from(n));
            stage.move_to(StagePos::new(x, start.y, start.z), None)?;
            stage.wait(WAIT, ctx.cancel())?;
            let frame = exposed(ctx)?;
            let writer = match &mut writer {
                Some(writer) => writer,
                None => {
                    let shape = FrameShape::of(frame.layout());
                    let spec = DatasetSpec::new(NAME, DatasetKind::Scan).with_shape(shape);
                    writer.insert(ctx.begin(spec)?)
                }
            };
            writer.write(&frame, ctx.record(&frame, Place::site(n))?)?;
            let said = Progress::new(format!("Frame {} of {frames}", n + 1));
            ctx.progress(said.with_items(u64::from(n + 1), Some(u64::from(frames))));
        }
        let Some(mut writer) = writer else {
            return Err(Error::invalid_argument("frames: a walk takes one at least"));
        };
        let dataset = writer.finish()?;
        stage.move_to(start, None)?;
        stage.wait(WAIT, ctx.cancel())?;
        let output = WalkOutput {
            dataset: dataset.id.to_string(),
            frames: dataset.frames,
        };
        let summary = format!("Took {} frames along x", output.frames);
        let output = serde_json::to_value(output)
            .map_err(|e| Error::internal(format!("the walk's output as JSON: {e}")))?;
        Ok(JobResult::summary(summary).with_output(output))
    }
}

/// A frame exposed from now: the newest of the preview's while the camera streams, as it does
/// while the app shows its live image, or else one snapped.
fn exposed(ctx: &Context) -> Result<Frame> {
    match ctx.camera()?.is_streaming() {
        true => ctx.latest_frame(ctx.now(), WAIT),
        false => ctx.snap(WAIT),
    }
}

#[cfg(test)]
mod tests;
