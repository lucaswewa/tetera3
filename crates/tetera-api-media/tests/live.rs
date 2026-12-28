//! The node in the live view (ADR-0034), served in process as `tests/preview.rs` serves
//! `preview`: over the HAL's fake camera on a manual clock, the stock nodes making the
//! previews on the CPU, and the test's own nodes registered beside them as an extension
//! registers its own, read through P1.16's client. A node that changes the image changes
//! every stream's previews; one that fails is taken out, said, and the live view goes on
//! without it; a slow one lowers a session's rate, the frames that come while it works
//! giving way to the newest, and stalls nothing else; one the live view can't run is
//! refused, and changes nothing; and the choice is kept, and cleared at a start if its node
//! is gone.
//!
//! The camera exposes a frame every 37 ms, the frame `k` from `37 k` ms to `37 (k + 1)`, as
//! in `tests/preview.rs`. A test steps the clock from one frame's end to the next, and
//! waits, after each, until every session waits with nothing to do or is held in the slow
//! node, and the clock counts every wait, so that what each stream has done is exact.

mod common;

use common::{jpeg_size, range};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value as Json, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use teta_wot::prelude::ThingServer;
use teta_wot::server::ServeError;
use tetera_acquire::{Acquisition, Shape};
use tetera_api_core::{API_PREFIX, Host};
use tetera_api_media::{LORES_SIZE, LiveNode, LiveNodeError, LiveNodeInfo, StreamInfo};
use tetera_client::mjpeg::Frames;
use tetera_client::{Client, Thing as Remote};
use tetera_compute::Compute;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Clock, Error, ManualClock, MonoTime, Result};
use tetera_ext_api::extension::{self, About};
use tetera_ext_api::hal::Camera;
use tetera_ext_api::job::FakeJobService;
use tetera_ext_api::node::node::parameters;
use tetera_ext_api::node::{
    AnyImage, Channels, Context, Descriptor, Image, Node, PortSpec, PortType, Sample, SampleType,
    Step, Value,
};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{MemorySettings, OwnerId, SettingsStore, Stored};
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_pipeline::Engine;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// How long a test waits for what it expects, in real time, before it fails: a safety net on
/// a loaded machine, never a measure.
const NET: Duration = Duration::from_secs(30);

/// The fake camera's exposure, and so the time between its frames: 37 ms.
const FRAME: u64 = 37;

/// The fake camera's frame: 640 × 480, which the main stream shows whole.
const FRAME_SIZE: (u32, u32) = (640, 480);

/// The extension the test's nodes are registered by.
const EXTENSION: &str = "org.example.live";

/// `n` ms from the clock's start.
fn ms(n: u64) -> MonoTime {
    MonoTime::from_duration(Duration::from_millis(n))
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the test's nodes are given, and what holds the slow one's runs, shared with the
/// test.
#[derive(Default)]
struct Behaviour {
    /// Each image `test.flat` was given: its type and size.
    seen: Mutex<Vec<(PortType, u32, u32)>>,
    /// The runs of `test.fail`.
    runs: AtomicU64,
    /// The preparations of `test.fail`.
    prepared: AtomicU64,
    /// What holds `test.slow`'s runs.
    gate: Gate,
}

/// What holds the slow node's runs until the test lets them through, or their run is
/// cancelled.
#[derive(Default)]
struct Gate {
    state: Mutex<GateState>,
    changed: Condvar,
}

#[derive(Default)]
struct GateState {
    /// Runs it lets through, still to come.
    through: u64,
    /// Runs held now.
    held: usize,
}

impl Gate {
    /// Holds a run until it is let through: [`ErrorKind::Cancelled`] if its run is cancelled
    /// first. The node is given no more than a flag, so it looks at it now and then.
    fn pass(&self, ctx: &Context<'_>) -> Result<()> {
        let mut state = locked(&self.state);
        state.held += 1;
        self.changed.notify_all();
        let passed = loop {
            if state.through > 0 {
                state.through -= 1;
                break Ok(());
            }
            if ctx.cancelled() {
                break Err(Error::cancelled("the slow node's run was cancelled"));
            }
            let waited = self.changed.wait_timeout(state, Duration::from_millis(1));
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        };
        state.held -= 1;
        self.changed.notify_all();
        passed
    }

    /// Lets the next `n` runs through.
    fn let_through(&self, n: u64) {
        locked(&self.state).through += n;
        self.changed.notify_all();
    }

    /// The runs held now, but for those let through. A run let through is held no longer,
    /// though its thread may not yet have woken to pass: counted as held, `settle` would
    /// take a session as settled before the run had ended, and read its stream too soon.
    fn held(&self) -> usize {
        let state = locked(&self.state);
        let through = usize::try_from(state.through).unwrap_or(usize::MAX);
        state.held.saturating_sub(through)
    }
}

/// An image port.
fn image(name: &'static str) -> PortSpec {
    PortSpec::new(name, PortType::ANY_IMAGE, "The image.")
}

/// A node of the test's, of `id`, taking and giving one image, live.
fn live(id: &'static str, summary: &'static str) -> Descriptor {
    Descriptor::new(id, Version::new(1, 0, 0), summary)
        .input(image("image"))
        .output(image("image").following("image"))
        .live()
}

/// The image given, on the host, or what was given instead.
fn given<'a>(node: &str, inputs: &[&'a Value]) -> Result<&'a AnyImage> {
    match inputs {
        [Value::Image(image)] => Ok(image),
        _ => Err(Error::internal(format!(
            "{node} takes one image on the host"
        ))),
    }
}

/// `test.flat`: every sample of an image set to one value.
struct Flat(Descriptor, Arc<Behaviour>);

/// `test.flat`'s parameters.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FlatParameters {
    /// The value, within the image's samples' range.
    value: u16,
}

impl Node for Flat {
    fn descriptor(&self) -> &Descriptor {
        &self.0
    }

    fn prepare(&self, params: &Json) -> Result<Box<dyn Step>> {
        let p: FlatParameters = parameters(params)?;
        Ok(Box::new(FlatStep(p.value, self.1.clone())))
    }
}

struct FlatStep(u16, Arc<Behaviour>);

/// An image of `image`'s size and channels, every sample `value`.
fn filled<T: Sample>(image: &Image<T>, value: T) -> Result<Value>
where
    AnyImage: From<Image<T>>,
{
    let samples = vec![value; image.samples().len()];
    Ok(Image::new(image.width(), image.height(), image.channels(), samples)?.into())
}

impl Step for FlatStep {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let image = given("test.flat", inputs)?;
        let raster = image.raster();
        let seen = (inputs[0].port_type(), raster.width, raster.height);
        locked(&self.1.seen).push(seen);
        Ok(vec![match image {
            AnyImage::U8(i) => filled(i, u8::try_from(self.0).unwrap_or(u8::MAX))?,
            AnyImage::U16(i) => filled(i, self.0)?,
            AnyImage::F32(i) => filled(i, f32::from(self.0))?,
        }])
    }
}

/// `test.fail`: passes an image on, then fails.
struct Fail(Descriptor, Arc<Behaviour>);

/// `test.fail`'s parameters.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FailParameters {
    /// How many runs pass the image on before every run fails.
    #[serde(default)]
    runs: u64,
    /// Whether it fails as it is prepared, from its second preparation: a choice's check
    /// prepares it once, and a session's plan again.
    #[serde(default)]
    as_prepared: bool,
}

impl Node for Fail {
    fn descriptor(&self) -> &Descriptor {
        &self.0
    }

    fn prepare(&self, params: &Json) -> Result<Box<dyn Step>> {
        let p: FailParameters = parameters(params)?;
        let prepared = self.1.prepared.fetch_add(1, Ordering::SeqCst) + 1;
        if p.as_prepared && prepared > 1 {
            return Err(Error::internal("the test's node won't be prepared again"));
        }
        Ok(Box::new(FailStep(p.runs, self.1.clone())))
    }
}

struct FailStep(u64, Arc<Behaviour>);

impl Step for FailStep {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        given("test.fail", inputs)?;
        let run = self.1.runs.fetch_add(1, Ordering::SeqCst) + 1;
        if run > self.0 {
            return Err(Error::internal("the test's node fails, as it was told to"));
        }
        Ok(vec![inputs[0].clone()])
    }
}

/// `test.slow`: passes an image on once the test lets it, or fails then.
struct Slow(Descriptor, Arc<Behaviour>);

/// `test.slow`'s parameters.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SlowParameters {
    /// Whether a run let through fails, rather than passing its image on.
    #[serde(default)]
    fails: bool,
}

impl Node for Slow {
    fn descriptor(&self) -> &Descriptor {
        &self.0
    }

    fn prepare(&self, params: &Json) -> Result<Box<dyn Step>> {
        let p: SlowParameters = parameters(params)?;
        Ok(Box::new(SlowStep(p.fails, self.1.clone())))
    }
}

struct SlowStep(bool, Arc<Behaviour>);

impl Step for SlowStep {
    fn run(&mut self, ctx: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        given("test.slow", inputs)?;
        self.1.gate.pass(ctx)?;
        if self.0 {
            return Err(Error::internal(
                "the slow node fails, once it is let through",
            ));
        }
        Ok(vec![inputs[0].clone()])
    }
}

/// A node of the test's the live view refuses, or whose types don't fit: it passes its
/// first input on.
struct Other(Descriptor);

impl Node for Other {
    fn descriptor(&self) -> &Descriptor {
        &self.0
    }

    fn prepare(&self, _: &Json) -> Result<Box<dyn Step>> {
        Ok(Box::new(OtherStep))
    }
}

struct OtherStep;

impl Step for OtherStep {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        Ok(vec![inputs[0].clone()])
    }
}

/// The server's nodes, P1.08's glue and P1.14's stock, and the test's, registered as their
/// extensions register them.
fn registrar(behaviour: &Arc<Behaviour>) -> Registrar {
    let mut registrar = Registrar::new();
    let ours = |id, name| About::new(id, name, Version::new(1, 0, 0));
    let glue = extension::from_fn(ours("tetera.pipeline", "Glue"), tetera_pipeline::register);
    registrar.install(&glue).unwrap();
    let stock = extension::from_fn(ours("tetera.nodes", "Stock"), tetera_nodes_stock::register);
    registrar.install(&stock).unwrap();
    let b = behaviour.clone();
    let about = About::new(EXTENSION, "The live view's tests", Version::new(0, 1, 0));
    let test = extension::from_fn(about, move |r| {
        let summary = "Every sample of an image set to one value.";
        let flat = live("test.flat", summary).parameters::<FlatParameters>();
        r.node(Arc::new(Flat(flat, b.clone())))?;
        let fail = live("test.fail", "An image passed on, then a failure.");
        r.node(Arc::new(Fail(
            fail.parameters::<FailParameters>(),
            b.clone(),
        )))?;
        let slow = live("test.slow", "An image passed on, once the test lets it.");
        r.node(Arc::new(Slow(
            slow.parameters::<SlowParameters>(),
            b.clone(),
        )))?;
        let mut batch = live("test.batch", "An image passed on, in batches alone.");
        batch.live = false;
        r.node(Arc::new(Other(batch)))?;
        let grey = PortType::image(Channels::One, SampleType::U8);
        let picky = Descriptor::new("test.grey", Version::new(1, 0, 0), "A grey image.")
            .input(PortSpec::new("image", grey, "A grey image of bytes."))
            .output(PortSpec::new("image", grey, "The same."))
            .live();
        r.node(Arc::new(Other(picky)))?;
        let pair = Descriptor::new("test.pair", Version::new(1, 0, 0), "Two images, one out.")
            .input(image("a"))
            .input(image("b"))
            .output(image("image").following("a"))
            .live();
        r.node(Arc::new(Other(pair)))
    });
    registrar.install(&test).unwrap();
    registrar
}

/// The preview Thing's owner in the settings store.
fn owner() -> OwnerId {
    OwnerId::new("preview").unwrap()
}

/// `test.flat` of `value`, as `live_node` has it.
fn flat(value: u16) -> LiveNode {
    serde_json::from_value(json!({"node": "test.flat", "parameters": {"value": value}})).unwrap()
}

/// The fake camera on a manual clock, an acquisition of its frames, the test's nodes
/// registered, and `preview`, served.
struct Bench {
    clock: ManualClock,
    acquisition: Arc<Acquisition>,
    settings: Arc<MemorySettings>,
    behaviour: Arc<Behaviour>,
    preview: Remote,
    stop: Option<oneshot::Sender<()>>,
    serving: Option<JoinHandle<Result<(), ServeError>>>,
}

impl Bench {
    /// `preview` served, the preview's settings as `kept` has them, as a start before kept
    /// them, if it has any.
    async fn start(kept: Option<Json>) -> Bench {
        // Invocations' logs, as the server keeps them; nothing on the console.
        let layer = teta_wot::logging::invocation_log_layer(false);
        let _ = tracing_subscriber::registry().with(layer).try_init();
        let fakes = FakeInstrument::new();
        if let Some(values) = kept {
            let stored = Stored::new(1, values).unwrap();
            fakes.settings.save(&owner(), stored).unwrap();
        }
        let clock = fakes.clock.clone();
        let time: Arc<dyn Clock> = Arc::new(clock.clone());
        let camera = fakes.camera.clone();
        let mut config = camera.config();
        config.exposure = Duration::from_millis(FRAME);
        camera.configure(&config).unwrap();
        let behaviour = Arc::new(Behaviour::default());
        let registrar = Arc::new(registrar(&behaviour));
        let compute = Arc::new(Compute::cpu_only().unwrap());
        let engine = Arc::new(Engine::new(registrar.nodes().clone(), compute));
        let acquisition = Acquisition::start(Some(camera.clone()), engine, time.clone());
        let acquisition = Arc::new(acquisition.unwrap());
        // As the server sets it: `preview` sets its own in its place.
        acquisition.set_preview_recipe(|shape: &Shape| {
            tetera_nodes_stock::preview::recipe(shape.format, shape.size, shape.bin, shape.quality)
        });
        let jobs = Arc::new(FakeJobService::new(time.clone()));
        let host = Host::builder(registrar, fakes.instrument(), jobs, time)
            .service(acquisition.clone())
            .build();
        let set = tetera_api_media::things(&host);
        let server = (set.add_to(ThingServer::builder().api_prefix(API_PREFIX)))
            .build()
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve_with(listener, async {
            let _ = stopped.await;
        }));
        let preview = Client::at(at).thing("preview").await.unwrap();
        Bench {
            clock,
            acquisition,
            settings: fakes.settings.clone(),
            behaviour,
            preview,
            stop: Some(stop),
            serving: Some(serving),
        }
    }

    /// The streams open, as `streams` says.
    async fn streams(&self) -> Vec<StreamInfo> {
        self.preview.read("streams").await.unwrap()
    }

    /// Waits until every session running waits with nothing to do, or is held in the slow
    /// node, and the clock counts the camera's stream's wait and the waiting sessions', and
    /// no more: the streams then.
    async fn settle(&self) -> Vec<StreamInfo> {
        let settled = tokio::time::timeout(NET, async {
            loop {
                let streams = self.streams().await;
                let held = self.behaviour.gate.held();
                let running = streams.iter().filter(|s| s.running).count();
                let waiting = streams.iter().filter(|s| s.running && s.waiting).count();
                let n = usize::from(self.acquisition.is_streaming()) + waiting;
                if waiting + held == running && self.clock.waiting() == n {
                    // Looked at again, as a wait may have ended in between.
                    let again = self.streams().await;
                    let still = self.behaviour.gate.held() == held;
                    if again == streams && still && self.clock.waiting() == n {
                        return again;
                    }
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
        let settled = settled.await;
        let waiting = self.clock.waiting();
        settled.unwrap_or_else(|_| panic!("never settled, {waiting} waits on the clock"))
    }

    /// The clock moved on to `t` ms, settled before and after.
    async fn to(&self, t: u64) -> Vec<StreamInfo> {
        self.settle().await;
        self.clock.advance_to(ms(t));
        self.settle().await
    }

    /// Waits until `n` of the slow node's runs are held.
    async fn held(&self, n: usize) {
        let gate = &self.behaviour.gate;
        let held = tokio::time::timeout(NET, async {
            while gate.held() != n {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
        held.await
            .unwrap_or_else(|_| panic!("{} runs held, not {n}", gate.held()));
    }

    /// The node in the live view, as `live_node` says.
    async fn live_node(&self) -> Option<LiveNode> {
        self.preview.read("live_node").await.unwrap()
    }

    /// Why the last node was taken out, as `live_node_error` says.
    async fn live_node_error(&self) -> Option<LiveNodeError> {
        self.preview.read("live_node_error").await.unwrap()
    }

    /// `live_node` written `node`.
    async fn choose(&self, node: Json) -> tetera_client::Result<()> {
        self.preview.write("live_node", node).await
    }

    /// The node kept for the next start: null for none.
    fn kept(&self) -> Json {
        let stored = self.settings.load(&owner()).unwrap();
        let values = stored.map(|s| s.values).unwrap_or_default();
        values.get("live_node").cloned().unwrap_or(Json::Null)
    }

    /// The images `test.flat` was given.
    fn seen(&self) -> Vec<(PortType, u32, u32)> {
        locked(&self.behaviour.seen).clone()
    }

    /// The MJPEG stream `name`'s frames.
    async fn mjpeg(&self, name: &str) -> Frames {
        self.preview.mjpeg(name).await.unwrap()
    }

    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(serving) = self.serving.take() {
            let stopped = tokio::time::timeout(NET, serving).await;
            stopped.expect("the server stopped").unwrap().unwrap();
        }
    }
}

/// The next frame of `frames`, within the net.
async fn frame(frames: &mut Frames) -> Vec<u8> {
    let next = tokio::time::timeout(NET, frames.next())
        .await
        .expect("a frame came");
    next.unwrap().expect("the stream is open").to_vec()
}

/// Whether `jpeg` shows the camera's own pattern, as the stock recipe shows it: dark and
/// light, not one value.
fn patterned(jpeg: &[u8]) -> bool {
    let (low, high) = range(jpeg);
    high - low > 100
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_changes_every_streams_previews_on_the_resized_frame_and_none_puts_them_back() {
    let bench = Bench::start(None).await;
    assert_eq!(bench.live_node().await, None);
    assert_eq!(bench.live_node_error().await, None);
    let mut main = bench.mjpeg("mjpeg_stream").await;
    bench.to(FRAME).await;
    let shown = frame(&mut main).await;
    assert!(
        patterned(&shown),
        "the camera's pattern: {:?}",
        range(&shown)
    );

    // Chosen, it is kept, and from the next frame each preview is its image: white, as the
    // display transform shows the camera's full scale.
    let white = json!({"node": "test.flat", "parameters": {"value": 4095}});
    bench.choose(white.clone()).await.unwrap();
    assert_eq!(bench.live_node().await, Some(flat(4095)));
    assert_eq!(bench.kept(), white);
    let streams = bench.to(2 * FRAME).await;
    assert_eq!(
        streams[0].stats.planned, 2,
        "planned again, with it: {streams:?}"
    );
    let shown = frame(&mut main).await;
    assert_eq!(jpeg_size(&shown), FRAME_SIZE);
    assert!(range(&shown).0 >= 250, "white: {:?}", range(&shown));
    // It was given the frame resized, demosaiced, as RGB of 16 bits, before the display
    // transform.
    let rgb16 = PortType::image(Channels::Three, SampleType::U16);
    assert_eq!(bench.seen(), [(rgb16, FRAME_SIZE.0, FRAME_SIZE.1)]);

    // Every stream's session runs it, each at its own size.
    let mut lores = bench.mjpeg("lores_mjpeg_stream").await;
    bench.to(3 * FRAME).await;
    let small = frame(&mut lores).await;
    assert_eq!(jpeg_size(&small), LORES_SIZE);
    assert!(range(&small).0 >= 250, "white: {:?}", range(&small));
    assert!(range(&frame(&mut main).await).0 >= 250);
    let seen = bench.seen();
    assert!(
        seen.contains(&(rgb16, LORES_SIZE.0, LORES_SIZE.1)),
        "{seen:?}"
    );

    // Its parameters are its own: black, at 0.
    bench
        .choose(json!({"node": "test.flat", "parameters": {"value": 0}}))
        .await
        .unwrap();
    bench.to(4 * FRAME).await;
    let shown = frame(&mut main).await;
    assert!(range(&shown).1 <= 5, "black: {:?}", range(&shown));
    frame(&mut lores).await;

    // A reset takes it out, for none. A write of null is refused, as teta-wot takes a null
    // body for none at all, and changes nothing.
    let e = bench.choose(Json::Null).await.unwrap_err();
    assert_eq!(e.status(), Some(422), "{e}");
    assert_eq!(bench.live_node().await, Some(flat(0)));
    bench.preview.reset("live_node").await.unwrap();
    assert_eq!((bench.live_node().await, bench.kept()), (None, Json::Null));
    bench.to(5 * FRAME).await;
    assert!(patterned(&frame(&mut main).await));
    assert!(patterned(&frame(&mut lores).await));
    assert_eq!(bench.live_node_error().await, None, "nothing was taken out");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_fails_is_taken_out_and_said_and_the_live_view_goes_on_without_it() {
    let bench = Bench::start(None).await;
    let mut told = (bench.preview)
        .observe::<Option<LiveNodeError>>("live_node_error")
        .await
        .unwrap();
    let mut main = bench.mjpeg("mjpeg_stream").await;
    let failing = json!({"node": "test.fail", "parameters": {"runs": 2}});
    bench.choose(failing.clone()).await.unwrap();
    // Its first two runs pass the image on.
    for k in 1..=2 {
        bench.to(k * FRAME).await;
        assert!(patterned(&frame(&mut main).await));
    }
    assert_eq!(bench.kept(), failing);
    // Its third fails: that frame makes no preview, and the node is taken out, in memory and
    // in the store, at once.
    let streams = bench.to(3 * FRAME).await;
    assert_eq!((streams[0].stats.previews, streams[0].stats.failed), (2, 1));
    assert_eq!((bench.live_node().await, bench.kept()), (None, Json::Null));
    let said = bench.live_node_error().await.expect("it says why");
    assert_eq!(said.node, "test.fail");
    let why = "node `live` (test.fail): the test's node fails, as it was told to";
    assert!(said.error.contains(why), "{said:?}");
    // Observed, as it is said.
    let heard = tokio::time::timeout(NET, async {
        loop {
            match told.next().await.unwrap() {
                Some(Some(heard)) => return heard,
                Some(None) => continue,
                None => panic!("the observation ended"),
            }
        }
    });
    assert_eq!(heard.await.expect("told"), said);

    // The live view goes on without it, from the next frame: the node isn't run again.
    let streams = bench.to(4 * FRAME).await;
    assert_eq!((streams[0].stats.previews, streams[0].stats.failed), (3, 1));
    assert!(patterned(&frame(&mut main).await));
    assert_eq!(bench.behaviour.runs.load(Ordering::SeqCst), 3);
    // Choosing a node again clears what was said.
    bench
        .choose(json!({"node": "test.flat", "parameters": {"value": 9}}))
        .await
        .unwrap();
    assert_eq!(bench.live_node_error().await, None);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_the_recipe_wont_plan_with_is_taken_out_too() {
    let bench = Bench::start(None).await;
    let mut main = bench.mjpeg("mjpeg_stream").await;
    // The check prepares it once, and passes; the session's plan prepares it again, which
    // fails.
    let node = json!({"node": "test.fail", "parameters": {"as_prepared": true}});
    bench.choose(node).await.unwrap();
    assert_eq!(bench.behaviour.prepared.load(Ordering::SeqCst), 1);
    let streams = bench.to(FRAME).await;
    assert_eq!((streams[0].stats.previews, streams[0].stats.failed), (0, 1));
    assert_eq!((bench.live_node().await, bench.kept()), (None, Json::Null));
    let said = bench.live_node_error().await.expect("it says why");
    let why = "node `live`, parameters: the test's node won't be prepared again";
    assert!(said.error.contains(why), "{said:?}");
    // The next frame is the stock recipe's.
    let streams = bench.to(2 * FRAME).await;
    assert_eq!((streams[0].stats.previews, streams[0].stats.failed), (1, 1));
    assert!(patterned(&frame(&mut main).await));
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_node_lowers_the_rate_the_frames_giving_way_to_the_newest_and_stalls_nothing() {
    let bench = Bench::start(None).await;
    let mut main = bench.mjpeg("mjpeg_stream").await;
    bench.choose(json!({"node": "test.slow"})).await.unwrap();
    // The first frame's run is held in the node...
    bench.to(FRAME).await;
    bench.held(1).await;
    // ... and the camera goes on: three more frames, which the session can't take while it
    // works.
    for k in 2..=4 {
        bench.to(k * FRAME).await;
    }
    assert_eq!(bench.acquisition.bus().published(), 4);
    let streams = bench.settle().await;
    assert_eq!(streams[0].stats.previews, 0, "{streams:?}");
    // Let through, its preview is shown, and the session takes the newest frame, the two
    // before it given way, and is held again.
    bench.behaviour.gate.let_through(1);
    assert!(patterned(&frame(&mut main).await));
    bench.held(1).await;
    let streams = bench.settle().await;
    assert_eq!(
        (streams[0].stats.previews, streams[0].stats.replaced),
        (1, 2)
    );
    // So for a second on the clock: a run each four frames, a preview of the newest each
    // time, every frame between given way.
    let mut t = 4 * FRAME;
    let mut through = 1;
    while t < 4 * FRAME + 1000 {
        for _ in 0..4 {
            t += FRAME;
            bench.to(t).await;
        }
        bench.behaviour.gate.let_through(1);
        through += 1;
        frame(&mut main).await;
        bench.held(1).await;
    }
    let streams = bench.settle().await;
    let stats = streams[0].stats;
    let frames = bench.acquisition.bus().published();
    assert_eq!(stats.previews, through, "{stats:?}");
    // Each frame either ran or gave way, the one held now aside.
    assert_eq!(stats.previews + stats.replaced + 1, frames, "{stats:?}");
    assert!(
        stats.rate < 8.0,
        "a quarter of the camera's 27 a second: {stats:?}"
    );
    assert!(stats.rate > 5.0, "{stats:?}");
    assert_eq!(stats.failed, 0);

    // Turning the stream off doesn't wait for the node: its run is cancelled, which takes
    // nothing out.
    let stopped = (bench.preview).run::<Json>("stop_streaming", json!({}));
    tokio::time::timeout(NET, stopped).await.unwrap().unwrap();
    assert_eq!(bench.behaviour.gate.held(), 0);
    assert!(!bench.acquisition.is_streaming());
    assert_eq!(bench.live_node().await.unwrap().node, "test.slow");
    assert_eq!(bench.live_node_error().await, None);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_of_a_choice_changed_since_takes_nothing_out() {
    let bench = Bench::start(None).await;
    let mut main = bench.mjpeg("mjpeg_stream").await;
    // A slow node that fails once it is let through, its first run held.
    let slow = json!({"node": "test.slow", "parameters": {"fails": true}});
    bench.choose(slow).await.unwrap();
    bench.to(FRAME).await;
    bench.held(1).await;

    // Another chosen meanwhile: the held run's failure is of the choice before.
    let white = json!({"node": "test.flat", "parameters": {"value": 4095}});
    bench.choose(white.clone()).await.unwrap();
    bench.behaviour.gate.let_through(1);
    let streams = bench.settle().await;
    assert_eq!((streams[0].stats.previews, streams[0].stats.failed), (0, 1));
    assert_eq!(streams[0].stats.planned, 1, "{streams:?}");
    assert_eq!(
        (bench.live_node().await, bench.kept()),
        (Some(flat(4095)), white)
    );
    assert_eq!(bench.live_node_error().await, None);

    // The next frame shows the choice since.
    bench.to(2 * FRAME).await;
    assert!(range(&frame(&mut main).await).0 >= 250);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_the_live_view_cant_run_is_refused_and_changes_nothing() {
    let bench = Bench::start(None).await;
    let chosen = json!({"node": "test.flat", "parameters": {"value": 9}});
    bench.choose(chosen.clone()).await.unwrap();
    let refused = [
        (
            json!({"node": "test.missing"}),
            "no node `test.missing` is registered",
        ),
        (
            json!({"node": "test.batch"}),
            "node `test.batch` may not run live",
        ),
        (
            json!({"node": "test.pair"}),
            "node `test.pair` doesn't take one input",
        ),
        (
            json!({"node": "tetera.jpeg"}),
            "node `tetera.jpeg` doesn't give one image",
        ),
        // Its parameters, as its schema and the node take them.
        (json!({"node": "test.flat"}), "node `live`"),
        (
            json!({"node": "test.flat", "parameters": {"value": "white"}}),
            "node `live`",
        ),
        // Its types, as the recipe gives them for the camera's frames.
        (json!({"node": "test.grey"}), "node `live`, input `image`"),
        // The value's own shape.
        (json!({"node": "test.flat", "version": "^1"}), ""),
        (json!("test.flat"), ""),
    ];
    for (node, why) in refused {
        let e = bench.choose(node.clone()).await.unwrap_err();
        assert_eq!(e.status(), Some(422), "{node}: {e}");
        assert!(e.message().contains(why), "{node}: {}", e.message());
        assert_eq!(bench.live_node().await, Some(flat(9)), "{node}");
        assert_eq!(bench.kept(), chosen, "{node}");
    }
    assert_eq!(
        bench.live_node_error().await,
        None,
        "a refusal takes nothing out"
    );

    // `live_nodes` lists those it can run: the test's that may, and the server's that take
    // an image and give one.
    let nodes: Vec<LiveNodeInfo> = bench.preview.read("live_nodes").await.unwrap();
    let ids: Vec<&str> = nodes.iter().map(|n| n.node.as_str()).collect();
    let runnable = [
        "test.fail",
        "test.flat",
        "test.grey",
        "test.slow",
        "tetera.crop",
        "tetera.display",
        "tetera.resize",
    ];
    assert_eq!(ids, runnable);
    let flat = &nodes[1];
    assert_eq!(
        (flat.version.as_str(), flat.by.as_str()),
        ("1.0.0", EXTENSION)
    );
    assert_eq!(flat.summary, "Every sample of an image set to one value.");
    assert_eq!(flat.parameters["properties"]["value"]["type"], "integer");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_choice_kept_is_taken_up_at_a_start_and_one_that_wont_do_is_cleared() {
    // Kept by a start before: run from the first frame.
    let kept = json!({"live_node": {"node": "test.flat", "parameters": {"value": 4095}}});
    let bench = Bench::start(Some(kept)).await;
    assert_eq!(bench.live_node().await, Some(flat(4095)));
    let mut main = bench.mjpeg("mjpeg_stream").await;
    bench.to(FRAME).await;
    assert!(range(&frame(&mut main).await).0 >= 250, "white");
    bench.stop().await;

    // A node not registered at a start, no longer one the live view can run, or whose
    // parameters it no longer takes, is cleared, and `live_node_error` says why.
    let gone = [
        ("test.missing", "no node `test.missing` is registered"),
        ("test.batch", "node `test.batch` may not run live"),
        ("test.flat", "node `live`, parameters"),
    ];
    for (node, why) in gone {
        let kept = json!({"live_node": {"node": node, "parameters": {}}});
        let bench = Bench::start(Some(kept)).await;
        assert_eq!((bench.live_node().await, bench.kept()), (None, Json::Null));
        let said = bench.live_node_error().await.expect("it says why");
        assert_eq!(said.node, node);
        assert!(said.error.contains(why), "{said:?}");
        let mut main = bench.mjpeg("mjpeg_stream").await;
        bench.to(FRAME).await;
        assert!(patterned(&frame(&mut main).await), "{node}");
        bench.stop().await;
    }

    // Settings that don't read are taken as none, and left as they are.
    let unread = json!({"live_node": {"node": 7}});
    let bench = Bench::start(Some(unread.clone())).await;
    assert_eq!(bench.live_node().await, None);
    assert_eq!(bench.kept(), unread["live_node"]);
    bench.stop().await;
}
