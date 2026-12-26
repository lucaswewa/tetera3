//! The `preview` Thing (ADR-0021, ADR-0023): the live image's streams, its frames as JPEG,
//! the capture buffer, and the stream turned off and on.
//!
//! - **`mjpeg_stream` and `lores_mjpeg_stream`** ([`feed`](crate::feed)) and **`stream`**,
//!   the WebSocket ([`socket`](crate::socket)), listed in the Thing Description's links.
//! - **`stop_streaming`** turns the camera's stream off and stops every stream's session:
//!   once it returns, no stream hands its connection another frame, and the streams open
//!   stay open, sent nothing. **`start_streaming`** turns it on again, and their sessions
//!   with it. Both take the instrument lock (ADR-0012).
//! - **`stream_active`,** observed, is whether the camera streams, as its events tell.
//! - **`grab_jpeg`** is a stream's next preview, of a frame whose exposure began after the
//!   call, as a JPEG; **`grab_jpeg_size`**, its size.
//! - **The capture buffer:** `capture_to_memory` takes a frame into memory, taking the
//!   instrument lock; `clear_buffers` empties it; `captures` lists it; and `captured` tells
//!   each capture taken into it, whoever asked for it.
//! - **The node in the live view** ([`live`](crate::live), ADR-0034): `live_node`, kept,
//!   run on every preview; `live_nodes`, those it may be; and `live_node_error`, observed,
//!   why the last was taken out.

use crate::feed::{self, Feed, Part, StreamName};
use crate::live::{Live, LiveNode};
use crate::socket::{self, Sockets};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use teta_wot::PropValue;
use teta_wot::blob::Jpeg;
use teta_wot::http::{Endpoint, ShutdownToken, Subscriber};
use teta_wot::prelude::{
    Action, ActionCtx, ActionError, Blob, DataProperty, Event, EventSpec, FunctionalProperty,
    NoInput, Prop, Thing, ThingCtx, ThingDefinition,
};
use tetera_acquire::protocol::ClientState;
use tetera_acquire::{Acquisition, Captured, PreviewParams, SessionStats};
use tetera_api_core::forward::Forwarder;
use tetera_api_core::{Host, error, lock};
use tetera_core::{Cancel, Clock, Error, Result};
use tetera_ext_api::hal::CameraEvent;
use tetera_ext_api::job::{InstrumentLock, LockUse};
use tokio::sync::watch;

/// How long `grab_jpeg` waits for a stream's next preview, on the acquisition's clock,
/// before it fails: long enough for a session's first, whose recipe is planned first.
pub const GRAB_TIMEOUT: Duration = Duration::from_secs(30);

/// How much longer than the camera's exposure `capture_to_memory` waits for its frame, on
/// the acquisition's clock, before it fails.
pub const CAPTURE_MARGIN: Duration = Duration::from_secs(10);

/// A capture taken into memory, as `captured` tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Capture {
    /// Its id in the capture buffer.
    pub id: u64,
}

/// A stream open, as `streams` shows it: an MJPEG stream someone watches, or a WebSocket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StreamInfo {
    /// The stream: `mjpeg_stream`, `lores_mjpeg_stream`, or `stream`, the WebSocket.
    pub name: String,
    /// A WebSocket's number, from 1 since the server started; none for an MJPEG stream,
    /// which is one stream whoever watches it.
    pub id: Option<u64>,
    /// Who watches it: an MJPEG stream's viewers; 1, a WebSocket's client.
    pub viewers: usize,
    /// What its session makes.
    pub params: PreviewParams,
    /// Whether its session runs: not while the stream is off.
    pub running: bool,
    /// Whether its session waits with nothing to do, for a frame or to keep to its rate.
    pub waiting: bool,
    /// What its session has done since it started.
    pub stats: SessionStats,
    /// Previews handed to its connections: an MJPEG stream's since the server started.
    pub sent: u64,
    /// A WebSocket's previews that its socket hadn't taken yet, replaced by newer ones.
    pub dropped: u64,
    /// A WebSocket's previews sent and not yet acknowledged.
    pub in_flight: usize,
    /// A WebSocket's link's step: 0 at its best, up to 4 (ADR-0023).
    pub link_step: usize,
    /// A WebSocket's latency, in ms: from the last acknowledged preview's exposure's end to
    /// its acknowledgement.
    pub latency: Option<f64>,
}

/// `grab_jpeg`'s and `grab_jpeg_size`'s input.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Grab {
    /// The stream: `main`, `mjpeg_stream`'s, unless `lores`, `lores_mjpeg_stream`'s.
    stream_name: StreamName,
}

/// `capture_to_memory`'s input.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct CaptureToMemory {
    /// The most captures memory holds once this one is in it, at least 1: the oldest go
    /// first.
    #[schemars(range(min = 1))]
    buffer_max: u64,
}

impl Default for CaptureToMemory {
    fn default() -> Self {
        Self { buffer_max: 1 }
    }
}

/// The live image's Thing.
pub(crate) struct PreviewThing {
    acquisition: Arc<Acquisition>,
    clock: Arc<dyn Clock>,
    lock: Arc<dyn InstrumentLock>,
    /// Whether the stream is on: until `stop_streaming` turns it off, and from when
    /// `start_streaming` turns it on. Each stream reads it as it hands a frame on.
    on: watch::Sender<bool>,
    /// The MJPEG streams, by [`StreamName::index`].
    feeds: [Arc<Feed>; 2],
    sockets: Arc<Sockets>,
    stream_active: Prop<bool>,
    /// Held while `stream_active` is brought up to date, so the last to look sets it.
    following: Mutex<()>,
    captured: Event<Capture>,
    captures_told: Forwarder,
    camera_told: Forwarder,
    /// The node in the live view, which makes the preview's recipe.
    live: Arc<Live>,
}

impl PreviewThing {
    /// The Thing of `acquisition`'s streams, among `host`'s services.
    pub(crate) fn new(host: &Host, acquisition: Arc<Acquisition>) -> Self {
        let (on, watching) = watch::channel(true);
        let feeds = StreamName::ALL.map(|n| Feed::new(n, acquisition.clone(), watching.clone()));
        Self {
            live: Live::new(host, acquisition.clone()),
            clock: acquisition.clock().clone(),
            lock: host.jobs().lock(),
            stream_active: Prop::new(acquisition.is_streaming()),
            acquisition,
            on,
            feeds,
            sockets: Arc::default(),
            following: Mutex::new(()),
            captured: Event::new(),
            captures_told: Forwarder::new(),
            camera_told: Forwarder::new(),
        }
    }

    /// The MJPEG stream `name`.
    fn feed(&self, name: StreamName) -> &Arc<Feed> {
        &self.feeds[name.index()]
    }

    /// Every stream open.
    fn streams(&self) -> Vec<StreamInfo> {
        let mut streams: Vec<_> = self.feeds.iter().filter_map(|f| f.info()).collect();
        streams.extend(self.sockets.infos());
        streams
    }

    /// `stream_active` brought up to date, if it has changed: to `told`, as the camera's
    /// events tell it, else to whether the camera streams now.
    ///
    /// The camera says its stream has stopped from the stream's own thread, as the thread
    /// ends, so whether it streams may not say so yet: the event is taken at its word. Any
    /// event that comes late is followed by the next, as they come in order.
    fn follow(&self, told: Option<bool>) {
        let _following = feed::lock(&self.following);
        let streaming = told.unwrap_or_else(|| self.acquisition.is_streaming());
        if self.stream_active.get() != streaming {
            let _ = self.stream_active.set(streaming);
        }
    }

    /// Turns the camera's stream on, and the streams' sessions with it.
    fn turn_on(&self) -> Result<()> {
        let started = self.acquisition.start_stream();
        self.follow(None);
        started?;
        self.on.send_replace(true);
        self.feeds.iter().try_for_each(|f| f.turn(true))
    }

    /// Turns the camera's stream off, and stops every stream's session: once it returns, no
    /// stream hands its connection another frame, and each session has stopped.
    fn turn_off(&self) -> Result<()> {
        let stopped = self.acquisition.stop_stream();
        self.follow(None);
        stopped?;
        // Waits for any stream handing a frame on: none is, from here.
        self.on.send_replace(false);
        for feed in &self.feeds {
            feed.turn(false)?;
        }
        self.sockets.stop_all();
        Ok(())
    }

    /// The stream `name`'s next preview, of a frame whose exposure began after the call:
    /// [`ErrorKind::NotFound`](tetera_core::ErrorKind) while the camera doesn't stream or
    /// once it is turned off, and a timeout past [`GRAB_TIMEOUT`] on the clock.
    async fn grab(&self, ctx: &ActionCtx, name: StreamName) -> Result<Part> {
        if !self.acquisition.is_streaming() {
            let why = self.acquisition.stream_error();
            let why = why.map_or_else(String::new, |why| format!(": {why}"));
            return Err(Error::not_found(format!(
                "the camera doesn't stream{why}; `start_streaming` turns it on"
            )));
        }
        let since = self.clock.now();
        let mut on = self.on.subscribe();
        let mut viewer = self.feed(name).join()?;
        let woken = Cancel::new();
        let waited = {
            let (clock, cancel) = (self.clock.clone(), woken.clone());
            let deadline = since.saturating_add(GRAB_TIMEOUT);
            tokio::task::spawn_blocking(move || clock.wait_until(deadline, &cancel))
        };
        let next = async {
            while let Some(part) = viewer.next().await {
                if part.exposure_start >= since {
                    return Some(part);
                }
            }
            None
        };
        let grabbed = tokio::select! {
            part = next => part.ok_or_else(|| Error::internal("the stream has gone")),
            _ = waited => Err(Error::timeout(format!(
                "no preview of {} came within {GRAB_TIMEOUT:?}", name.stream()
            ))),
            _ = on.wait_for(|on| !*on) => Err(Error::not_found("the stream was turned off")),
            _ = ctx.cancelled() => Err(Error::cancelled("the grab was cancelled")),
        };
        woken.cancel();
        grabbed
    }

    async fn start_streaming(self: Arc<Self>, ctx: ActionCtx) -> Result<(), ActionError> {
        let claim = lock::claim(
            &ctx,
            "preview.start_streaming",
            "Starting the stream",
            &owner(&ctx),
        );
        let _held = lock::hold(self.lock.clone(), LockUse::Exclusive, claim).await?;
        let started = ctx.blocking(move |_| self.turn_on()).await;
        started.map_err(error::action)
    }

    async fn stop_streaming(self: Arc<Self>, ctx: ActionCtx) -> Result<(), ActionError> {
        let claim = lock::claim(
            &ctx,
            "preview.stop_streaming",
            "Stopping the stream",
            &owner(&ctx),
        );
        let _held = lock::hold(self.lock.clone(), LockUse::Exclusive, claim).await?;
        let stopped = ctx.blocking(move |_| self.turn_off()).await;
        stopped.map_err(error::action)
    }

    async fn grab_jpeg(
        self: Arc<Self>,
        ctx: ActionCtx,
        grab: Grab,
    ) -> Result<Blob<Jpeg>, ActionError> {
        let part = self
            .grab(&ctx, grab.stream_name)
            .await
            .map_err(error::action)?;
        Ok(Blob::from_bytes(part.jpeg()))
    }

    async fn grab_jpeg_size(
        self: Arc<Self>,
        ctx: ActionCtx,
        grab: Grab,
    ) -> Result<u64, ActionError> {
        let part = self
            .grab(&ctx, grab.stream_name)
            .await
            .map_err(error::action)?;
        Ok(part.jpeg().len() as u64)
    }

    async fn capture_to_memory(
        self: Arc<Self>,
        ctx: ActionCtx,
        input: CaptureToMemory,
    ) -> Result<u64, ActionError> {
        let title = "Capturing a frame to memory";
        let claim = lock::claim(&ctx, "preview.capture_to_memory", title, &owner(&ctx));
        let _held = lock::hold(self.lock.clone(), LockUse::Exclusive, claim).await?;
        let most = usize::try_from(input.buffer_max).unwrap_or(usize::MAX);
        let exposure = (self.acquisition.camera()).map_or(Duration::ZERO, |c| c.config().exposure);
        let timeout = exposure.saturating_add(CAPTURE_MARGIN);
        let acquisition = self.acquisition.clone();
        let captured = blocking(&ctx, move |cancel| {
            acquisition.capture_to_memory(most, timeout, cancel)
        });
        captured.await.map_err(error::action)
    }

    /// What starting needs: each capture told, and the camera's stream followed.
    fn begin(self: &Arc<Self>) {
        let thing: Weak<PreviewThing> = Arc::downgrade(self);
        let told = self.acquisition.subscribe_captures();
        let telling = self
            .captures_told
            .start("preview captures", told, move |c: Captured| {
                let told = |t: Arc<PreviewThing>| t.captured.emit(Capture { id: c.id });
                thing.upgrade().map(told).is_some()
            });
        if let Err(e) = telling {
            tracing::error!("`captured` won't be told: {e}");
        }
        if let Some(camera) = self.acquisition.camera() {
            let thing: Weak<PreviewThing> = Arc::downgrade(self);
            let events = camera.subscribe();
            let following = self
                .camera_told
                .start("preview camera", events, move |event| {
                    let told = match event {
                        CameraEvent::Started => true,
                        CameraEvent::Stopped => false,
                        _ => return thing.strong_count() > 0,
                    };
                    thing.upgrade().map(|t| t.follow(Some(told))).is_some()
                });
            if let Err(e) = following {
                tracing::error!("`stream_active` won't follow the camera: {e}");
            }
        }
        self.follow(None);
    }

    /// What stopping needs: every stream's session stopped, in this thread.
    fn end(&self) {
        for feed in &self.feeds {
            let _ = feed.turn(false);
        }
        self.sockets.stop_all();
    }
}

/// Who an action's claim on the instrument lock is for: the principal of the request that
/// started it, or the app, as a workflow's run is when none is named.
fn owner(ctx: &ActionCtx) -> String {
    ctx.principal().id().unwrap_or("app").to_owned()
}

/// Runs `work` off the async threads, in the invocation's context, so that its log keeps
/// what `work` logs; `work` is given a cancel that is cancelled when the invocation is.
/// What `work` gives. P1.17's, in `tetera-api-devices`.
async fn blocking<R, F>(ctx: &ActionCtx, work: F) -> R
where
    F: FnOnce(&Cancel) -> R + Send + 'static,
    R: Send + 'static,
{
    let cancel = Cancel::new();
    let given = cancel.clone();
    let working = ctx.blocking(move |_| work(&given));
    tokio::pin!(working);
    let mut asked = false;
    loop {
        tokio::select! {
            done = &mut working => return done,
            _ = ctx.cancelled(), if !asked => {
                asked = true;
                cancel.cancel();
            }
        }
    }
}

/// A read-only property whose value `value` gives.
fn read_only<V: PropValue>(
    value: impl Fn(&PreviewThing) -> V + Send + Sync + 'static,
) -> FunctionalProperty<PreviewThing, V> {
    FunctionalProperty::<PreviewThing, V>::blocking_getter(move |t| Ok(value(t))).read_only()
}

/// The MJPEG stream `name`'s endpoint, listed in the Thing Description's links.
fn mjpeg(name: StreamName, description: &str) -> Endpoint<PreviewThing> {
    Endpoint::new("get", name.stream(), move |thing: Arc<PreviewThing>| {
        move |shutdown: ShutdownToken| {
            let thing = thing.clone();
            async move { feed::respond(thing.feed(name), shutdown) }
        }
    })
    .name(name.stream())
    .description(description)
    .link("alternate", Some(feed::MJPEG))
}

impl Thing for PreviewThing {
    fn definition() -> ThingDefinition<Self> {
        let stream_active = DataProperty::new(|t: &PreviewThing| &t.stream_active)
            .read_only()
            .doc(
                "Whether the camera streams.\n\nTrue while its frames reach the streams: false \
                 once `stop_streaming` turns it off, or the camera's stream fails, and true again \
                 once `start_streaming` turns it on. Observed.",
            );
        let stream_error = read_only(|t| t.acquisition.stream_error()).doc(
            "Why the camera's stream last failed to start.\n\nNone if it hasn't failed since it \
             last started.",
        );
        let streams = read_only(|t| t.streams()).doc(
            "The streams open.\n\nEach MJPEG stream someone watches, and each WebSocket: what its \
             session makes and has done, whether it runs and waits, the previews it has sent, \
             and a WebSocket's link, frames in flight and latency.",
        );
        let captures = read_only(|t| t.acquisition.captures().ids()).doc(
            "The captures held in memory.\n\nTheir ids, oldest first, as `captured` told them.",
        );
        let live_node =
            FunctionalProperty::<PreviewThing, Option<LiveNode>>::blocking_getter(|t| {
                Ok(t.live.get())
            })
            .blocking_setter(|t, node: Option<LiveNode>| {
                let value = serde_json::to_value(&node).ok();
                (t.live.set(node)).map_err(|e| error::property(e, value.as_ref()))
            })
            .default_value(None)
            .doc(
                "The node in the live view.\n\nA registered node's id and its parameters, or none, \
                 as a reset gives: one of `live_nodes`, run on every preview after it is resized \
                 and before the display transform, so on the small image, live. Kept, for the \
                 next start. A node that fails is taken out, as `live_node_error` says, and the \
                 live view goes on without it; a slow one lowers the streams' rates.",
            );
        let live_nodes = read_only(|t| t.live.nodes()).doc(
            "The nodes the live view can run.\n\nOf each node registered, its latest version, if \
             it may run live, takes one input, an image, and gives one image: its id, version, \
             summary, parameters' schema, and the extension that registered it.",
        );
        let live_node_error = DataProperty::new(|t: &PreviewThing| &t.live.error)
            .read_only()
            .doc(
                "Why the node in the live view was last taken out.\n\nThe node, and what failed: \
                 the node itself, as a preview planned or ran with it, or, at a start, its being \
                 no longer registered or one the live view can run. None until one is, and \
                 again once a node is chosen. Observed.",
            );
        let start_streaming =
            Action::new(|t: Arc<PreviewThing>, ctx, _: NoInput| t.start_streaming(ctx))
                .global_lock(false)
                .doc(
                    "Turns the stream on.\n\nThe camera's stream, and the session of every stream \
                     open, so that their frames come again. Nothing, if it is on. It takes the \
                     instrument lock.",
                );
        let stop_streaming =
            Action::new(|t: Arc<PreviewThing>, ctx, _: NoInput| t.stop_streaming(ctx))
                .global_lock(false)
                .doc(
                    "Turns the stream off.\n\nThe camera's stream, and the session of every stream \
                     open: once it has, no stream is sent another frame. The streams open stay \
                     open, until it is turned on. It takes the instrument lock.",
                );
        let grab_jpeg = Action::new(|t: Arc<PreviewThing>, ctx, grab: Grab| t.grab_jpeg(ctx, grab))
            .global_lock(false)
            .doc(
                "A stream's next preview, as a JPEG.\n\nOf a frame whose exposure began after the \
                 call: `main`, `mjpeg_stream`'s, unless `lores`. It fails while the stream is \
                 off.",
            );
        let grab_jpeg_size =
            Action::new(|t: Arc<PreviewThing>, ctx, grab: Grab| t.grab_jpeg_size(ctx, grab))
                .global_lock(false)
                .doc(
                    "The size of a stream's next preview, in bytes.\n\nAs `grab_jpeg` gives it: a \
                     JPEG's size grows with its detail, so it is a cheap measure of sharpness.",
                );
        let capture_to_memory = Action::new(|t: Arc<PreviewThing>, ctx, input: CaptureToMemory| {
            t.capture_to_memory(ctx, input)
        })
        .global_lock(false)
        .doc(
            "Captures a frame into memory.\n\nThe first the camera exposes from now, or a snap \
             while the stream is off: its id, as `captures` lists it and `captured` tells it. \
             Memory then holds at most `buffer_max` captures, the oldest going first. It takes \
             the instrument lock.",
        );
        let clear_buffers = Action::new(|t: Arc<PreviewThing>, _ctx, _: NoInput| async move {
            t.acquisition.captures().clear();
            Ok::<_, ActionError>(())
        })
        .global_lock(false)
        .doc("Empties memory of captures.\n\nEvery capture held, whoever took it.");
        let captured = EventSpec::new(|t: &PreviewThing| &t.captured).doc(
            "A capture was taken into memory.\n\nIts id, as each is taken, whoever asked for it: \
             the live image flashes at it.",
        );
        let stream = Endpoint::binary_stream::<ClientState, _, _>(
            socket::STREAM,
            |t: Arc<PreviewThing>, subscriber: Subscriber<ClientState>| {
                let (acquisition, sockets) = (t.acquisition.clone(), t.sockets.clone());
                socket::serve(acquisition, sockets, t.on.subscribe(), subscriber)
            },
        )
        .name(socket::STREAM)
        .description(
            "The live preview: a WebSocket of frames, each a 96-byte header and a JPEG \
             (ADR-0023). The client sends its whole state as JSON, `{\"width\", \"height\", \
             \"roi\", \"quality\", \"max_rate\", \"ack\"}`, when it changes and once it has \
             painted each frame, by its sequence number; no more than two frames go \
             unacknowledged.",
        );
        ThingDefinition::new("Preview")
            .description(
                "The live image: its MJPEG streams, its WebSocket, its frames as JPEG, the capture \
                 buffer, the stream turned off and on, and the node in the live view.",
            )
            .property("stream_active", stream_active)
            .property("stream_error", stream_error)
            .property("streams", streams)
            .property("captures", captures)
            .property("live_node", live_node)
            .property("live_nodes", live_nodes)
            .property("live_node_error", live_node_error)
            .action("start_streaming", start_streaming)
            .action("stop_streaming", stop_streaming)
            .action("grab_jpeg", grab_jpeg)
            .action("grab_jpeg_size", grab_jpeg_size)
            .action("capture_to_memory", capture_to_memory)
            .action("clear_buffers", clear_buffers)
            .event("captured", captured)
            .endpoint(mjpeg(
                StreamName::Main,
                "The live preview within 1920 × 1280, as multipart/x-mixed-replace: its first \
                 bytes at once, then each preview as it comes, at most 30 a second.",
            ))
            .endpoint(mjpeg(
                StreamName::Lores,
                "The live preview within 320 × 240, as multipart/x-mixed-replace: its first bytes \
                 at once, then each preview as it comes, at most 30 a second.",
            ))
            .endpoint(stream)
    }

    async fn start(self: Arc<Self>, _ctx: ThingCtx) -> anyhow::Result<()> {
        tokio::task::spawn_blocking(move || self.begin()).await?;
        Ok(())
    }

    async fn stop(self: Arc<Self>, _ctx: ThingCtx) {
        self.captures_told.stop().await;
        self.camera_told.stop().await;
        let _ = tokio::task::spawn_blocking(move || self.end()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_actions_inputs_take_their_defaults() {
        let grab: Grab = serde_json::from_str("{}").unwrap();
        assert_eq!(grab.stream_name, StreamName::Main);
        let grab: Grab = serde_json::from_str(r#"{"stream_name": "lores"}"#).unwrap();
        assert_eq!(grab.stream_name, StreamName::Lores);
        assert!(serde_json::from_str::<Grab>(r#"{"stream_name": "high"}"#).is_err());
        assert!(serde_json::from_str::<Grab>(r#"{"name": "main"}"#).is_err());
        let capture: CaptureToMemory = serde_json::from_str("{}").unwrap();
        assert_eq!(capture.buffer_max, 1);
        let capture: CaptureToMemory = serde_json::from_str(r#"{"buffer_max": 3}"#).unwrap();
        assert_eq!(capture.buffer_max, 3);
    }
}
