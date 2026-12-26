//! Preview sessions (ADR-0023): one for each client, each on a latest-wins subscriber of
//! the frame bus, on a thread of its own.
//!
//! At most at its rate, a session takes the newest frame and copies the region it shows out
//! of it, so the camera's buffer goes back at once. It runs the preview's recipe on the
//! region, live, planned for the session's [`Shape`]: the frames' format, the region's size,
//! how far its mosaic bins first and the preview's size in the viewport, from
//! `tetera-imaging`'s `bin_factor` and `fit`, and the JPEG's quality. The session plans the
//! recipe again whenever its shape changes, or the server sets another. Each stage is timed,
//! and each node. A preview goes to the session's `deliver`, on its thread, so a client
//! slow to take its previews holds up its own session alone. A frame that fails is counted,
//! and its error kept; one that fails with the recipe is told to the recipe's maker,
//! [`PreviewRecipe::failed`].
//!
//! On a CUDA device, each session reserves [`SESSION_VRAM`] of its memory, and its plans keep
//! within it (ADR-0012, ADR-0017); with too little left unreserved, it makes its previews on
//! the CPU.

use crate::bus::{FrameBus, Latest, lock, wait};
use crate::protocol::Shown;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_compute::CudaBackend;
use tetera_core::frame::{FrameMeta, HostAllocator};
use tetera_core::{
    Cancel, Clock, Error, ErrorKind, Frame, FramePool, MonoTime, PixelFormat, PixelView, Rect,
    Result, ResultExt,
};
use tetera_imaging::{bin_factor, fit};
use tetera_node_api::{Encoded, Encoding, PortType, Recipe, Value};
use tetera_pipeline::{Engine, NodeTime, Options, Plan, Where};

/// The VRAM each session reserves on a CUDA device, for its plans' values: 512 MiB.
pub const SESSION_VRAM: u64 = 512 << 20;

/// What a preview session makes. A client's [`ClientState`](crate::protocol::ClientState)
/// lays over these.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PreviewParams {
    /// The viewport's width, 16 to 8,192 pixels: the widest preview. A preview keeps the
    /// region's shape within the viewport.
    #[schemars(range(min = 16, max = 8_192))]
    pub width: u32,
    /// The viewport's height.
    #[schemars(range(min = 16, max = 8_192))]
    pub height: u32,
    /// The region of the frame shown, in its pixels, 16 or more each way; the whole frame
    /// when `None`. The part of it within the frame is shown.
    pub roi: Option<Rect>,
    /// The JPEG's quality, 1 to 100.
    #[schemars(range(min = 1, max = 100))]
    pub quality: u8,
    /// The most previews a second; the camera's own rate when it is slower.
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub max_rate: f64,
}

impl Default for PreviewParams {
    /// A 1920 × 1280 viewport, the whole frame, quality 80, up to 60 a second.
    fn default() -> Self {
        Self {
            width: 1_920,
            height: 1_280,
            roi: None,
            quality: 80,
            max_rate: 60.0,
        }
    }
}

impl PreviewParams {
    /// Whether a session can make it.
    pub fn check(&self) -> Result<()> {
        if !(16..=8_192).contains(&self.width)
            || !(16..=8_192).contains(&self.height)
            || !(1..=100).contains(&self.quality)
            || !(self.max_rate.is_finite() && self.max_rate > 0.0)
            || self.roi.is_some_and(|r| r.width < 16 || r.height < 16)
        {
            return Err(Error::invalid_argument(format!(
                "a preview of {self:?}: a viewport of 16 to 8,192 pixels each way, a quality \
                 of 1 to 100, a rate above zero, a region of 16 pixels or more each way"
            )));
        }
        Ok(())
    }
}

/// A slow link's hook, on top of the parameters: a cap on the quality, and a scale on the
/// viewport. [`LinkControl`](crate::protocol::LinkControl) chooses it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Link {
    /// The most quality the link takes, if it caps it.
    pub quality: Option<u8>,
    /// The viewport's scale, above 0 and at most 1.
    pub scale: f64,
}

impl Default for Link {
    /// No cap, the whole viewport.
    fn default() -> Self {
        Self {
            quality: None,
            scale: 1.0,
        }
    }
}

impl Link {
    /// Whether a session can take it.
    pub fn check(&self) -> Result<()> {
        if !(self.scale > 0.0 && self.scale <= 1.0)
            || self.quality.is_some_and(|q| !(1..=100).contains(&q))
        {
            return Err(Error::invalid_argument(format!(
                "a link's scale is above 0 and at most 1, and its quality 1 to 100: {self:?}"
            )));
        }
        Ok(())
    }
}

/// What a session's previews are made at: what its recipe is planned for. It changes with
/// the camera's format, the region's size, the viewport and the link, and the session plans
/// the recipe again when it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shape {
    /// The frames' format, as the camera gives them. A mosaic's region carries its own
    /// pattern, as the region starts.
    pub format: PixelFormat,
    /// The region's size, in the frame's pixels.
    pub region: (u32, u32),
    /// How far the region's mosaic bins first, 1 to 4: `tetera_imaging::bin_factor(region,
    /// size)`, the most that leaves it at least the preview's size.
    pub bin: u32,
    /// The preview's size: `tetera_imaging::fit(region, viewport, link scale)`.
    pub size: (u32, u32),
    /// The JPEG's quality: the parameters', capped by the link's.
    pub quality: u8,
}

impl Shape {
    /// The shape of previews of a `region` of frames of `format`, as `params` and `link`
    /// ask for them.
    pub fn of(format: PixelFormat, region: Rect, params: &PreviewParams, link: &Link) -> Shape {
        let region = (region.width, region.height);
        let size = fit(region, (params.width, params.height), link.scale);
        Shape {
            format,
            region,
            bin: bin_factor(region, size),
            size,
            quality: link
                .quality
                .map_or(params.quality, |q| q.min(params.quality)),
        }
    }
}

/// What makes the preview's recipe for a shape: the server gives P1.14's default, through
/// [`Acquisition::set_preview_recipe`](crate::Acquisition::set_preview_recipe). Any
/// `Fn(&Shape) -> Result<Recipe>` is one.
///
/// The recipe takes one input, of any name: the region's pixels, a raw mosaic for a Bayer
/// format and an image for the others. It gives one JPEG, `{"kind": "encoded", "format":
/// "jpeg"}`, the preview, and any other outputs beside it. Its nodes run live.
pub trait PreviewRecipe: Send + Sync {
    /// The recipe for previews of `shape`.
    fn recipe(&self, shape: &Shape) -> Result<Recipe>;

    /// A frame failed with this maker's recipe, as `error` says: as the recipe was made or
    /// planned for the frame's shape, or as it ran. Told on the session's thread, for each
    /// frame that fails so, after the session has counted it, with none of the
    /// acquisition's locks held, so it may set another recipe. Not told once the session is
    /// stopping, when its run is cancelled. P2.24's maker takes the node in the live view out
    /// (ADR-0034). By default, nothing.
    fn failed(&self, error: &Error) {
        let _ = error;
    }
}

impl<F: Fn(&Shape) -> Result<Recipe> + Send + Sync> PreviewRecipe for F {
    fn recipe(&self, shape: &Shape) -> Result<Recipe> {
        self(shape)
    }
}

/// The preview's recipe the server set, shared by the acquisition's sessions, with a count
/// of how often it was set, so a session sees a new one.
#[derive(Default)]
pub(crate) struct Recipes {
    current: Mutex<(u64, Option<Arc<dyn PreviewRecipe>>)>,
}

impl Recipes {
    /// Sets the recipe, for every session from its next frame.
    pub(crate) fn set(&self, recipe: Arc<dyn PreviewRecipe>) {
        let mut current = lock(&self.current);
        current.0 += 1;
        current.1 = Some(recipe);
    }

    /// The recipe now, and how often it has been set.
    fn current(&self) -> (u64, Option<Arc<dyn PreviewRecipe>>) {
        lock(&self.current).clone()
    }

    /// Whether one is set.
    pub(crate) fn is_set(&self) -> bool {
        lock(&self.current).1.is_some()
    }
}

/// How long each stage of a preview took, on the clock, in ms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StageTimes {
    /// The region copied out of the frame.
    pub convert: f64,
    /// The recipe planned, when the shape changed; 0 otherwise.
    pub plan: f64,
    /// The recipe run, the JPEG with it.
    pub recipe: f64,
    /// All of it, from the frame taken to the preview made.
    pub total: f64,
}

/// A preview.
#[derive(Debug, Clone)]
pub struct Preview {
    /// The frame's metadata.
    pub meta: FrameMeta,
    /// The preview's width, pixels, as its recipe was planned to make it.
    pub width: u32,
    /// Its height.
    pub height: u32,
    /// The quality it was encoded at.
    pub quality: u8,
    /// Whether the link lowered its quality or its size.
    pub lowered: bool,
    /// The region of the frame it was made from, and the whole frame's size.
    pub shown: Shown,
    /// The JPEG.
    pub jpeg: Encoded,
    /// The recipe's other outputs, by name, such as a histogram.
    pub others: BTreeMap<String, Value>,
    /// How long each stage took.
    pub times: StageTimes,
    /// How long each of the recipe's nodes took, in the order they ran.
    pub nodes: Vec<NodeTime>,
}

/// What a session has done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionStats {
    /// Previews made.
    pub previews: u64,
    /// Frames replaced by newer ones before the session took them: while it worked, or
    /// waited to keep to its rate.
    pub replaced: u64,
    /// Frames that failed: [`Session::last_error`] says why the last did.
    pub failed: u64,
    /// Times its recipe was planned.
    pub planned: u64,
    /// Whether any of its plan's nodes run on the GPU.
    pub on_gpu: bool,
    /// Previews a second over the last second.
    pub rate: f64,
    /// Each stage's mean time over the last second.
    pub mean: StageTimes,
}

/// What a session has done, and its previews of the last second.
#[derive(Default)]
struct Record {
    stats: SessionStats,
    recent: VecDeque<(MonoTime, StageTimes)>,
}

struct Shared {
    params: Mutex<(PreviewParams, Link)>,
    /// Cancelled, and replaced, when the parameters or the link change, so that a wait to
    /// keep to the rate looks again.
    changed: Mutex<Cancel>,
    record: Mutex<Record>,
    error: Mutex<Option<String>>,
    stop: Cancel,
    /// Whether its thread waits to keep to its rate.
    pacing: AtomicBool,
}

impl Shared {
    /// The parameters or the link changed: a wait for the rate looks again.
    fn change(&self) {
        let old = std::mem::replace(&mut *lock(&self.changed), Cancel::new());
        old.cancel();
    }
}

/// A preview session: its thread takes the bus's frames until it is stopped or dropped.
pub struct Session {
    shared: Arc<Shared>,
    mailbox: Arc<Latest>,
    thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("params", &self.params())
            .field("stats", &self.stats())
            .finish_non_exhaustive()
    }
}

/// Sessions started in this process: each budget's name.
static SESSIONS: AtomicU64 = AtomicU64::new(0);

/// Options for session `n`'s live plans: on `engine`'s GPU, within a budget reserved for it
/// when that is a CUDA device, which the options hold until they drop; on the CPU when too
/// little of its memory is left unreserved.
fn options(engine: &Engine, clock: Arc<dyn Clock>, n: u64) -> Options {
    let live = Options::live(clock);
    let Some(cuda) = engine.gpu().and_then(CudaBackend::from_gpu) else {
        return live;
    };
    let user = format!("preview session {n}");
    match cuda.budgets().reserve(&user, SESSION_VRAM) {
        Ok(budget) => live.within(Arc::new(budget)),
        Err(_) => live.on_cpu(),
    }
}

impl Session {
    /// A session on `bus`'s frames, making previews as `params` asks with the recipe
    /// `recipes` holds, planned by `engine`, each handed to `deliver` on the session's
    /// thread.
    pub(crate) fn start(
        bus: &FrameBus,
        engine: Arc<Engine>,
        recipes: Arc<Recipes>,
        params: PreviewParams,
        deliver: impl FnMut(Preview) + Send + 'static,
    ) -> Result<Session> {
        params.check()?;
        let n = SESSIONS.fetch_add(1, Ordering::Relaxed) + 1;
        let clock = bus.clock().clone();
        let options = options(&engine, clock.clone(), n);
        let mailbox = Arc::new(bus.subscribe_latest());
        let shared = Arc::new(Shared {
            params: Mutex::new((params, Link::default())),
            changed: Mutex::new(Cancel::new()),
            record: Mutex::default(),
            error: Mutex::new(None),
            stop: Cancel::new(),
            pacing: AtomicBool::new(false),
        });
        let worker = Worker {
            shared: shared.clone(),
            mailbox: mailbox.clone(),
            engine,
            clock,
            recipes,
            options,
            planned: None,
            failed: None,
            deliver: Box::new(deliver),
        };
        let thread = std::thread::Builder::new()
            .name(format!("preview session {n}"))
            .spawn(move || worker.run())
            .map_err(|e| Error::internal(format!("the preview session won't start: {e}")))?;
        Ok(Session {
            shared,
            mailbox,
            thread: Some(thread),
        })
    }

    /// Its parameters.
    pub fn params(&self) -> PreviewParams {
        lock(&self.shared.params).0.clone()
    }

    /// Changes its parameters, from the next frame.
    pub fn set_params(&self, params: PreviewParams) -> Result<()> {
        params.check()?;
        lock(&self.shared.params).0 = params;
        self.shared.change();
        Ok(())
    }

    /// The slow link's hook it keeps to.
    pub fn link(&self) -> Link {
        lock(&self.shared.params).1
    }

    /// Sets the slow link's hook, from the next frame.
    pub fn set_link(&self, link: Link) -> Result<()> {
        link.check()?;
        lock(&self.shared.params).1 = link;
        self.shared.change();
        Ok(())
    }

    /// What it has done.
    pub fn stats(&self) -> SessionStats {
        let mut stats = lock(&self.shared.record).stats;
        stats.replaced = self.mailbox.replaced();
        stats
    }

    /// Why the last frame that failed did, if one has: kept once frames make previews
    /// again, for whoever looks into it.
    pub fn last_error(&self) -> Option<String> {
        lock(&self.shared.error).clone()
    }

    /// Stops it: no preview is delivered once it returns. It waits for a preview being
    /// delivered.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.shared.stop.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Whether its thread waits with nothing to do until the clock moves on or a frame
    /// comes: to keep to its rate, or for a frame. A test that drives a `ManualClock` knows
    /// a session has done all it can for now when this holds and the clock counts its wait.
    pub fn is_waiting(&self) -> bool {
        self.shared.pacing.load(Ordering::SeqCst) || self.mailbox.is_waiting()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.halt();
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// The last second's previews on the clock, with one made at `now` whose stages took
/// `times`: the rate, previews a second, and each stage's mean time.
fn window(
    recent: &mut VecDeque<(MonoTime, StageTimes)>,
    now: MonoTime,
    times: StageTimes,
) -> (f64, StageTimes) {
    recent.push_back((now, times));
    while (recent.front()).is_some_and(|(t, _)| now.saturating_since(*t) > Duration::from_secs(1)) {
        recent.pop_front();
    }
    let n = recent.len() as f64;
    let mean = |f: fn(&StageTimes) -> f64| recent.iter().map(|(_, t)| f(t)).sum::<f64>() / n;
    let means = StageTimes {
        convert: mean(|t| t.convert),
        plan: mean(|t| t.plan),
        recipe: mean(|t| t.recipe),
        total: mean(|t| t.total),
    };
    let span = (recent.front()).map_or(0.0, |(t, _)| now.saturating_since(*t).as_secs_f64());
    (if span > 0.0 { (n - 1.0) / span } else { 0.0 }, means)
}

/// The time between previews at `rate` a second.
fn period(rate: f64) -> Duration {
    Duration::try_from_secs_f64(1.0 / rate).unwrap_or(Duration::MAX)
}

/// `region` of `frame`'s pixels, copied row by row into a frame of its own, whose layout is
/// `frame`'s cropped to it: a mosaic's pattern is as the region starts.
fn crop(frame: &Frame, region: Rect) -> Result<Frame> {
    let layout = frame.layout();
    let cropped = layout.cropped(region)?;
    let mut copy = FramePool::new(cropped, 1, &HostAllocator)?.take()?;
    let from = region.x as usize * layout.format.bytes_per_pixel();
    let to = from + cropped.row_bytes();
    for p in 0..layout.format.planes() {
        for y in 0..region.height {
            copy.row_mut(p, y)
                .copy_from_slice(&frame.row(p, region.y + y)[from..to]);
        }
    }
    Ok(copy.freeze())
}

/// `region` of `frame`'s pixels in a value, as [`Value::from_frame`] gives a frame's: a
/// Bayer mosaic as a raw mosaic, its pattern as the region starts, the other formats as
/// images. Of a region, `frame` goes once its rows are copied, before they are converted,
/// so a camera's buffer is held no longer than it must be.
pub fn region_value(frame: Frame, region: Rect) -> Result<Value> {
    let layout = *frame.layout();
    if region == Rect::new(0, 0, layout.width, layout.height) {
        return Value::from_frame(&frame);
    }
    let copy = crop(&frame, region)?;
    drop(frame);
    Value::from_frame(&copy)
}

/// A plan, what it was made for, and the names of its input and its JPEG.
struct Planned {
    shape: Shape,
    /// The recipe's count, as [`Recipes`] keeps it.
    set: u64,
    /// What made the recipe, which hears of a frame that fails as the plan runs.
    maker: Arc<dyn PreviewRecipe>,
    plan: Plan,
    input: String,
    jpeg: String,
}

impl Planned {
    /// `error`, as the plan ran: its maker's to hear.
    fn failure(&self, error: Error) -> Failure {
        Failure {
            error,
            maker: Some(self.maker.clone()),
        }
    }
}

/// A frame that failed: why, and the maker of the recipe it failed with, once it got as far
/// as one.
struct Failure {
    error: Error,
    maker: Option<Arc<dyn PreviewRecipe>>,
}

impl From<Error> for Failure {
    /// A failure before the recipe, which no maker hears of.
    fn from(error: Error) -> Failure {
        Failure { error, maker: None }
    }
}

/// The recipe's one input and its one JPEG, by name, the input of the type `given`.
fn contract(plan: &Plan, given: PortType) -> Result<(String, String)> {
    let name = plan.name();
    let wrong =
        |why: String| Error::invalid_argument(format!("the preview's recipe `{name}` {why}"));
    let input = match plan.inputs() {
        [(input, ty)] if *ty == given => input.clone(),
        [(input, ty)] => {
            return Err(wrong(format!(
                "takes {ty} as `{input}`, but the camera's region is {given}"
            )));
        }
        inputs => {
            let names: Vec<&str> = inputs.iter().map(|(n, _)| n.as_str()).collect();
            return Err(wrong(format!(
                "takes one input, the frame's region, not {names:?}"
            )));
        }
    };
    let jpeg = PortType::Encoded {
        format: Encoding::Jpeg,
    };
    let jpegs: Vec<&str> = (plan.outputs().into_iter())
        .filter(|(_, ty)| *ty == jpeg)
        .map(|(n, _)| n)
        .collect();
    match jpegs[..] {
        [one] => Ok((input, one.to_owned())),
        _ => Err(wrong(format!("gives one JPEG, not {jpegs:?}"))),
    }
}

/// A session's thread, and what it keeps.
struct Worker {
    shared: Arc<Shared>,
    mailbox: Arc<Latest>,
    engine: Arc<Engine>,
    clock: Arc<dyn Clock>,
    recipes: Arc<Recipes>,
    /// How its plans are made, holding the session's VRAM, reserved until it ends.
    options: Options,
    planned: Option<Planned>,
    /// The shape and recipe the last plan failed for, and why: tried again only when either
    /// changes.
    failed: Option<(Shape, u64, ErrorKind, String)>,
    deliver: Box<dyn FnMut(Preview) + Send>,
}

impl Worker {
    /// The newest frame, at most at the session's rate, to a preview, until it is stopped.
    fn run(mut self) {
        let mut last: Option<MonoTime> = None;
        while !self.shared.stop.is_cancelled() {
            // Keeping to the rate: wait, then take the newest frame, so the frames that came
            // meanwhile give way to it, and the last one is never lost.
            if let Some(t) = last
                && !self.pace(t)
            {
                break;
            }
            let Ok(frame) = self.mailbox.recv(Duration::MAX, &self.shared.stop) else {
                break;
            };
            let started = self.clock.now();
            last = Some(started);
            match self.preview(frame, started) {
                Ok(preview) => {
                    self.record(&preview);
                    (self.deliver)(preview);
                }
                Err(Failure { error, maker }) => {
                    lock(&self.shared.record).stats.failed += 1;
                    *lock(&self.shared.error) = Some(error.to_string());
                    // With no lock held, so that it may set another recipe; not once the
                    // session is stopping, when its run is cancelled.
                    if let Some(maker) = maker
                        && !self.shared.stop.is_cancelled()
                    {
                        maker.failed(&error);
                    }
                }
            }
        }
    }

    /// Waits until the rate lets it take a frame again, the last taken at `last`: false
    /// once the session is stopped.
    fn pace(&self, last: MonoTime) -> bool {
        loop {
            let rate = lock(&self.shared.params).0.max_rate;
            let changed = lock(&self.shared.changed).clone();
            let next = last.saturating_add(period(rate));
            if self.clock.now() >= next {
                return true;
            }
            self.shared.pacing.store(true, Ordering::SeqCst);
            // Ended at its time, by a change or by the stop: either way, it looks again.
            let _ = wait(&*self.clock, next, &changed, &self.shared.stop);
            self.shared.pacing.store(false, Ordering::SeqCst);
            if self.shared.stop.is_cancelled() {
                return false;
            }
        }
    }

    /// `frame`, taken at `started`, to a preview.
    fn preview(&mut self, frame: Frame, started: MonoTime) -> Result<Preview, Failure> {
        let (params, link) = lock(&self.shared.params).clone();
        let layout = *frame.layout();
        let whole = Rect::new(0, 0, layout.width, layout.height);
        let region = (params.roi)
            .and_then(|r| r.intersection(&whole))
            .unwrap_or(whole);
        let meta = frame.meta().clone();
        // The frame goes back to the camera's pool once it is copied, unless the bus or
        // another reader still has it.
        let value = region_value(frame, region)?;
        let converted = self.clock.now();
        let shape = Shape::of(layout.format, region, &params, &link);
        self.plan_for(&shape, value.port_type())?;
        let planned_at = self.clock.now();
        let planned = self.planned.as_mut().expect("planned above");
        let inputs = BTreeMap::from([(planned.input.clone(), value)]);
        let ran = (planned.plan.run_cancellable(inputs, &self.shared.stop))
            .map_err(|e| planned.failure(e))?;
        let finished = self.clock.now();
        let mut outputs = ran.outputs;
        let jpeg = match outputs.remove(&planned.jpeg) {
            Some(Value::Encoded(jpeg)) => jpeg,
            other => {
                return Err(planned.failure(Error::internal(format!(
                    "the preview's recipe gave {:?}, not a JPEG",
                    other.map(|v| v.port_type())
                ))));
            }
        };
        Ok(Preview {
            meta,
            width: shape.size.0,
            height: shape.size.1,
            quality: shape.quality,
            lowered: link.scale < 1.0 || link.quality.is_some_and(|q| q < params.quality),
            shown: Shown {
                frame: (layout.width, layout.height),
                region,
            },
            jpeg,
            others: outputs,
            times: StageTimes {
                convert: ms(converted.saturating_since(started)),
                plan: ms(planned_at.saturating_since(converted)),
                recipe: ms(finished.saturating_since(planned_at)),
                total: ms(finished.saturating_since(started)),
            },
            nodes: ran.report.ran,
        })
    }

    /// The plan for `shape`, its input of the type `given`: the one it has, if it was made
    /// for the shape and the recipe now; else made again. A failure is the maker's to hear,
    /// when one is set.
    fn plan_for(&mut self, shape: &Shape, given: PortType) -> Result<(), Failure> {
        let (set, maker) = self.recipes.current();
        if (self.planned.as_ref()).is_some_and(|p| p.shape == *shape && p.set == set) {
            return Ok(());
        }
        let failure = |error| Failure {
            error,
            maker: maker.clone(),
        };
        if let Some((s, n, kind, why)) = &self.failed
            && s == shape
            && *n == set
        {
            return Err(failure(Error::new(*kind, why.clone())));
        }
        // The old plan goes first, so its memory is free for the new one's.
        self.planned = None;
        let made = (maker.clone())
            .ok_or_else(|| {
                Error::not_found("no preview recipe is set: the server sets P1.14's default")
            })
            .and_then(|maker| {
                let recipe = maker.recipe(shape).context("making the preview's recipe")?;
                let plan = self.engine.plan(&recipe, self.options.clone())?;
                let names = contract(&plan, given)?;
                Ok((maker, plan, names))
            });
        match made {
            Ok((maker, plan, (input, jpeg))) => {
                let mut record = lock(&self.shared.record);
                record.stats.planned += 1;
                record.stats.on_gpu = (plan.placement().iter()).any(|(_, on)| *on == Where::Gpu);
                drop(record);
                self.failed = None;
                self.planned = Some(Planned {
                    shape: *shape,
                    set,
                    maker,
                    plan,
                    input,
                    jpeg,
                });
                Ok(())
            }
            Err(e) => {
                self.failed = Some((*shape, set, e.kind(), e.to_string()));
                Err(failure(e))
            }
        }
    }

    /// `preview` made: counted, and its times in the last second's.
    fn record(&self, preview: &Preview) {
        let now = self.clock.now();
        let mut record = lock(&self.shared.record);
        let (rate, mean) = window(&mut record.recent, now, preview.times);
        record.stats.previews += 1;
        record.stats.rate = rate;
        record.stats.mean = mean;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::FrameLayout;
    use tetera_core::frame::BayerPattern;
    use tetera_node_api::{AnyImage, Channels, SampleType, Sites};

    /// A `width` × `height` frame of `format`, each sample its index in its plane, and
    /// planes of floats 1,000 apart.
    fn frame(format: PixelFormat, width: u32, height: u32) -> Frame {
        let layout = FrameLayout::new(format, width, height).unwrap();
        let mut f = FramePool::new(layout, 1, &HostAllocator)
            .unwrap()
            .take()
            .unwrap();
        let size = format.bytes_per_sample();
        let samples = layout.row_bytes() / size;
        for p in 0..format.planes() {
            for y in 0..height {
                let row = f.row_mut(p, y);
                for (i, sample) in row.chunks_exact_mut(size).enumerate() {
                    let v = y as usize * samples + i;
                    match size {
                        1 => sample[0] = v as u8,
                        2 => sample.copy_from_slice(&(v as u16).to_le_bytes()),
                        _ => sample.copy_from_slice(&((p * 1_000 + v) as f32).to_le_bytes()),
                    }
                }
            }
        }
        f.freeze()
    }

    #[test]
    fn a_region_is_copied_out_its_mosaic_starting_as_the_region_does() {
        let raw = PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap();
        let f = frame(raw, 8, 6);
        let Value::Raw(m) = region_value(f.clone(), Rect::new(1, 2, 4, 3)).unwrap() else {
            panic!("a mosaic")
        };
        // From column 1, row 2, an RGGB mosaic starts on a row of red, on its green.
        assert_eq!(
            (m.pattern(), m.significant_bits()),
            (BayerPattern::Grbg, 12)
        );
        let Sites::U16(sites) = m.sites() else {
            panic!("words")
        };
        assert_eq!((sites.width(), sites.height()), (4, 3));
        assert_eq!(sites.row(0), [17, 18, 19, 20], "row 2 from column 1");
        assert_eq!(sites.row(2), [33, 34, 35, 36]);
        // The whole frame is the frame's value.
        assert_eq!(
            region_value(f.clone(), Rect::new(0, 0, 8, 6)).unwrap(),
            Value::from_frame(&f).unwrap()
        );
        // Bytes, grey and colour.
        let rgb = frame(PixelFormat::Rgb8, 4, 4);
        let Value::Image(AnyImage::U8(image)) = region_value(rgb, Rect::new(2, 1, 2, 2)).unwrap()
        else {
            panic!("bytes")
        };
        assert_eq!(image.channels(), Channels::Three);
        assert_eq!(image.row(0), [18, 19, 20, 21, 22, 23]);
        let grey = frame(
            PixelFormat::Mono16 {
                significant_bits: 10,
            },
            4,
            4,
        );
        let value = region_value(grey, Rect::new(1, 1, 2, 2)).unwrap();
        assert_eq!(
            value.port_type(),
            PortType::image(Channels::One, SampleType::U16)
        );
        let bayer8 = frame(
            PixelFormat::Bayer8 {
                pattern: BayerPattern::Rggb,
            },
            4,
            4,
        );
        let Value::Raw(m) = region_value(bayer8, Rect::new(1, 1, 2, 2)).unwrap() else {
            panic!("a mosaic of bytes")
        };
        assert_eq!((m.pattern(), m.significant_bits()), (BayerPattern::Bggr, 8));
        // Planes of floats, each plane's region.
        let planes = frame(PixelFormat::PlanarF32 { planes: 3 }, 4, 4);
        let Value::Image(AnyImage::F32(image)) =
            region_value(planes, Rect::new(1, 2, 2, 2)).unwrap()
        else {
            panic!("floats")
        };
        assert_eq!(
            image.row(0),
            [9.0, 1_009.0, 2_009.0, 10.0, 1_010.0, 2_010.0]
        );
        // Beyond the frame, it is refused.
        let e = region_value(f, Rect::new(6, 0, 4, 2)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    }

    #[test]
    fn a_shape_fits_the_region_to_the_viewport_and_bins_what_it_can() {
        let raw = PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap();
        let params = PreviewParams {
            width: 640,
            height: 640,
            quality: 70,
            ..PreviewParams::default()
        };
        let whole = Rect::new(0, 0, 2_736, 1_824);
        let shape = Shape::of(raw, whole, &params, &Link::default());
        assert_eq!(
            (shape.region, shape.size, shape.bin, shape.quality),
            ((2_736, 1_824), (640, 427), 4, 70)
        );
        let link = Link {
            quality: Some(40),
            scale: 0.5,
        };
        let lowered = Shape::of(raw, whole, &params, &link);
        assert_eq!(
            (lowered.size, lowered.bin, lowered.quality),
            ((320, 213), 4, 40)
        );
        let small = Shape::of(raw, Rect::new(0, 0, 400, 300), &params, &Link::default());
        assert_eq!(
            (small.size, small.bin),
            ((400, 300), 1),
            "never larger than the region"
        );
        // The quality is capped by the link, never raised.
        let capped = Link {
            quality: Some(90),
            scale: 1.0,
        };
        assert_eq!(Shape::of(raw, whole, &params, &capped).quality, 70);
    }

    #[test]
    fn parameters_and_links_a_session_cant_take_are_refused() {
        assert!(PreviewParams::default().check().is_ok());
        for bad in [
            PreviewParams {
                width: 8,
                ..PreviewParams::default()
            },
            PreviewParams {
                height: 9_000,
                ..PreviewParams::default()
            },
            PreviewParams {
                quality: 0,
                ..PreviewParams::default()
            },
            PreviewParams {
                max_rate: 0.0,
                ..PreviewParams::default()
            },
            PreviewParams {
                max_rate: f64::NAN,
                ..PreviewParams::default()
            },
            PreviewParams {
                roi: Some(Rect::new(0, 0, 15, 64)),
                ..PreviewParams::default()
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        assert!(Link::default().check().is_ok());
        for bad in [
            Link {
                quality: None,
                scale: 0.0,
            },
            Link {
                quality: None,
                scale: 1.5,
            },
            Link {
                quality: Some(0),
                scale: 1.0,
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        let json = serde_json::to_value(PreviewParams::default()).unwrap();
        assert_eq!(json["max_rate"], 60.0);
        let back: PreviewParams = serde_json::from_value(json).unwrap();
        assert_eq!(back, PreviewParams::default());
        assert!(serde_json::from_str::<PreviewParams>(r#"{"zoom": 2}"#).is_err());
    }

    #[test]
    fn the_last_seconds_previews_give_the_rate_and_each_stages_mean() {
        let at = |ms: u64| MonoTime::from_duration(Duration::from_millis(ms));
        let times = |total| StageTimes {
            convert: 1.0,
            plan: 0.0,
            recipe: total - 1.0,
            total,
        };
        let mut recent = VecDeque::new();
        assert_eq!(window(&mut recent, at(0), times(5.0)).0, 0.0, "one alone");
        for i in 1..=10 {
            window(&mut recent, at(i * 100), times(5.0));
        }
        let (rate, mean) = window(&mut recent, at(1_100), times(16.0));
        assert_eq!(recent.len(), 11, "a second back, inclusive");
        assert!((rate - 10.0).abs() < 1e-9, "{rate}");
        assert!((mean.total - 6.0).abs() < 1e-9, "{mean:?}");
        assert_eq!(period(4.0), Duration::from_millis(250));
        assert_eq!(period(f64::MIN_POSITIVE), Duration::MAX);
    }
}
