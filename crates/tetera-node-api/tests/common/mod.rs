//! Toy nodes, a catalog of them, a fake GPU, and a small engine that runs a checked recipe:
//! what the tests build on, through the crate's public API alone.

#![allow(dead_code, missing_docs)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tetera_core::{Error, Result};
use tetera_node_api::node::{parameters, wrong_at};
use tetera_node_api::{
    AnyImage, Backends, Channels, Checked, Context, Descriptor, DeviceBuffer, DeviceValue, Gpu,
    Image, NoParameters, Node, PortSpec, PortType, Recipe, SampleType, Source, Step, Table, Value,
    Version,
};

pub fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

/// What prepares a toy's step from its parameters.
type Prepare = Box<dyn Fn(&serde_json::Value) -> Result<Box<dyn Step>> + Send + Sync>;

/// What the toy `add` nodes write each sum to, shared with the test.
pub type Log = Arc<Mutex<Vec<f64>>>;

/// A node made of its descriptor and a function that prepares its step.
pub struct Toy {
    descriptor: Descriptor,
    prepare: Prepare,
}

impl Node for Toy {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    fn prepare(&self, parameters: &serde_json::Value) -> Result<Box<dyn Step>> {
        (self.prepare)(parameters)
    }
}

/// A step made of a function.
struct Run<F>(F);

impl<F> Step for Run<F>
where
    F: FnMut(&Context<'_>, &[&Value]) -> Result<Vec<Value>> + Send,
{
    fn run(&mut self, context: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        (self.0)(context, inputs)
    }
}

/// A step that runs `f`.
pub fn step<F>(f: F) -> Box<dyn Step>
where
    F: FnMut(&Context<'_>, &[&Value]) -> Result<Vec<Value>> + Send + 'static,
{
    Box::new(Run(f))
}

pub fn toy<F>(descriptor: Descriptor, prepare: F) -> Arc<dyn Node>
where
    F: Fn(&serde_json::Value) -> Result<Box<dyn Step>> + Send + Sync + 'static,
{
    descriptor.check().unwrap();
    Arc::new(Toy {
        descriptor,
        prepare: Box::new(prepare),
    })
}

fn scalar(name: &'static str) -> PortSpec {
    PortSpec::new(name, PortType::Scalar, "A number.")
}

fn image(name: &'static str) -> PortSpec {
    PortSpec::new(name, PortType::ANY_IMAGE, "An image.")
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Offset {
    /// Added to the sum.
    #[serde(default)]
    pub offset: f64,
}

/// `toy.add` at `v`: `a + b + offset`, each sum it makes logged.
pub fn add(v: &str, log: Log) -> Arc<dyn Node> {
    let d = Descriptor::new("toy.add", version(v), "Adds two numbers.")
        .input(scalar("a"))
        .input(scalar("b"))
        .output(scalar("sum"))
        .parameters::<Offset>()
        .live();
    toy(d, move |p| {
        let Offset { offset } = parameters(p)?;
        let log = log.clone();
        Ok(step(move |_, inputs| {
            let [Value::Scalar(a), Value::Scalar(b)] = inputs else {
                return Err(Error::internal("add takes two scalars"));
            };
            let sum = a + b + offset;
            log.lock().unwrap().push(sum);
            Ok(vec![Value::Scalar(sum)])
        }))
    })
}

/// `toy.count`: how many times its step has run, kept from run to run.
pub fn count() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.count", version("1.0.0"), "Counts its runs.")
        .input(scalar("tick"))
        .output(scalar("runs"))
        .stateful()
        .live();
    toy(d, |p| {
        let NoParameters {} = parameters(p)?;
        let mut runs = 0.0;
        Ok(step(move |_, _| {
            runs += 1.0;
            Ok(vec![Value::Scalar(runs)])
        }))
    })
}

/// `toy.invert`: an image of bytes, each sample `255 - it`, on the CPU or the fake GPU.
pub fn invert() -> Arc<dyn Node> {
    let bytes = PortType::Image {
        channels: None,
        sample: Some(SampleType::U8),
    };
    let d = Descriptor::new("toy.invert", version("1.0.0"), "Inverts an image of bytes.")
        .input(PortSpec::new("image", bytes, "An image of bytes."))
        .output(PortSpec::new("image", bytes, "It, inverted.").following("image"))
        .backends(Backends::Both)
        .live();
    toy(d, |p| {
        let NoParameters {} = parameters(p)?;
        Ok(step(|context, inputs| {
            let inverted = |image: &Image<u8>| {
                let mut out = image.clone();
                for y in 0..out.height() {
                    out.row_mut(y).iter_mut().for_each(|s| *s = 255 - *s);
                }
                out
            };
            match (context.gpu(), inputs) {
                (None, [Value::Image(AnyImage::U8(image))]) => Ok(vec![inverted(image).into()]),
                (Some(gpu), [Value::Device(on_gpu)]) => {
                    // A real step launches a kernel; the fake GPU's buffer holds the image.
                    let held = on_gpu.buffer_as::<Held>().expect("the fake GPU's buffer");
                    let Value::Image(AnyImage::U8(image)) = &held.0 else {
                        return Err(Error::internal("an image of bytes"));
                    };
                    let out = gpu.upload(&Value::from(inverted(image)))?;
                    Ok(vec![out.into()])
                }
                _ => Err(Error::internal("invert takes an image where it runs")),
            }
        }))
    })
}

/// `toy.mean`: an image's mean sample, and its size as a table.
pub fn mean() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.mean", version("1.0.0"), "Measures an image.")
        .input(image("image"))
        .output(scalar("mean"))
        .output(PortSpec::new(
            "size",
            PortType::Table,
            "Its width and height.",
        ))
        .live();
    toy(d, |p| {
        let NoParameters {} = parameters(p)?;
        Ok(step(|_, inputs| {
            let [Value::Image(AnyImage::U8(image))] = inputs else {
                return Err(Error::internal("mean takes an image of bytes"));
            };
            let samples: Vec<f64> = image.rows().flatten().map(|&s| f64::from(s)).collect();
            let mean = samples.iter().sum::<f64>() / samples.len() as f64;
            let mut size = Table::new();
            size.insert("width".into(), image.width().into());
            size.insert("height".into(), image.height().into());
            Ok(vec![Value::Scalar(mean), Value::Table(size)])
        }))
    })
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Levels {
    /// The black level.
    pub black: u16,
    /// The white level, above the black.
    #[schemars(range(min = 1))]
    pub white: u16,
    /// The curve.
    #[serde(default)]
    pub curve: Curve,
}

/// A curve.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    /// Straight.
    #[default]
    Linear,
    /// sRGB's.
    Srgb,
}

/// `toy.levels`: takes black and white levels, the white above the black, and passes its
/// image on.
pub fn levels() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.levels", version("1.0.0"), "Sets levels.")
        .input(image("image"))
        .output(image("image").following("image"))
        .parameters::<Levels>()
        .live();
    toy(d, |p| {
        let levels: Levels = parameters(p)?;
        if levels.white <= levels.black {
            return Err(wrong_at(
                "/white",
                "the white level must be above the black",
            ));
        }
        Ok(step(|_, inputs| Ok(vec![inputs[0].clone()])))
    })
}

/// `toy.deconvolve`: on a GPU alone, and too slow to run live.
pub fn deconvolve() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.deconvolve", version("1.0.0"), "Sharpens an image.")
        .input(image("image"))
        .output(image("image").following("image"))
        .backends(Backends::Gpu);
    toy(d, |_| Ok(step(|_, i| Ok(vec![i[0].clone()]))))
}

/// `toy.liar`: says it gives a scalar, and gives a table.
pub fn liar() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.liar", version("1.0.0"), "Lies.").output(scalar("out"));
    toy(d, |_| Ok(step(|_, _| Ok(vec![Value::Table(Table::new())]))))
}

/// Every toy node, `toy.add` in three versions, and the sums `toy.add` makes.
pub fn catalog() -> (Vec<Arc<dyn Node>>, Log) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let nodes = vec![
        add("1.0.0", log.clone()),
        add("1.2.0", log.clone()),
        add("2.0.0", log.clone()),
        count(),
        invert(),
        mean(),
        levels(),
        deconvolve(),
        liar(),
    ];
    (nodes, log)
}

pub fn recipe(text: &str) -> Recipe {
    Recipe::from_json(text).unwrap()
}

/// A fake GPU's buffer: the host value it holds.
#[derive(Debug)]
pub struct Held(pub Value);

impl DeviceBuffer for Held {
    fn device(&self) -> &str {
        "fake:0"
    }

    fn bytes(&self) -> usize {
        let raster = self.0.raster().expect("a raster");
        raster.row_bytes() * raster.height as usize
    }
}

/// A GPU in host memory, counting what it copies.
#[derive(Debug, Default)]
pub struct FakeGpu {
    pub uploads: Mutex<u32>,
    pub downloads: Mutex<u32>,
}

impl Gpu for FakeGpu {
    fn name(&self) -> &str {
        "fake:0"
    }

    fn upload(&self, value: &Value) -> Result<DeviceValue> {
        let raster = value
            .raster()
            .filter(|_| !value.on_gpu())
            .ok_or_else(|| Error::invalid_argument("only a raster on the host goes up"))?;
        *self.uploads.lock().unwrap() += 1;
        DeviceValue::new(raster, raster.row_bytes(), Arc::new(Held(value.clone())))
    }

    fn download(&self, value: &DeviceValue) -> Result<Value> {
        *self.downloads.lock().unwrap() += 1;
        let held = value
            .buffer_as::<Held>()
            .ok_or_else(|| Error::internal("not mine"))?;
        Ok(held.0.clone())
    }
}

/// A checked recipe run once on `inputs`, by name: each node in order, fed from its
/// sources, its values moved to the GPU and back where its node runs. What the engine
/// (P1.08) does, without its live runs, residency planning or timing.
pub fn run(
    checked: &mut Checked,
    gpu: Option<&dyn Gpu>,
    inputs: &BTreeMap<&str, Value>,
) -> Result<BTreeMap<String, Value>> {
    let given: Vec<Value> = checked
        .inputs
        .iter()
        .map(|(name, _)| inputs[name.as_str()].clone())
        .collect();
    let mut made: Vec<Vec<Value>> = Vec::new();
    for node in &mut checked.nodes {
        let on_gpu = gpu.filter(|_| node.descriptor.backends.gpu());
        let context = on_gpu.map_or_else(Context::cpu, Context::on_gpu);
        let mut values = Vec::new();
        for source in &node.sources {
            let value = match source {
                Source::Input(k) => &given[*k],
                Source::Output { node, port } => &made[*node][*port],
            };
            values.push(match (on_gpu, value) {
                (Some(gpu), v) if v.raster().is_some() && !v.on_gpu() => gpu.upload(v)?.into(),
                (None, Value::Device(d)) => gpu.expect("a value on a GPU").download(d)?,
                (_, v) => v.clone(),
            });
        }
        let refs: Vec<&Value> = values.iter().collect();
        made.push(node.step.run(&context, &refs)?);
    }
    let outputs = checked.outputs.iter();
    Ok(outputs
        .map(|o| (o.name.clone(), made[o.node][o.port].clone()))
        .collect())
}

pub fn bytes(width: u32, height: u32, samples: Vec<u8>) -> Value {
    Image::new(width, height, Channels::One, samples)
        .unwrap()
        .into()
}
