//! What the acquisition's tests share: an engine whose test nodes stand in for P1.14's
//! preview recipe, a fake camera streaming on a manual clock into an acquisition, and the
//! clock stepped a millisecond at a time, each step waited out until every thread has done
//! all it can.

#![allow(dead_code)]

use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_acquire::{Acquisition, Preview, Session, Shape};
use tetera_compute::Compute;
use tetera_core::{Clock, Error, ManualClock, MonoTime, Result};
use tetera_ext_api::{About, Registrar, extension};
use tetera_hal::camera::Camera;
use tetera_hal::fake::camera::FakeCamera;
use tetera_node_api::node::parameters;
use tetera_node_api::{
    Backends, Channels, Context, Descriptor, Encoded, Encoding, Gpu, Node, PortSpec, PortType,
    Recipe, SampleType, Step, Value, Version,
};
use tetera_pipeline::Engine;

/// How long a test waits for a thread, in the host's time, before it fails.
pub const SAFETY: Duration = Duration::from_secs(30);

/// `n` ms after the clock's start.
pub fn ms(n: u64) -> MonoTime {
    MonoTime::from_duration(Duration::from_millis(n))
}

/// What the test's JPEG node is made for: its recipe's shape.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Made {
    width: u32,
    height: u32,
    bin: u32,
    quality: u8,
}

/// A node that stands in for P1.14's: it takes the region and gives a "JPEG" saying what it
/// was made for, and the region's size. It runs on the CPU or a GPU, so that on one, the
/// region is uploaded within the session's budget.
struct FakeJpeg {
    descriptor: Descriptor,
}

impl Node for FakeJpeg {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    fn prepare(&self, p: &serde_json::Value) -> Result<Box<dyn Step>> {
        Ok(Box::new(Encode(parameters(p)?)))
    }
}

struct Encode(Made);

impl Step for Encode {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let region = (inputs[0].raster()).ok_or_else(|| Error::invalid_argument("a raster"))?;
        let Made {
            width,
            height,
            bin,
            quality,
        } = self.0;
        let says = format!(
            "{width}x{height} bin {bin} q{quality} of {}x{}",
            region.width, region.height
        );
        Ok(vec![Encoded::new(Encoding::Jpeg, says.into_bytes()).into()])
    }
}

/// The test's JPEG node `id`, of a region of the type `input`.
fn fake_jpeg(id: &'static str, input: PortType) -> Arc<dyn Node> {
    let jpeg = PortType::Encoded {
        format: Encoding::Jpeg,
    };
    let descriptor = Descriptor::new(id, Version::new(1, 0, 0), "Says what it was made for.")
        .input(PortSpec::new("region", input, "The frame's region."))
        .output(PortSpec::new(
            "jpeg",
            jpeg,
            "What it was made for, as words.",
        ))
        .parameters::<Made>()
        .backends(Backends::Both)
        .live();
    Arc::new(FakeJpeg { descriptor })
}

/// What a fake JPEG says.
pub fn says(jpeg: &Encoded) -> String {
    String::from_utf8(jpeg.bytes().to_vec()).unwrap()
}

/// The test's nodes: `test.jpeg`, of a raw mosaic, and `test.grey.jpeg`, of a grey 16-bit
/// image.
fn nodes() -> Registrar {
    let nodes = [
        fake_jpeg("test.jpeg", PortType::Raw),
        fake_jpeg(
            "test.grey.jpeg",
            PortType::image(Channels::One, SampleType::U16),
        ),
    ];
    let mut registrar = Registrar::new();
    let about = About::new(
        "test.acquire",
        "The acquisition's tests",
        Version::new(1, 0, 0),
    );
    let install = move |r: &mut Registrar| nodes.iter().try_for_each(|n| r.node(n.clone()));
    registrar
        .install(&extension::from_fn(about, install))
        .unwrap();
    registrar
}

/// An engine with the test's nodes, on the CPU, or on `gpu` where a node may run there.
pub fn engine(gpu: Option<Arc<dyn Gpu>>) -> Arc<Engine> {
    let compute = Arc::new(Compute::cpu_only().unwrap());
    Arc::new(Engine::new(nodes().nodes().clone(), compute).with_gpu(gpu))
}

/// A recipe for `shape` of the one node `node`, its region of the type `input`, with `jpegs`
/// outputs, each the node's JPEG.
pub fn recipe_of(node: &str, input: PortType, shape: &Shape, jpegs: usize) -> Result<Recipe> {
    let outputs: serde_json::Map<_, _> = (0..jpegs)
        .map(|i| (format!("jpeg{i}"), "jpeg.jpeg".into()))
        .collect();
    let json = serde_json::json!({
        "name": "test preview",
        "inputs": { "region": input },
        "nodes": [{
            "id": "jpeg",
            "node": node,
            "parameters": {
                "width": shape.size.0,
                "height": shape.size.1,
                "bin": shape.bin,
                "quality": shape.quality,
            },
            "inputs": { "region": "region" },
        }],
        "outputs": outputs,
    });
    Recipe::from_json(&json.to_string())
}

/// The test's preview recipe, for P1.14's: the region's raw mosaic to its fake JPEG.
pub fn preview_recipe(shape: &Shape) -> Result<Recipe> {
    recipe_of("test.jpeg", PortType::Raw, shape, 1)
}

/// The previews a session delivers, kept, with the clock's time at each.
pub type Kept = Arc<Mutex<Vec<(MonoTime, Preview)>>>;

/// A `deliver` that keeps each preview, timed on `clock`.
pub fn keep(clock: &ManualClock) -> (Kept, impl FnMut(Preview) + Send + 'static) {
    let kept = Kept::default();
    let (into, clock) = (kept.clone(), clock.clone());
    (kept, move |p| into.lock().unwrap().push((clock.now(), p)))
}

/// A fake camera streaming on a manual clock into an acquisition with the test's recipe.
pub struct Rig {
    pub clock: ManualClock,
    pub camera: Arc<FakeCamera>,
    pub acquisition: Acquisition,
}

impl Rig {
    /// The fake camera, as fast as it goes at `max_fps` with an exposure of `exposure` ms,
    /// or its default, its frames into the acquisition from the clock's start, on an
    /// engine of the test's nodes on the CPU, with the test's recipe.
    pub fn new(max_fps: f64, exposure: Option<u64>) -> Rig {
        Rig::on(engine(None), max_fps, exposure)
    }

    /// The same on `engine`.
    pub fn on(engine: Arc<Engine>, max_fps: f64, exposure: Option<u64>) -> Rig {
        let rig = Rig::bare(engine, max_fps, exposure);
        rig.acquisition.set_preview_recipe(preview_recipe);
        rig
    }

    /// The same with no recipe set.
    pub fn bare(engine: Arc<Engine>, max_fps: f64, exposure: Option<u64>) -> Rig {
        let clock = ManualClock::default();
        let time: Arc<dyn Clock> = Arc::new(clock.clone());
        let camera = Arc::new(FakeCamera::new(time.clone(), max_fps));
        if let Some(exposure) = exposure {
            let mut config = camera.config();
            config.exposure = Duration::from_millis(exposure);
            camera.configure(&config).unwrap();
        }
        let acquisition = Acquisition::start(Some(camera.clone()), engine, time).unwrap();
        Rig {
            clock,
            camera,
            acquisition,
        }
    }

    /// Waits until each of `sessions` waits with nothing to do, and the clock counts their
    /// waits, the camera's stream's and `others` more.
    pub fn settle(&self, sessions: &[&Session], others: usize) {
        let n = usize::from(self.acquisition.is_streaming()) + sessions.len() + others;
        loop {
            assert!(
                self.clock.wait_for_waiters(n, SAFETY),
                "{n} waits on the clock, not {}",
                self.clock.waiting()
            );
            if sessions.iter().all(|s| s.is_waiting()) && self.clock.waiting() == n {
                return;
            }
            std::thread::yield_now();
        }
    }

    /// The clock stepped a millisecond at a time to `t`, each step settled.
    pub fn run_to(&self, t: MonoTime, sessions: &[&Session]) {
        self.run_with(t, sessions, 0);
    }

    /// The same, with `others` more waits on the clock throughout.
    pub fn run_with(&self, t: MonoTime, sessions: &[&Session], others: usize) {
        self.settle(sessions, others);
        while self.clock.now() < t {
            self.clock.advance(Duration::from_millis(1));
            self.settle(sessions, others);
        }
    }
}
