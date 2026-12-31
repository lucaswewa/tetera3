//! The `preview` Thing, served in process by teta-wot's server on a port the system picks,
//! under the API's prefix, over the HAL's fake camera on a manual clock, its previews made by
//! the stock nodes' recipe on the CPU, and read through P1.16's client: the MJPEG streams and
//! their shared sessions, the WebSocket's protocol, the stream turned off and on, the frames
//! as JPEG, and the capture buffer.
//!
//! The camera exposes a frame every 37 ms from the clock's start, the frame `k` from
//! `37 k` ms to `37 (k + 1)`. Each stream's session makes a preview of each frame, as 37 ms
//! is longer than its rate's period. A test steps the clock from one frame's end to the next,
//! and waits, after each, until every session waits with nothing to do and the clock counts
//! every wait, so that what each stream has done is exact.

mod common;

use common::jpeg_size;
use serde_json::{Value, json};
use std::io::ErrorKind as IoErrorKind;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use teta_wot::prelude::ThingServer;
use teta_wot::server::ServeError;
use tetera_acquire::protocol::Header;
use tetera_acquire::{Acquisition, Shape};
use tetera_api_core::{API_PREFIX, Host};
use tetera_api_media::{BOUNDARY, Capture, LORES_SIZE, StreamInfo};
use tetera_client::mjpeg::Frames;
use tetera_client::socket::BinaryStream;
use tetera_client::td::{BINARY, MJPEG};
use tetera_client::{Client, Invocation, Kind, Status, Thing as Remote};
use tetera_compute::Compute;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Cancel, Clock, ManualClock, MonoTime};
use tetera_ext_api::extension::{self, About};
use tetera_ext_api::hal::Camera;
use tetera_ext_api::hal::fake::{CameraFault, FakeCamera};
use tetera_ext_api::job::{Claim, FakeJobService, JobService};
use tetera_ext_api::semver::Version;
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_pipeline::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// How long a test waits for what it expects, in real time, before it fails: a safety net on
/// a loaded machine, never a measure.
const NET: Duration = Duration::from_secs(30);

/// The fake camera's exposure, and so the time between its frames: 37 ms.
const FRAME: u64 = 37;

/// The fake camera's frame: 640 × 480.
const FRAME_SIZE: (u32, u32) = (640, 480);

/// `n` ms from the clock's start.
fn ms(n: u64) -> MonoTime {
    MonoTime::from_duration(Duration::from_millis(n))
}

/// An engine of the stock nodes, on the CPU, as the server's is without a GPU.
fn engine() -> Arc<Engine> {
    let mut registrar = Registrar::new();
    let about = About::new("tetera.test", "The media tests", Version::new(1, 0, 0));
    let install = extension::from_fn(about, tetera_nodes_stock::register);
    registrar.install(&install).unwrap();
    let compute = Arc::new(Compute::cpu_only().unwrap());
    Arc::new(Engine::new(registrar.nodes().clone(), compute))
}

/// The fake camera on a manual clock, an acquisition of its frames, and `preview`, served.
struct Bench {
    clock: ManualClock,
    camera: Arc<FakeCamera>,
    acquisition: Arc<Acquisition>,
    jobs: Arc<FakeJobService>,
    at: SocketAddr,
    client: Client,
    preview: Remote,
    stop: Option<oneshot::Sender<()>>,
    serving: Option<JoinHandle<Result<(), ServeError>>>,
}

impl Bench {
    async fn start() -> Bench {
        // Invocations' logs, as the server keeps them; nothing on the console.
        let layer = teta_wot::logging::invocation_log_layer(false);
        let _ = tracing_subscriber::registry().with(layer).try_init();
        let fakes = FakeInstrument::new();
        let clock = fakes.clock.clone();
        let time: Arc<dyn Clock> = Arc::new(clock.clone());
        let camera = fakes.camera.clone();
        let mut config = camera.config();
        config.exposure = Duration::from_millis(FRAME);
        camera.configure(&config).unwrap();
        let acquisition = Acquisition::start(Some(camera.clone()), engine(), time.clone());
        let acquisition = Arc::new(acquisition.unwrap());
        acquisition.set_preview_recipe(|shape: &Shape| {
            tetera_nodes_stock::preview::recipe(shape.format, shape.size, shape.bin, shape.quality)
        });
        let jobs = Arc::new(FakeJobService::new(time.clone()));
        let registrar = Arc::new(Registrar::new());
        let host = Host::builder(registrar, fakes.instrument(), jobs.clone(), time)
            .service(acquisition.clone())
            .build();
        let set = tetera_api_media::things(&host);
        assert_eq!(set.names(), ["preview"]);
        let server = (set.add_to(ThingServer::builder().api_prefix(API_PREFIX)))
            .build()
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve_with(listener, async {
            let _ = stopped.await;
        }));
        let client = Client::at(at);
        let preview = client.thing("preview").await.unwrap();
        Bench {
            clock,
            camera,
            acquisition,
            jobs,
            at,
            client,
            preview,
            stop: Some(stop),
            serving: Some(serving),
        }
    }

    /// The streams open, as `streams` says.
    async fn streams(&self) -> Vec<StreamInfo> {
        self.preview.read("streams").await.unwrap()
    }

    /// The WebSockets open, as `streams` says.
    async fn sockets(&self) -> Vec<StreamInfo> {
        let streams = self.streams().await;
        streams.into_iter().filter(|s| s.name == "stream").collect()
    }

    /// The sent counts of the streams open, in order.
    async fn sent(&self) -> Vec<u64> {
        self.streams().await.iter().map(|s| s.sent).collect()
    }

    /// Waits until every session running waits with nothing to do, and the clock counts
    /// their waits, the camera's stream's and `others` more, and no more: the streams then.
    async fn settle(&self, others: usize) -> Vec<StreamInfo> {
        let settled = tokio::time::timeout(NET, async {
            loop {
                let streams = self.streams().await;
                let running = streams.iter().filter(|s| s.running).count();
                let quiet = streams.iter().all(|s| !s.running || s.waiting);
                let n = usize::from(self.acquisition.is_streaming()) + running + others;
                if quiet && self.clock.waiting() == n {
                    // Looked at again, as a wait may have ended in between.
                    let again = self.streams().await;
                    if again == streams && self.clock.waiting() == n {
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

    /// Settled, with `others` more waits, and the clock moved on to `t` ms: nothing settles
    /// after, as a wait of the others may end.
    async fn step(&self, t: u64, others: usize) {
        self.settle(others).await;
        self.clock.advance_to(ms(t));
    }

    /// The clock moved on to `t` ms, settled before and after with `others` more waits.
    async fn to(&self, t: u64, others: usize) -> Vec<StreamInfo> {
        self.step(t, others).await;
        self.settle(others).await
    }

    /// The action `name` invoked with `input`.
    async fn invoke(&self, name: &str, input: Value) -> Invocation {
        self.preview.invoke(name, input).await.unwrap()
    }

    /// Waits for `invocation` to end.
    async fn ended(&self, invocation: &mut Invocation) {
        let ended = tokio::time::timeout(NET, invocation.wait()).await;
        assert!(ended.is_ok(), "{:?} didn't end", invocation.record());
    }

    /// Runs the action `name` with `input`: its output.
    async fn run(&self, name: &str, input: Value) -> Value {
        let ran = tokio::time::timeout(NET, self.preview.run::<Value>(name, input)).await;
        ran.expect("it ended").unwrap()
    }

    /// The bytes of the Blob that `invocation` gave.
    async fn blob(&self, invocation: &Invocation) -> Vec<u8> {
        let output = invocation.record().output.clone().expect("a Blob");
        let href = output["href"].as_str().expect("a Blob's href");
        let id = href.rsplit_once("blob/").expect("a Blob's own").1;
        let answer = self.client.get(&format!("blob/{id}")).await.unwrap();
        assert_eq!(answer.header("content-type"), Some("image/jpeg"));
        answer.bytes().to_vec()
    }

    /// The MJPEG stream `name`'s frames.
    async fn mjpeg(&self, name: &str) -> Frames {
        self.preview.mjpeg(name).await.unwrap()
    }

    /// A WebSocket to `stream`, sent `state` first, once `streams` shows it has taken it.
    async fn socket(&self, state: Value) -> BinaryStream {
        let before = self.sockets().await.len();
        let socket = self
            .preview
            .binary("stream", Some(state.clone()))
            .await
            .unwrap();
        let width = state.get("width").and_then(Value::as_u64);
        self.until(|streams| {
            let sockets: Vec<_> = streams.iter().filter(|s| s.name == "stream").collect();
            sockets.len() == before + 1
                && width.is_none_or(|w| u64::from(sockets[before].params.width) == w)
        })
        .await;
        socket
    }

    /// Waits until `streams` holds as `check` says: the streams then.
    async fn until(&self, check: impl Fn(&[StreamInfo]) -> bool) -> Vec<StreamInfo> {
        let waited = tokio::time::timeout(NET, async {
            loop {
                let streams = self.streams().await;
                if check(&streams) {
                    return streams;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        });
        waited.await.expect("the streams came to it")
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

/// The next frame of the WebSocket `socket`: its header and its JPEG.
async fn message(socket: &mut BinaryStream) -> (Header, Vec<u8>) {
    let next = tokio::time::timeout(NET, socket.next())
        .await
        .expect("a frame came");
    let bytes = next.unwrap().expect("the socket is open");
    let (header, jpeg) = Header::parse(&bytes).unwrap();
    (header, jpeg.to_vec())
}

/// The problem an invocation that failed ended with: its status, and what it said.
fn problem(invocation: &Invocation) -> (Option<u16>, String) {
    let record = invocation.record();
    assert_eq!(record.status, Status::Error, "{record:?}");
    let problem = record.error.clone().expect("a problem");
    (problem.status, problem.detail.unwrap_or_default())
}

#[tokio::test(flavor = "multi_thread")]
async fn its_description_links_both_mjpeg_streams_and_the_websocket() {
    let bench = Bench::start().await;
    let td = bench.preview.description();
    for name in ["mjpeg_stream", "lores_mjpeg_stream"] {
        let link = td.link(MJPEG, name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(link.rel.as_deref(), Some("alternate"));
        let path = format!("{API_PREFIX}/preview/{name}");
        assert!(link.href.ends_with(&path), "{}", link.href);
    }
    let socket = td.link(BINARY, "stream").expect("the WebSocket");
    assert_eq!(socket.subprotocol.as_deref(), Some("websocket"));
    let parameters = socket.rest["parameters"].to_string();
    for field in ["width", "height", "roi", "quality", "max_rate", "ack"] {
        assert!(
            parameters.contains(&format!("\"{field}\"")),
            "{field} in {parameters}"
        );
    }
    for property in ["stream_active", "stream_error", "streams", "captures"] {
        assert!(td.properties.contains_key(property), "{property}");
    }
    for action in [
        "start_streaming",
        "stop_streaming",
        "grab_jpeg",
        "grab_jpeg_size",
        "capture_to_memory",
        "clear_buffers",
    ] {
        assert!(td.actions.contains_key(action), "{action}");
    }
    assert!(td.events.contains_key("captured"));
    assert!(bench.preview.read::<bool>("stream_active").await.unwrap());
    let error: Option<String> = bench.preview.read("stream_error").await.unwrap();
    assert_eq!(error, None);
    assert!(bench.streams().await.is_empty());
    bench.stop().await;
}

/// The bytes of a response to `GET path` on `at`, as they come, up to its body's first
/// chunk: a line's end, chunked, as the body's length isn't known.
async fn first_bytes(at: SocketAddr, path: &str) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(at).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {at}\r\nAccept: {MJPEG}\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut got = Vec::new();
    let mut chunk = [0u8; 4096];
    let read = async {
        while !String::from_utf8_lossy(&got).contains("\r\n\r\n2\r\n\r\n\r\n") {
            match stream.read(&mut chunk).await {
                Ok(0) => break,
                Ok(n) => got.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == IoErrorKind::Interrupted => {}
                Err(e) => panic!("{e}"),
            }
        }
    };
    tokio::time::timeout(NET, read)
        .await
        .expect("its first bytes came");
    (stream, String::from_utf8_lossy(&got).into_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mjpeg_stream_sends_its_first_bytes_at_once_and_its_viewers_share_one_session() {
    let bench = Bench::start().await;
    // Before any frame: the clock hasn't moved, so the camera has exposed none.
    let path = format!("{API_PREFIX}/preview/mjpeg_stream");
    let (raw, said) = first_bytes(bench.at, &path).await;
    let head = said.to_ascii_lowercase();
    assert!(head.starts_with("http/1.1 200"), "{said}");
    let content_type = format!("content-type: multipart/x-mixed-replace; boundary={BOUNDARY}");
    assert!(head.contains(&content_type), "{said}");
    assert!(head.contains("cache-control: no-store"), "{said}");
    assert_eq!(bench.streams().await.len(), 1);
    drop(raw);
    bench.until(|streams| streams.is_empty()).await;

    // A viewer's stream parses, part by part, each a preview of the newest frame.
    let mut a = bench.mjpeg("mjpeg_stream").await;
    let streams = bench.to(FRAME, 0).await;
    assert_eq!(streams.len(), 1, "{streams:?}");
    assert_eq!((streams[0].viewers, streams[0].stats.previews), (1, 1));
    let first = frame(&mut a).await;
    assert_eq!(
        jpeg_size(&first),
        FRAME_SIZE,
        "within 1920 × 1280, not larger"
    );
    // A second viewer is shown the newest at once, and shares the session.
    let mut b = bench.mjpeg("mjpeg_stream").await;
    assert_eq!(frame(&mut b).await, first);
    let streams = bench.to(2 * FRAME, 0).await;
    assert_eq!(
        (streams[0].viewers, streams[0].stats.previews),
        (2, 2),
        "{streams:?}"
    );
    let (one, two) = (frame(&mut a).await, frame(&mut b).await);
    assert_eq!(one, two, "the same part");
    assert_ne!(one, first, "of the next frame");
    // Each part was handed to each viewer once: a the first and the next, b the newest
    // when it came, and the next.
    assert_eq!(bench.sent().await, [4]);
    // The small one is its own.
    let mut lores = bench.mjpeg("lores_mjpeg_stream").await;
    let streams = bench.to(3 * FRAME, 0).await;
    assert_eq!(streams.len(), 2, "{streams:?}");
    assert_eq!(jpeg_size(&frame(&mut lores).await), LORES_SIZE);
    assert_eq!(jpeg_size(&frame(&mut a).await), FRAME_SIZE);
    // Its session is let go once its last viewer has gone.
    drop(a);
    let main = |s: &StreamInfo| s.name == "mjpeg_stream";
    let streams = bench
        .until(|s| s.iter().any(|s| main(s) && s.viewers == 1))
        .await;
    assert!(streams.iter().all(|s| s.running), "{streams:?}");
    drop(b);
    let streams = bench.until(|s| s.len() == 1).await;
    assert_eq!(streams[0].name, "lores_mjpeg_stream");
    bench.settle(0).await;
    drop(lores);
    bench.until(|s| s.is_empty()).await;
    // The camera's stream's wait alone.
    bench.settle(0).await;
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_the_stream_off_stops_every_streams_frames_and_turning_it_on_brings_them_back() {
    let bench = Bench::start().await;
    let mut active = bench
        .preview
        .observe::<bool>("stream_active")
        .await
        .unwrap();
    let mut mjpeg = bench.mjpeg("mjpeg_stream").await;
    let mut socket = bench.socket(json!({"width": 320, "height": 240})).await;
    // Three frames: the WebSocket's client acknowledges none, so it is sent two, and the
    // third is held back.
    for k in 1..=3 {
        bench.to(k * FRAME, 0).await;
        frame(&mut mjpeg).await;
    }
    let (first, _) = message(&mut socket).await;
    assert_eq!(first.exposure_start, ms(0));
    message(&mut socket).await;
    let streams = bench.streams().await;
    assert_eq!(
        (streams[1].stats.previews, streams[1].in_flight),
        (3, 2),
        "{streams:?}"
    );

    // Off: the camera's stream, and every stream's session, once it has returned.
    bench.run("stop_streaming", json!({})).await;
    assert!(!bench.preview.read::<bool>("stream_active").await.unwrap());
    let observed = tokio::time::timeout(NET, active.until(|on| !*on)).await;
    assert!(!observed.expect("observed").unwrap());
    let streams = bench.streams().await;
    assert_eq!(streams.len(), 2, "both stay open: {streams:?}");
    assert!(streams.iter().all(|s| !s.running), "{streams:?}");
    assert_eq!(bench.sent().await, [3, 2]);
    // A second, then: nothing waits on the clock, and nothing is made or sent.
    let off = 3 * FRAME + 1_000;
    let quiet = bench.to(off, 0).await;
    assert_eq!(
        bench.clock.waiting(),
        0,
        "neither the camera's stream nor a session waits"
    );
    assert_eq!(quiet.iter().map(|s| s.sent).collect::<Vec<_>>(), [3, 2]);
    // A viewer that comes while it is off is sent its first bytes, and nothing more.
    let mut late = bench.mjpeg("mjpeg_stream").await;
    let streams = bench.until(|s| s.iter().any(|s| s.viewers == 2)).await;
    assert!(streams.iter().all(|s| !s.running), "{streams:?}");
    // There is no next preview to grab.
    let mut grab = bench.invoke("grab_jpeg", json!({})).await;
    bench.ended(&mut grab).await;
    let (_, detail) = problem(&grab);
    assert!(detail.starts_with("not_found: "), "{detail}");
    assert!(detail.contains("doesn't stream"), "{detail}");

    // On: every session again, and the next frame reaches every stream.
    bench.run("start_streaming", json!({})).await;
    let observed = tokio::time::timeout(NET, active.until(|on| *on)).await;
    assert!(observed.expect("observed").unwrap());
    let streams = bench
        .until(|s| s.len() == 2 && s.iter().all(|s| s.running))
        .await;
    let made: u64 = streams.iter().map(|s| s.stats.previews).sum();
    assert_eq!(made, 0, "new sessions");
    // One who comes before the next frame is shown nothing from before.
    let mut fresh = bench.mjpeg("mjpeg_stream").await;
    bench.until(|s| s.iter().any(|s| s.viewers == 3)).await;
    bench.to(off + FRAME, 0).await;
    let again = frame(&mut mjpeg).await;
    assert_eq!(jpeg_size(&again), FRAME_SIZE);
    assert_eq!(frame(&mut late).await, again);
    assert_eq!(frame(&mut fresh).await, again);
    // The WebSocket's first frame since is of a frame exposed after it was turned on: what
    // was held back went with the session that made it.
    let (next, jpeg) = message(&mut socket).await;
    assert_eq!(next.exposure_start, ms(off));
    assert!(next.seq > first.seq + 2);
    assert_eq!(jpeg_size(&jpeg), (320, 240));
    bench.until(|s| s.iter().map(|s| s.sent).eq([6, 3])).await;
    // Nothing turns it on twice, or off twice.
    bench.run("start_streaming", json!({})).await;
    assert!(bench.acquisition.is_streaming());
    bench.run("stop_streaming", json!({})).await;
    bench.run("stop_streaming", json!({})).await;
    assert!(!bench.acquisition.is_streaming());
    socket.close().await.unwrap();
    bench.until(|s| s.iter().all(|s| s.name != "stream")).await;
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_websocket_client_gets_two_frames_until_it_acknowledges_them() {
    let bench = Bench::start().await;
    let state = json!({"width": 64, "height": 64, "quality": 70});
    let mut socket = bench.socket(state.clone()).await;
    bench.to(FRAME, 0).await;
    let (a, jpeg) = message(&mut socket).await;
    assert_eq!(
        (a.width, a.height, a.quality, a.lowered),
        (64, 48, 70, false)
    );
    assert_eq!(jpeg_size(&jpeg), (64, 48));
    assert_eq!(
        (a.seq, a.exposure_start, a.exposure_end),
        (0, ms(0), ms(FRAME))
    );
    assert_eq!(a.sent_utc_us, a.exposure_end_utc_us, "sent as it was made");
    assert_eq!(a.latency_us, None, "none acknowledged yet");
    assert_eq!(a.shown.unwrap().frame, FRAME_SIZE);
    bench.to(2 * FRAME, 0).await;
    let (b, _) = message(&mut socket).await;
    assert_eq!(b.seq, a.seq + 1);
    // A third is made, and held back: two are in flight.
    let streams = bench.to(3 * FRAME, 0).await;
    let s = &streams[0];
    assert_eq!(
        (s.stats.previews, s.sent, s.in_flight),
        (3, 2, 2),
        "{streams:?}"
    );
    // Acknowledged at 111 ms, a's latency is 74 ms, and the third goes at once.
    let mut acked = state.clone();
    acked["ack"] = json!(a.seq);
    socket.set(acked).await.unwrap();
    let (c, _) = message(&mut socket).await;
    assert_eq!(c.seq, b.seq + 1);
    assert_eq!(c.latency_us, Some(74_000));
    assert_eq!(
        c.sent_utc_us, c.exposure_end_utc_us,
        "sent as it was acknowledged"
    );
    let streams = bench.until(|s| s[0].sent == 3).await;
    assert_eq!((streams[0].in_flight, streams[0].latency), (2, Some(74.0)));
    // Acknowledged up to c, both go: the next is sent as it is made.
    let mut acked = state.clone();
    acked["ack"] = json!(c.seq);
    socket.set(acked).await.unwrap();
    bench.until(|s| s[0].in_flight == 0).await;
    bench.to(4 * FRAME, 0).await;
    let (d, _) = message(&mut socket).await;
    assert_eq!((d.seq, d.latency_us), (c.seq + 1, Some(0)));
    socket.close().await.unwrap();
    // The session goes with its socket.
    bench.until(|s| s.is_empty()).await;
    bench.settle(0).await;
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_websocket_clients_state_changes_its_previews_and_a_slow_ones_link_steps_down() {
    let bench = Bench::start().await;
    let mut socket = bench.socket(json!({"width": 128, "height": 128})).await;
    bench.to(FRAME, 0).await;
    let (a, _) = message(&mut socket).await;
    assert_eq!((a.width, a.height, a.quality), (128, 96, 80));
    // A state no session can take is answered, and changes nothing.
    socket.set(json!({"width": 1})).await.unwrap();
    let refused = tokio::time::timeout(NET, socket.next())
        .await
        .expect("an answer");
    let refused = refused.unwrap_err();
    assert_eq!(refused.kind(), Kind::Refused, "{refused}");
    assert!(
        refused.to_string().contains("invalid parameters"),
        "{refused}"
    );
    socket.set(json!({"what": 1})).await.unwrap();
    let refused = tokio::time::timeout(NET, socket.next())
        .await
        .expect("an answer");
    assert_eq!(refused.unwrap_err().kind(), Kind::Refused);
    assert_eq!(bench.sockets().await[0].params.width, 128);
    // A new size and region, in the frame's pixels, from the session's next preview.
    let roi = json!({"x": 0, "y": 0, "width": 320, "height": 320});
    let mut state = json!({"width": 64, "height": 64, "roi": roi});
    state["ack"] = json!(a.seq);
    socket.set(state.clone()).await.unwrap();
    bench
        .until(|s| s[0].params.width == 64 && s[0].in_flight == 0)
        .await;
    bench.to(2 * FRAME, 0).await;
    let (b, _) = message(&mut socket).await;
    assert_eq!((b.width, b.height), (64, 64));
    let shown = b.shown.unwrap();
    assert_eq!((shown.region.width, shown.region.height), (320, 320));

    // It acknowledges nothing more: once the link has been at its best for a second and
    // most of the last second's previews were held back, it steps down, its quality capped.
    let mut t = 3 * FRAME;
    let mut streams = bench.to(t, 0).await;
    while streams[0].link_step == 0 {
        assert!(t < 2_000, "the link never stepped down: {streams:?}");
        t += FRAME;
        streams = bench.to(t, 0).await;
    }
    assert!(t >= 1_000, "after a second at its best: at {t} ms");
    assert_eq!((streams[0].link_step, streams[0].in_flight), (1, 2));
    let (c, _) = message(&mut socket).await;
    assert!(!c.lowered, "made before the link stepped down: {c:?}");
    // Acknowledged, the newest held goes at once, and the next is made on the lowered link.
    state["ack"] = json!(c.seq);
    socket.set(state.clone()).await.unwrap();
    let (held, _) = message(&mut socket).await;
    assert!(held.seq > c.seq);
    bench.to(t + FRAME, 0).await;
    let (lowered, _) = message(&mut socket).await;
    assert!(lowered.lowered && lowered.quality == 60, "{lowered:?}");
    assert_eq!(
        (lowered.width, lowered.height),
        (64, 64),
        "its size kept, at this step"
    );
    socket.close().await.unwrap();
    bench.until(|s| s.is_empty()).await;
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn grab_jpeg_gives_a_streams_next_preview_of_a_frame_exposed_after_the_call() {
    let bench = Bench::start().await;
    bench.to(FRAME + 3, 0).await;
    // At 40 ms: the frame exposed from 37 ms began before the call, so the next is taken.
    let mut grab = bench.invoke("grab_jpeg", json!({})).await;
    bench.until(|s| s.len() == 1).await;
    // Its wait for a preview, on the clock, is one more.
    bench.to(2 * FRAME, 1).await;
    let record = grab.read().await.unwrap().clone();
    assert!(!record.status.has_ended(), "{record:?}");
    bench.step(3 * FRAME, 1).await;
    bench.ended(&mut grab).await;
    let jpeg = bench.blob(&grab).await;
    assert_eq!(jpeg_size(&jpeg), FRAME_SIZE);
    // Its session is let go once it has its preview.
    bench.until(|s| s.is_empty()).await;
    // The small one's size, in bytes, of its next preview: from 111 ms, at once.
    let mut sized = bench
        .invoke("grab_jpeg_size", json!({"stream_name": "lores"}))
        .await;
    let lores = |s: &[StreamInfo]| s.len() == 1 && s[0].name == "lores_mjpeg_stream";
    bench.until(lores).await;
    bench.step(4 * FRAME, 1).await;
    bench.ended(&mut sized).await;
    let bytes = sized
        .record()
        .output
        .clone()
        .and_then(|v| v.as_u64())
        .unwrap();
    assert!(
        bytes > 100 && bytes < jpeg.len() as u64,
        "{bytes} of {}",
        jpeg.len()
    );
    bench.until(|s| s.is_empty()).await;
    // A grab beside a viewer shares its session, and is given the part the viewer is sent.
    let mut viewer = bench.mjpeg("mjpeg_stream").await;
    bench.to(5 * FRAME, 0).await;
    let seen = frame(&mut viewer).await;
    let mut grab = bench
        .invoke("grab_jpeg", json!({"stream_name": "main"}))
        .await;
    bench.until(|s| s.iter().any(|s| s.viewers == 2)).await;
    bench.step(6 * FRAME, 1).await;
    bench.ended(&mut grab).await;
    let grabbed = bench.blob(&grab).await;
    let next = frame(&mut viewer).await;
    assert_ne!(seen, next);
    assert_eq!(next, grabbed, "the same preview");
    // A stream that isn't one is refused at the call.
    let wrong = bench
        .preview
        .invoke("grab_jpeg", json!({"stream_name": "high"}))
        .await;
    let wrong = wrong.unwrap_err();
    assert_eq!(
        (wrong.kind(), wrong.status()),
        (Kind::Invalid, Some(422)),
        "{wrong}"
    );
    drop(viewer);
    bench.until(|s| s.is_empty()).await;
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn captures_are_taken_into_memory_and_told_as_each_is_taken() {
    let bench = Bench::start().await;
    let mut told = bench
        .preview
        .subscribe::<Capture>("captured")
        .await
        .unwrap();
    bench.to(FRAME + 3, 0).await;
    // At 40 ms: the first frame exposed from then, from 74 ms to 111.
    let mut capture = bench.invoke("capture_to_memory", json!({})).await;
    bench.to(2 * FRAME, 1).await;
    bench.step(3 * FRAME, 1).await;
    bench.ended(&mut capture).await;
    assert_eq!(capture.record().output, Some(json!(1)));
    let first = tokio::time::timeout(NET, told.next()).await.expect("told");
    assert_eq!(first.unwrap(), Some(Capture { id: 1 }));
    let (_, taken) = bench.acquisition.captures().get(Some(1)).unwrap();
    assert_eq!(taken.meta().exposure_start.mono, ms(2 * FRAME));
    assert_eq!(
        bench.preview.read::<Vec<u64>>("captures").await.unwrap(),
        [1]
    );
    // Memory then holds `buffer_max`, the oldest going first. Each is the frame exposed
    // from the call, which is at a frame's end.
    for (id, most, held) in [(2, 1, vec![2]), (3, 3, vec![2, 3]), (4, 2, vec![3, 4])] {
        let input = json!({"buffer_max": most});
        let mut capture = bench.invoke("capture_to_memory", input).await;
        bench.step((id + 2) * FRAME, 1).await;
        bench.ended(&mut capture).await;
        assert_eq!(capture.record().output, Some(json!(id)));
        let said = tokio::time::timeout(NET, told.next()).await.expect("told");
        assert_eq!(said.unwrap(), Some(Capture { id }));
        let ids: Vec<u64> = bench.preview.read("captures").await.unwrap();
        assert_eq!(ids, held);
    }
    // None is refused, as its schema says, at the call.
    let refused = bench
        .preview
        .invoke("capture_to_memory", json!({"buffer_max": 0}))
        .await;
    let refused = refused.unwrap_err();
    assert_eq!(
        (refused.kind(), refused.status()),
        (Kind::Invalid, Some(422)),
        "{refused}"
    );
    assert_eq!(refused.fields()[0].path, "buffer_max", "{refused}");
    bench.run("clear_buffers", json!({})).await;
    let ids: Vec<u64> = bench.preview.read("captures").await.unwrap();
    assert!(ids.is_empty(), "{ids:?}");
    // While the stream is off, a snap, exposed from the call.
    bench.run("stop_streaming", json!({})).await;
    let at = 6 * FRAME;
    let mut capture = bench.invoke("capture_to_memory", json!({})).await;
    bench.step(at + FRAME, 1).await;
    bench.ended(&mut capture).await;
    assert_eq!(capture.record().output, Some(json!(5)));
    let (_, snapped) = bench.acquisition.captures().get(Some(5)).unwrap();
    assert_eq!(snapped.meta().exposure_start.mono, ms(at));
    let said = tokio::time::timeout(NET, told.next()).await.expect("told");
    assert_eq!(said.unwrap(), Some(Capture { id: 5 }));
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_the_stream_and_capturing_take_the_instrument_lock() {
    let bench = Bench::start().await;
    let scan = Claim::action("smart_scan", "A scan", "test");
    let lock = bench.jobs.lock();
    let held = lock.acquire(&scan, Duration::ZERO, &Cancel::new()).unwrap();
    // Grabbing a preview takes nothing: the first frame, from 0 ms.
    let mut sized = bench.invoke("grab_jpeg_size", json!({})).await;
    bench.until(|s| s.len() == 1).await;
    bench.step(FRAME, 1).await;
    bench.ended(&mut sized).await;
    assert_eq!(sized.status(), Status::Completed);
    bench.until(|s| s.is_empty()).await;
    // The rest wait 50 ms on the lock's clock, and are busy.
    for action in ["stop_streaming", "capture_to_memory", "start_streaming"] {
        let mut busy = bench.invoke(action, json!({})).await;
        bench.settle(1).await;
        bench.clock.advance(Duration::from_millis(50));
        bench.ended(&mut busy).await;
        let (status, detail) = problem(&busy);
        assert_eq!(status, Some(409), "{action}: {detail}");
        assert!(detail.contains("smart_scan"), "{action}: {detail}");
    }
    assert!(bench.acquisition.is_streaming(), "nothing turned it off");
    assert!(bench.acquisition.captures().is_empty());
    // Emptying memory takes nothing.
    bench.run("clear_buffers", json!({})).await;
    drop(held);
    bench.run("stop_streaming", json!({})).await;
    assert!(!bench.acquisition.is_streaming());
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stream_active_follows_the_camera_and_a_stream_that_wont_start_says_why() {
    let bench = Bench::start().await;
    let mut active = bench
        .preview
        .observe::<bool>("stream_active")
        .await
        .unwrap();
    // The camera's stream fails at its next frame's end, on its own.
    bench.camera.inject(CameraFault::FailStream);
    bench.to(FRAME, 0).await;
    let observed = tokio::time::timeout(NET, active.until(|on| !*on)).await;
    assert!(!observed.expect("observed").unwrap());
    assert!(!bench.acquisition.is_streaming());
    // Disconnected, it won't start again, and says why.
    bench.camera.inject(CameraFault::Disconnect);
    let mut started = bench.invoke("start_streaming", json!({})).await;
    bench.ended(&mut started).await;
    let (_, detail) = problem(&started);
    assert!(detail.starts_with("hardware: "), "{detail}");
    assert!(detail.contains("disconnected"), "{detail}");
    let why: Option<String> = bench.preview.read("stream_error").await.unwrap();
    assert!(
        why.as_deref().unwrap_or_default().contains("disconnected"),
        "{why:?}"
    );
    assert!(!bench.preview.read::<bool>("stream_active").await.unwrap());
    // Back, it starts.
    bench.camera.inject(CameraFault::Reconnect);
    bench.run("start_streaming", json!({})).await;
    let observed = tokio::time::timeout(NET, active.until(|on| *on)).await;
    assert!(observed.expect("observed").unwrap());
    let error: Option<String> = bench.preview.read("stream_error").await.unwrap();
    assert_eq!(error, None);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_stopping_ends_every_stream() {
    let bench = Bench::start().await;
    let mut mjpeg = bench.mjpeg("lores_mjpeg_stream").await;
    let mut socket = bench.socket(json!({})).await;
    bench.to(FRAME, 0).await;
    frame(&mut mjpeg).await;
    message(&mut socket).await;
    let acquisition = bench.acquisition.clone();
    bench.stop().await;
    let ended = async { while let Ok(Some(_)) = mjpeg.next().await {} };
    tokio::time::timeout(NET, ended)
        .await
        .expect("the MJPEG stream ended");
    let closed = async { while let Ok(Some(_)) = socket.next().await {} };
    tokio::time::timeout(NET, closed)
        .await
        .expect("the WebSocket closed");
    assert!(
        acquisition.is_streaming(),
        "the acquisition owns the camera's stream"
    );
}

#[test]
fn with_no_camera_there_is_no_preview() {
    let fakes = FakeInstrument::new();
    let time: Arc<dyn Clock> = Arc::new(fakes.clock.clone());
    let jobs = Arc::new(FakeJobService::new(time.clone()));
    let registrar = Arc::new(Registrar::new());
    let host = Host::builder(
        registrar.clone(),
        fakes.instrument(),
        jobs.clone(),
        time.clone(),
    );
    // No Thing, though the live mosaics' routes are served all the same (P4.05).
    let no_thing = |host: &Host| tetera_api_media::things(host).names().is_empty();
    assert!(no_thing(&host.build()), "no acquisition");
    let none = Arc::new(Acquisition::start(None, engine(), time.clone()).unwrap());
    let host = Host::builder(registrar, fakes.instrument(), jobs, time).service(none);
    assert!(no_thing(&host.build()), "no camera");
}
