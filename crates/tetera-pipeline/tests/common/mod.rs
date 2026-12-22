//! Toy nodes; a fake GPU that counts what it copies and the buffers it holds; and an engine
//! over them, with the glue nodes: what the engine's tests build on, through the crate's
//! public API alone.
#![allow(dead_code, missing_docs)]

use std::any::Any;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::Duration;
use tetera_compute::{Compute, CpuBackend, CudaBackend, CudaBuffer};
use tetera_ext_api::core::{Error, ManualClock, Result};
use tetera_ext_api::{About, Registrar, extension};
use tetera_node_api::node::parameters;
use tetera_node_api::{
    AnyImage, Backends, Channels, Context, Descriptor, DeviceBuffer, DeviceValue, Gpu, Image,
    NoParameters, Node, PortSpec, PortType, Raster, RasterKind, Recipe, SampleType, Step, Table,
    Value, Version,
};
use tetera_pipeline::{Engine, Options};

/// The CPU, shared by every test, as the server shares one.
pub static COMPUTE: LazyLock<Arc<Compute>> =
    LazyLock::new(|| Arc::new(Compute::cpu_only().expect("the CPU")));

/// What prepares a toy's step from its parameters.
type Prepare = Box<dyn Fn(&serde_json::Value) -> Result<Box<dyn Step>> + Send + Sync>;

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

/// A node of `descriptor`, its steps made by `prepare`.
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

pub fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn scalar(name: &'static str) -> PortSpec {
    PortSpec::new(name, PortType::Scalar, "A number.")
}

/// An image of bytes, of any channels.
pub const BYTES: PortType = PortType::Image {
    channels: None,
    sample: Some(SampleType::U8),
};

fn bytes_port(name: &'static str) -> PortSpec {
    PortSpec::new(name, BYTES, "An image of bytes.")
}

/// What the `toy.add` nodes write each sum to, shared with the test.
pub type Log = Arc<Mutex<Vec<f64>>>;

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Offset {
    /// Added to the sum.
    #[serde(default)]
    pub offset: f64,
}

/// `toy.add`: `a + b + offset`, each sum logged; a sum under zero fails.
pub fn add(log: Log) -> Arc<dyn Node> {
    let d = Descriptor::new("toy.add", version("1.0.0"), "Adds two numbers.")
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
            if sum < 0.0 {
                return Err(Error::invalid_argument(format!("a sum under zero: {sum}")));
            }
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

/// The image of bytes in `value`, on the host or on the fake GPU.
pub fn bytes_of(value: &Value) -> Result<&Image<u8>> {
    let value = match value {
        Value::Device(on_gpu) => {
            let held = on_gpu.buffer_as::<Held>();
            &held
                .ok_or_else(|| Error::internal("not on the fake GPU"))?
                .value
        }
        host => host,
    };
    match value {
        Value::Image(AnyImage::U8(image)) => Ok(image),
        other => Err(Error::internal(format!(
            "{} isn't of bytes",
            other.port_type()
        ))),
    }
}

/// `f` applied to every sample of `image`.
pub fn map(image: &Image<u8>, f: impl Fn(u8) -> u8) -> Image<u8> {
    let mut out = image.clone();
    for y in 0..out.height() {
        out.row_mut(y).iter_mut().for_each(|s| *s = f(*s));
    }
    out
}

/// `image` made where `context` runs: on the host, or held by the fake GPU.
pub fn made_where(context: &Context<'_>, image: Image<u8>) -> Value {
    match context.gpu() {
        Some(_) => FakeGpu::of(context).hold(image.into()).into(),
        None => image.into(),
    }
}

/// `toy.invert`: an image of bytes, each sample `255 - it`, on the CPU or the fake GPU.
pub fn invert() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.invert", version("1.0.0"), "Inverts an image of bytes.")
        .input(bytes_port("image"))
        .output(bytes_port("image").following("image"))
        .backends(Backends::Both)
        .live();
    toy(d, |p| {
        let NoParameters {} = parameters(p)?;
        Ok(step(|context, inputs| {
            let image = bytes_of(inputs[0])?;
            Ok(vec![made_where(context, map(image, |s| 255 - s))])
        }))
    })
}

/// `toy.blend`: two images of bytes of one size, each sample their mean, rounded down; on
/// the CPU or the fake GPU.
pub fn blend() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.blend", version("1.0.0"), "Blends two images of bytes.")
        .input(bytes_port("a"))
        .input(bytes_port("b"))
        .output(bytes_port("image").following("a"))
        .backends(Backends::Both)
        .live();
    toy(d, |p| {
        let NoParameters {} = parameters(p)?;
        Ok(step(|context, inputs| {
            let (a, b) = (bytes_of(inputs[0])?, bytes_of(inputs[1])?);
            let samples = (a.rows().flatten().zip(b.rows().flatten()))
                .map(|(&x, &y)| ((u16::from(x) + u16::from(y)) / 2) as u8)
                .collect();
            let blended = Image::new(a.width(), a.height(), a.channels(), samples)?;
            Ok(vec![made_where(context, blended)])
        }))
    })
}

/// `toy.pass`: its image, passed on as it is, on the CPU or a GPU.
pub fn pass() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.pass", version("1.0.0"), "Passes an image on.")
        .input(PortSpec::new("image", PortType::ANY_IMAGE, "An image."))
        .output(PortSpec::new("image", PortType::ANY_IMAGE, "It.").following("image"))
        .backends(Backends::Both)
        .live();
    toy(d, |_| Ok(step(|_, inputs| Ok(vec![inputs[0].clone()]))))
}

/// `toy.mean`: an image of bytes' mean sample, on the CPU.
pub fn mean() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.mean", version("1.0.0"), "Measures an image.")
        .input(bytes_port("image"))
        .output(scalar("mean"))
        .live();
    toy(d, |p| {
        let NoParameters {} = parameters(p)?;
        Ok(step(|_, inputs| {
            let Value::Image(AnyImage::U8(image)) = inputs[0] else {
                return Err(Error::internal("mean takes an image of bytes on the host"));
            };
            let samples: Vec<f64> = image.rows().flatten().map(|&s| f64::from(s)).collect();
            Ok(vec![Value::Scalar(
                samples.iter().sum::<f64>() / samples.len() as f64,
            )])
        }))
    })
}

/// `toy.census`: how many buffers the fake GPU holds as it runs there, its input's among
/// them; on the CPU, none.
pub fn census() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.census", version("1.0.0"), "Counts the GPU's buffers.")
        .input(bytes_port("image"))
        .output(scalar("buffers"))
        .backends(Backends::Both)
        .live();
    toy(d, |_| {
        Ok(step(|context, _| {
            let live = context.gpu().map_or(0, |_| FakeGpu::of(context).live());
            Ok(vec![Value::Scalar(live as f64)])
        }))
    })
}

/// `toy.deconvolve`: on a GPU alone, and too slow to run live; it passes its image on.
pub fn deconvolve() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.deconvolve", version("1.0.0"), "Sharpens an image.")
        .input(PortSpec::new("image", PortType::ANY_IMAGE, "An image."))
        .output(PortSpec::new("image", PortType::ANY_IMAGE, "It.").following("image"))
        .backends(Backends::Gpu);
    toy(d, |_| Ok(step(|_, inputs| Ok(vec![inputs[0].clone()]))))
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Millis {
    /// How long it takes, in milliseconds.
    pub ms: u64,
}

/// `toy.slow`: passes its number on, taking `ms` of `clock`'s time.
pub fn slow(clock: ManualClock) -> Arc<dyn Node> {
    let d = Descriptor::new("toy.slow", version("1.0.0"), "Takes its time.")
        .input(scalar("x"))
        .output(scalar("x"))
        .parameters::<Millis>()
        .live();
    toy(d, move |p| {
        let Millis { ms } = parameters(p)?;
        let clock = clock.clone();
        Ok(step(move |_, inputs| {
            clock.advance(Duration::from_millis(ms));
            Ok(vec![inputs[0].clone()])
        }))
    })
}

/// `toy.liar`: says it gives a scalar, and gives a table.
pub fn liar() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.liar", version("1.0.0"), "Lies.")
        .input(scalar("x"))
        .output(scalar("out"))
        .live();
    toy(d, |_| Ok(step(|_, _| Ok(vec![Value::Table(Table::new())]))))
}

/// `toy.two`: says it gives one scalar, and gives two.
pub fn two() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.two", version("1.0.0"), "Gives too much.")
        .input(scalar("x"))
        .output(scalar("out"))
        .live();
    toy(d, |_| Ok(step(|_, i| Ok(vec![i[0].clone(), i[0].clone()]))))
}

/// `toy.astray`: runs on the CPU or a GPU, and gives its image on the host wherever it runs.
pub fn astray() -> Arc<dyn Node> {
    let d = Descriptor::new(
        "toy.astray",
        version("1.0.0"),
        "Gives its image on the host.",
    )
    .input(bytes_port("image"))
    .output(bytes_port("image").following("image"))
    .backends(Backends::Both);
    toy(d, |_| {
        Ok(step(|_, inputs| {
            Ok(vec![bytes_of(inputs[0])?.clone().into()])
        }))
    })
}

/// `toy.stray`: runs on the CPU or a GPU, and gives its image held by `gpu` wherever it
/// runs.
pub fn stray(gpu: Arc<FakeGpu>) -> Arc<dyn Node> {
    let d = Descriptor::new("toy.stray", version("1.0.0"), "Gives its image on a GPU.")
        .input(bytes_port("image"))
        .output(bytes_port("image").following("image"))
        .backends(Backends::Both);
    toy(d, move |_| {
        let gpu = gpu.clone();
        Ok(step(move |_, inputs| {
            Ok(vec![gpu.hold(inputs[0].clone()).into()])
        }))
    })
}

/// `toy.panic`: panics.
pub fn panics() -> Arc<dyn Node> {
    let d = Descriptor::new("toy.panic", version("1.0.0"), "Panics.")
        .input(scalar("x"))
        .output(scalar("x"))
        .live();
    toy(d, |_| Ok(step(|_, _| panic!("boom"))))
}

/// `toy.cancel`: cancels `token` as it runs, and passes its number on.
pub fn cancels(token: tetera_ext_api::core::Cancel) -> Arc<dyn Node> {
    let d = Descriptor::new("toy.cancel", version("1.0.0"), "Cancels the run.")
        .input(scalar("x"))
        .output(scalar("x"))
        .output(scalar("seen"));
    toy(d, move |_| {
        let token = token.clone();
        Ok(step(move |context, inputs| {
            token.cancel();
            let seen = if context.cancelled() { 1.0 } else { 0.0 };
            Ok(vec![inputs[0].clone(), Value::Scalar(seen)])
        }))
    })
}

/// What a test tells `toy.gate`'s step.
pub type Tokens = Arc<Mutex<mpsc::Receiver<()>>>;

/// `toy.gate`: tells `started` of each frame it takes, waits for a token from the test, and
/// gives the frame plus its held offset; a negative frame fails. A run cancelled while it
/// waits stops.
pub fn gate(tokens: Tokens, started: mpsc::Sender<f64>) -> Arc<dyn Node> {
    let d = Descriptor::new("toy.gate", version("1.0.0"), "Waits for the test.")
        .input(scalar("frame"))
        .input(scalar("offset"))
        .output(scalar("out"))
        .live();
    toy(d, move |_| {
        let (tokens, started) = (tokens.clone(), started.clone());
        Ok(step(move |context, inputs| {
            let [Value::Scalar(frame), Value::Scalar(offset)] = inputs else {
                return Err(Error::internal("gate takes two scalars"));
            };
            let _ = started.send(*frame);
            let tokens = tokens.lock().unwrap();
            // A step that waits looks now and then for its run to be cancelled. A test that
            // never opens the gate, nor cancels it, has it give up after half a minute or
            // so, rather than hang.
            let mut opened = false;
            for _ in 0..6000 {
                match tokens.recv_timeout(Duration::from_millis(5)) {
                    Ok(()) => {
                        opened = true;
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) if context.cancelled() => {
                        return Err(Error::cancelled("the gate was cancelled"));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(Error::internal("the test has gone"));
                    }
                }
            }
            if !opened {
                return Err(Error::internal("the gate was never opened"));
            }
            if *frame < 0.0 {
                return Err(Error::invalid_argument(format!(
                    "frame {frame} is negative"
                )));
            }
            Ok(vec![Value::Scalar(frame + offset)])
        }))
    })
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Scale {
    /// The factor.
    pub scale: f32,
    /// Added after.
    pub offset: f32,
}

/// `toy.scale`: an image of one channel of words to one of floats, each `x × scale +
/// offset`, fused: on the CPU by P1.03's twin, on a CUDA device by its kernel, and on the
/// fake GPU by the twin, its image held there.
pub fn scale(cpu: CpuBackend) -> Arc<dyn Node> {
    let words = PortType::image(Channels::One, SampleType::U16);
    let floats = PortType::image(Channels::One, SampleType::F32);
    let d = Descriptor::new(
        "toy.scale",
        version("1.0.0"),
        "Scales and offsets an image.",
    )
    .input(PortSpec::new("image", words, "Words."))
    .output(PortSpec::new("image", floats, "Floats."))
    .parameters::<Scale>()
    .backends(Backends::Both)
    .live();
    toy(d, move |p| {
        let Scale { scale, offset } = parameters(p)?;
        let cpu = cpu.clone();
        Ok(step(move |context, inputs| {
            let twin = |image: &Image<u16>| -> Result<Image<f32>> {
                let mut out = vec![0.0; image.samples().len()];
                tetera_compute::ops::scale_offset_cpu(
                    &cpu,
                    image.samples(),
                    scale,
                    offset,
                    &mut out,
                )?;
                Image::with_stride(
                    image.width(),
                    image.height(),
                    Channels::One,
                    image.stride(),
                    out,
                )
            };
            match (context.gpu(), inputs[0]) {
                (None, Value::Image(AnyImage::U16(image))) => Ok(vec![twin(image)?.into()]),
                (Some(gpu), Value::Device(on_gpu)) => match CudaBackend::from_gpu(gpu) {
                    Some(cuda) => {
                        let input = CudaBuffer::<u16>::of(on_gpu)?;
                        let mut out = cuda.zeros::<f32>(input.len())?;
                        cuda.scale_offset(input, scale, offset, &mut out)?;
                        let raster = Raster {
                            kind: RasterKind::Image {
                                channels: Channels::One,
                                sample: SampleType::F32,
                            },
                            ..on_gpu.raster()
                        };
                        Ok(vec![out.into_value(raster, on_gpu.pitch() * 2)?.into()])
                    }
                    None => {
                        let Some(Held {
                            value: Value::Image(AnyImage::U16(image)),
                            ..
                        }) = on_gpu.buffer_as::<Held>()
                        else {
                            return Err(Error::internal("words on the fake GPU"));
                        };
                        Ok(vec![FakeGpu::of(context).hold(twin(image)?.into()).into()])
                    }
                },
                _ => Err(Error::internal("scale takes words where it runs")),
            }
        }))
    })
}

/// Every toy node that needs nothing from the test, and `toy.add`'s log.
pub fn toys() -> (Vec<Arc<dyn Node>>, Log) {
    let log = Log::default();
    let nodes = vec![
        add(log.clone()),
        count(),
        invert(),
        blend(),
        pass(),
        mean(),
        census(),
        deconvolve(),
        liar(),
        two(),
        astray(),
        panics(),
        scale(COMPUTE.cpu().clone()),
    ];
    (nodes, log)
}

/// An engine over `nodes`, registered by the extension `test.toys`, and the glue nodes,
/// on the CPU and, if it is given, `gpu`.
pub fn engine(nodes: Vec<Arc<dyn Node>>, gpu: Option<Arc<dyn Gpu>>) -> Engine {
    let mut registrar = Registrar::new();
    let about = About::new("test.toys", "Toy nodes", version("1.0.0"));
    let toys = extension::from_fn(about, move |r| {
        nodes.iter().try_for_each(|n| r.node(n.clone()))
    });
    registrar.install(&toys).unwrap();
    let about = About::new("tetera.pipeline", "The pipeline's glue", version("0.1.0"));
    (registrar.install(&extension::from_fn(about, tetera_pipeline::register))).unwrap();
    Engine::new(registrar.nodes().clone(), COMPUTE.clone()).with_gpu(gpu)
}

pub fn recipe(json: serde_json::Value) -> Recipe {
    Recipe::from_json(&json.to_string()).unwrap()
}

/// Options for batch runs, timed by a clock that stands still.
pub fn batch() -> Options {
    Options::batch(Arc::new(ManualClock::default()))
}

/// Options for live runs, timed by a clock that stands still.
pub fn live() -> Options {
    Options::live(Arc::new(ManualClock::default()))
}

/// Inputs, by name.
pub fn inputs<const N: usize>(named: [(&str, Value); N]) -> BTreeMap<String, Value> {
    named.into_iter().map(|(n, v)| (n.to_owned(), v)).collect()
}

/// A grey image of bytes, `width × height`, its samples `samples`.
pub fn grey(width: u32, height: u32, samples: Vec<u8>) -> Value {
    Image::new(width, height, Channels::One, samples)
        .unwrap()
        .into()
}

/// A fake GPU's buffer: the host value it holds, counted while it lives.
#[derive(Debug)]
pub struct Held {
    pub value: Value,
    device: String,
    live: Arc<AtomicI64>,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}

impl DeviceBuffer for Held {
    fn device(&self) -> &str {
        &self.device
    }

    fn bytes(&self) -> usize {
        let raster = self.value.raster().expect("a raster");
        raster.row_bytes() * raster.height as usize
    }
}

/// A GPU in host memory: it counts the copies it makes and the buffers it holds, and each
/// copy may take time on a manual clock.
#[derive(Debug)]
pub struct FakeGpu {
    name: String,
    uploads: AtomicU32,
    downloads: AtomicU32,
    live: Arc<AtomicI64>,
    copy: Option<(ManualClock, Duration)>,
}

impl FakeGpu {
    pub fn new() -> Arc<FakeGpu> {
        Self::named("fake:0")
    }

    pub fn named(name: &str) -> Arc<FakeGpu> {
        Arc::new(FakeGpu {
            name: name.to_owned(),
            uploads: AtomicU32::new(0),
            downloads: AtomicU32::new(0),
            live: Arc::default(),
            copy: None,
        })
    }

    /// One whose copies each take `copy` of `clock`'s time.
    pub fn timed(clock: ManualClock, copy: Duration) -> Arc<FakeGpu> {
        let mut gpu = Arc::into_inner(Self::new()).expect("one");
        gpu.copy = Some((clock, copy));
        Arc::new(gpu)
    }

    /// The fake GPU a step runs on.
    pub fn of<'a>(context: &Context<'a>) -> &'a FakeGpu {
        let gpu: &'a dyn Gpu = context.gpu().expect("a step on a GPU");
        let any: &'a dyn Any = gpu;
        any.downcast_ref().expect("the fake GPU")
    }

    /// `value`, a raster, held on it: as a step there makes its outputs, not a copy.
    pub fn hold(&self, value: Value) -> DeviceValue {
        let raster = value.raster().expect("a raster");
        self.live.fetch_add(1, Ordering::SeqCst);
        let held = Held {
            value,
            device: self.name.clone(),
            live: self.live.clone(),
        };
        DeviceValue::new(raster, raster.row_bytes(), Arc::new(held)).unwrap()
    }

    /// Its uploads and downloads so far.
    pub fn copies(&self) -> (u32, u32) {
        let load = |n: &AtomicU32| n.load(Ordering::SeqCst);
        (load(&self.uploads), load(&self.downloads))
    }

    /// The buffers it holds now.
    pub fn live(&self) -> i64 {
        self.live.load(Ordering::SeqCst)
    }

    fn tick(&self) {
        if let Some((clock, copy)) = &self.copy {
            clock.advance(*copy);
        }
    }
}

impl Gpu for FakeGpu {
    fn name(&self) -> &str {
        &self.name
    }

    fn upload(&self, value: &Value) -> Result<DeviceValue> {
        if value.raster().is_none() || value.on_gpu() {
            return Err(Error::invalid_argument("only a raster on the host goes up"));
        }
        self.uploads.fetch_add(1, Ordering::SeqCst);
        self.tick();
        Ok(self.hold(value.clone()))
    }

    fn download(&self, value: &DeviceValue) -> Result<Value> {
        let held = (value.buffer_as::<Held>())
            .filter(|held| held.device == self.name)
            .ok_or_else(|| {
                Error::internal(format!(
                    "{} isn't on {}",
                    value.buffer().device(),
                    self.name
                ))
            })?;
        self.downloads.fetch_add(1, Ordering::SeqCst);
        self.tick();
        Ok(held.value.clone())
    }
}

/// `gpu`, as the engine takes it.
pub fn as_gpu(gpu: &Arc<FakeGpu>) -> Option<Arc<dyn Gpu>> {
    Some(gpu.clone())
}
