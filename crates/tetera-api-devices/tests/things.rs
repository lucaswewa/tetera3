//! The device Things, served in process by teta-wot's server on a port the system picks,
//! under the API's prefix, over the HAL's fakes on a manual clock: moves, jogs and halts;
//! the position observed over SSE; each device's panel; and their failures. P1.16's test kit
//! isn't written yet, so this serves them as `tetera-api-core`'s workflow tests do (P1.17's
//! notes).

use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;
use teta_wot::Invocation;
use teta_wot::prelude::{Runtime, ThingServer};
use teta_wot::server::HttpOptions;
use tetera_api_core::{API_PREFIX, Host, Slot};
use tetera_api_devices::frame::{FramedStage, StageFrame};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Cancel, Clock, Frame, ManualClock, Result, StagePos, Um};
use tetera_ext_api::devices::{DeviceDescriptor, DeviceProvider, Setup};
use tetera_ext_api::extension::{self, About};
use tetera_ext_api::hal::fake::{FakeCamera, FakeStage, Pace, StageFault};
use tetera_ext_api::hal::{
    Backlash, Camera, CameraCapabilities, CameraConfig, CameraEvent, Feature, FrameSink,
    Illumination, Stage, StageEvent, StageState,
};
use tetera_ext_api::job::{Claim, FakeJobService, JobService};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{
    Button, MemorySettings, Number, OwnerId, Panel, ReadOnly, Settings, SettingsSchema,
    SettingsStore,
};
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_api::workflow::{Device, Instrument, Role};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// How long a test waits for what it expects, in real time, before it fails: a safety net,
/// never a measure.
const NET: Duration = Duration::from_secs(10);

/// teta-wot's options, as the server's: the API under its prefix.
fn options() -> HttpOptions {
    HttpOptions {
        api_prefix: API_PREFIX.to_owned(),
        ..HttpOptions::default()
    }
}

/// `path` in the API, under its prefix: `/stage/jog` is `/api/v1/stage/jog`.
fn api(path: &str) -> String {
    format!("{API_PREFIX}{path}")
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// What a bench is made of, besides the fakes.
#[derive(Default)]
struct Given {
    /// How the stage paces its moves: instantly, unless given.
    pace: Option<Pace>,
    /// The providers the registrar holds, and the slots they fill.
    providers: Vec<Arc<Provider>>,
    /// The settings store, if not the fakes' own.
    settings: Option<Arc<MemorySettings>>,
    /// Whether the host frames its stage, and keeps the frame among its services, as the
    /// server does.
    framed: bool,
    /// The camera, if not the fakes' own.
    camera: Option<Arc<dyn Camera>>,
}

/// The fakes, the host's job service, and the device Things served on a port the system
/// picked.
struct Bench {
    fakes: FakeInstrument,
    stage: Arc<FakeStage>,
    /// The host's stage, which the workflows drive: the fake, or the fake framed.
    instruments: Arc<dyn Stage>,
    jobs: Arc<FakeJobService>,
    runtime: Arc<Runtime>,
    at: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    serving: Option<JoinHandle<std::result::Result<(), teta_wot::server::ServeError>>>,
}

impl Bench {
    /// The device Things over the fakes, the stage moving at `pace`.
    async fn start(pace: Pace) -> Self {
        Self::with(Given {
            pace: Some(pace),
            ..Given::default()
        })
        .await
    }

    async fn with(given: Given) -> Self {
        // Invocations' logs, as the server keeps them; nothing on the console.
        let layer = teta_wot::logging::invocation_log_layer(false);
        let _ = tracing_subscriber::registry().with(layer).try_init();
        let mut fakes = FakeInstrument::new();
        let clock: Arc<dyn Clock> = Arc::new(fakes.clock.clone());
        let stage = Arc::new(FakeStage::new(
            clock.clone(),
            given.pace.unwrap_or(Pace::Instant),
        ));
        fakes.stage = stage.clone();
        if let Some(settings) = given.settings {
            fakes.settings = settings;
        }
        let mut registrar = Registrar::new();
        let providers = given.providers.clone();
        let about = About::new("tetera.test", "Test", Version::new(1, 0, 0));
        let register = move |r: &mut Registrar| -> Result<()> {
            for provider in &providers {
                r.device(provider.clone())?;
            }
            Ok(())
        };
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        let jobs = Arc::new(FakeJobService::new(clock.clone()));
        let workflows = Arc::new(registrar.workflows().clone());
        let mut devices = fakes.devices();
        if let Some(camera) = given.camera {
            devices.fit(Device::Camera(camera));
        }
        let frame = given.framed.then(|| {
            let frame = Arc::new(StageFrame::new(stage.clone()));
            devices.fit(Device::Stage(Arc::new(FramedStage::new(frame.clone()))));
            frame
        });
        let instrument = Instrument::new(
            fakes.store.clone(),
            fakes.settings.clone(),
            workflows,
            fakes.log.clone(),
        )
        .with_devices(devices);
        let mut host = Host::builder(Arc::new(registrar), instrument, jobs.clone(), clock);
        if let Some(frame) = frame {
            host = host.service(frame);
        }
        for provider in &given.providers {
            let descriptor = provider.descriptor();
            host = host.slot(Slot::made(descriptor.role, descriptor.kind.clone()));
        }
        let host = host.build();
        let instruments = host.devices().stage().unwrap().clone();
        let set = tetera_api_devices::things(&host);
        assert_eq!(
            set.names(),
            ["stage", "camera", "illumination", "objective"]
        );
        let server = set
            .add_to(ThingServer::builder().api_prefix(API_PREFIX))
            .build()
            .unwrap();
        let runtime = server.runtime().clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve_with(listener, async {
            let _ = stopped.await;
        }));
        // Answered once the Things have started.
        assert_eq!(request(at, "GET", &api("/things/"), "").await.0, 200);
        Self {
            fakes,
            stage,
            instruments,
            jobs,
            runtime,
            at,
            stop: Some(stop),
            serving: Some(serving),
        }
    }

    fn clock(&self) -> &ManualClock {
        &self.fakes.clock
    }

    /// Waits until `n` threads wait on the clock, off the async threads.
    async fn waiters(&self, n: usize) {
        let clock = self.clock().clone();
        let waiting = tokio::task::spawn_blocking(move || clock.wait_for_waiters(n, NET));
        assert!(waiting.await.unwrap(), "{n} waiting on the clock");
    }

    async fn get(&self, path: &str) -> Value {
        let (status, said) = request(self.at, "GET", &api(path), "").await;
        assert_eq!(status, 200, "GET {path}: {said}");
        serde_json::from_str(&said).unwrap()
    }

    /// Writes `value` to the property at `path`: the status, and what was said.
    async fn put(&self, path: &str, value: Value) -> (u16, String) {
        request(self.at, "PUT", &api(path), &value.to_string()).await
    }

    /// Invokes the action at `path` with `input`: its invocation.
    async fn invoke(&self, path: &str, input: Value) -> Arc<Invocation> {
        let (status, said) = request(self.at, "POST", &api(path), &input.to_string()).await;
        assert_eq!(status, 201, "POST {path}: {said}");
        let record: Value = serde_json::from_str(&said).unwrap();
        let id = record["id"].as_str().unwrap().parse().unwrap();
        self.runtime.invocations().get(id).unwrap()
    }

    /// Waits for `invocation` to end: its record, as the API gives it.
    async fn ended(&self, invocation: &Invocation) -> Value {
        let ended = tokio::time::timeout(NET, invocation.wait()).await;
        if ended.is_err() {
            panic!("{:?} didn't end", invocation.record());
        }
        let id = invocation.id();
        self.get(&format!("/action_invocations/{id}")).await
    }

    /// Invokes the action at `path` with `input`, and waits for it to end: its record.
    async fn run(&self, path: &str, input: Value) -> Value {
        let invocation = self.invoke(path, input).await;
        self.ended(&invocation).await
    }

    /// Stops serving, which stops the Things, and waits for it.
    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            stop.send(()).unwrap();
        }
        if let Some(serving) = self.serving.take() {
            let served = tokio::time::timeout(NET, serving)
                .await
                .expect("it stopped");
            served.unwrap().unwrap();
        }
    }
}

impl Drop for Bench {
    /// Ends what a failed test leaves waiting, so that it fails instead of hanging: tokio's
    /// runtime waits for its blocking threads as it drops, and an action waiting on the
    /// manual clock would wait for ever.
    fn drop(&mut self) {
        self.runtime.invocations().cancel_all();
        self.fakes.clock.advance(Duration::from_secs(86_400));
    }
}

/// Whether `record` completed: its output.
#[track_caller]
fn completed(record: &Value) -> &Value {
    assert_eq!(record["status"], "completed", "{record}");
    &record["output"]
}

/// Whether `record` failed: its problem.
#[track_caller]
fn failed(record: &Value) -> &Value {
    assert_eq!(record["status"], "error", "{record}");
    &record["error"]
}

/// Whether the position `at` is at `x`, `y` and `z`, to a hundredth of a µm.
#[track_caller]
fn at(position: &Value, x: f64, y: f64, z: f64) {
    let near = |axis: &str, want: f64| {
        let got = position[axis].as_f64().unwrap_or(f64::NAN);
        (got - want).abs() < 0.01
    };
    assert!(
        near("x", x) && near("y", y) && near("z", z),
        "{position} isn't at ({x}, {y}, {z})"
    );
}

/// Whether `record`'s log says `said`.
fn logged(record: &Value, said: &str) -> bool {
    (record["log"].as_array().into_iter().flatten())
        .any(|line| line["message"].as_str().unwrap_or_default().contains(said))
}

/// Waits, off the async threads, for the first of the events `told` tells that `ok` is
/// true of: `told`, for more. A panic if none is told in [`NET`], in real time.
async fn told_of<T: Send + 'static>(
    told: Receiver<T>,
    ok: impl Fn(&T) -> bool + Send + 'static,
) -> Receiver<T> {
    let waited = tokio::task::spawn_blocking(move || {
        loop {
            match told.recv_timeout(NET) {
                Ok(event) if ok(&event) => return told,
                Ok(_) => {}
                Err(e) => panic!("not told in time: {e}"),
            }
        }
    });
    waited.await.unwrap()
}

/// Whether the stage says it set off.
fn moving(event: &StageEvent) -> bool {
    matches!(
        event,
        StageEvent::State {
            state: StageState::Moving | StageState::Jogging | StageState::Homing,
            ..
        }
    )
}

/// `method` `path` with `body`, as JSON, on a connection of its own to `at`: the status, and
/// the body of the answer.
async fn request(at: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(at).await.unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {at}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body.as_bytes()).await.unwrap();
    let mut answer = String::new();
    tokio::time::timeout(NET, stream.read_to_string(&mut answer))
        .await
        .unwrap()
        .unwrap();
    let status = answer.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
    let body = answer.split_once("\r\n\r\n").map(|(_, b)| b.to_owned());
    (status, body.unwrap_or_default())
}

/// A stream of server-sent events: what a property or an event's values are, as they come.
struct Sse {
    stream: TcpStream,
    read: String,
}

impl Sse {
    /// Observes the property, or subscribes to the event, at `path`, from now on.
    async fn open(at: SocketAddr, path: &str) -> Self {
        let mut stream = TcpStream::connect(at).await.unwrap();
        let head = format!(
            "GET {} HTTP/1.1\r\nHost: {at}\r\nAccept: text/event-stream\r\n\r\n",
            api(path)
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut sse = Self {
            stream,
            read: String::new(),
        };
        let status = sse.line().await;
        assert!(status.starts_with("HTTP/1.1 200"), "{path}: {status}");
        while !sse.line().await.is_empty() {}
        sse
    }

    /// The next line it says, without its end.
    async fn line(&mut self) -> String {
        loop {
            if let Some(end) = self.read.find('\n') {
                let line: String = self.read.drain(..=end).collect();
                return line.trim_end_matches(['\r', '\n']).to_owned();
            }
            let mut chunk = [0u8; 4096];
            let n = tokio::time::timeout(NET, self.stream.read(&mut chunk))
                .await
                .expect("the stream said something in time")
                .unwrap();
            assert!(n > 0, "the stream ended");
            self.read.push_str(&String::from_utf8_lossy(&chunk[..n]));
        }
    }

    /// The next value it gives. Its chunks' sizes, and its keep-alives, are passed over.
    async fn next(&mut self) -> Value {
        loop {
            let line = self.line().await;
            if let Some(data) = line.strip_prefix("data:")
                && let Ok(value) = serde_json::from_str(data.trim())
            {
                return value;
            }
        }
    }

    /// The first value it gives that `ok` is true of.
    async fn until(&mut self, ok: impl Fn(&Value) -> bool) -> Value {
        loop {
            let value = self.next().await;
            if ok(&value) {
                return value;
            }
        }
    }
}

/// A device provider whose only use here is its panel: it makes no device.
struct Provider {
    descriptor: DeviceDescriptor,
    settings: Settings,
}

impl Provider {
    /// One of `kind` for `role`, its devices' settings shown in `panel`: one, `x_min_um`.
    fn new(kind: &str, role: Role, panel: Panel) -> Arc<Self> {
        let properties = json!({"x_min_um": {"type": "number", "minimum": -1000.0}});
        Self::settled(kind, role, panel, properties, json!({"x_min_um": 0.0}))
    }

    /// The same, with the settings `properties` says, their defaults `defaults`.
    fn settled(
        kind: &str,
        role: Role,
        panel: Panel,
        properties: Value,
        defaults: Value,
    ) -> Arc<Self> {
        let schema = json!({"type": "object", "properties": properties});
        let schema = SettingsSchema::new(1, schema, defaults).unwrap();
        Arc::new(Self {
            descriptor: DeviceDescriptor::new(kind, role, "Test device", schema.clone())
                .blurb("A device for the device Things' tests.")
                .panel(panel),
            settings: Settings::new(schema),
        })
    }
}

impl DeviceProvider for Provider {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn create(&self, setup: &Setup) -> Result<Device> {
        let stage = FakeStage::new(setup.clock.clone(), Pace::Instant);
        Ok(Device::Stage(Arc::new(stage)))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_takes_the_lock_and_ends_where_the_stage_came_to_rest_observed_over_sse() {
    let bench = Bench::start(Pace::Timed).await;
    let mut position = Sse::open(bench.at, "/stage/position").await;
    let mut arrived = Sse::open(bench.at, "/stage/arrived").await;
    let told = bench.stage.subscribe();
    // 1 mm in x, at 10 mm/s: 100 ms on the clock.
    let moved = bench
        .invoke("/stage/move_relative", json!({"x": 1000.0}))
        .await;
    let _told = told_of(told, moving).await;
    // The stage's timer, and the move's wait.
    bench.waiters(2).await;
    assert!(
        bench.jobs.lock().status().holder.is_some(),
        "the move holds the lock"
    );
    bench.clock().advance(ms(50));
    // Read while it moves.
    let halfway = position.until(|p| p["x"].as_f64() > Some(0.0)).await;
    at(&halfway, 500.0, 0.0, 0.0);
    assert_eq!(bench.get("/stage/moving").await, true);
    bench.clock().advance(ms(50));
    let record = bench.ended(&moved).await;
    at(completed(&record), 1000.0, 0.0, 0.0);
    at(
        &position.until(|p| p["x"] == 1000.0).await,
        1000.0,
        0.0,
        0.0,
    );
    at(&arrived.next().await, 1000.0, 0.0, 0.0);
    assert_eq!(bench.get("/stage/moving").await, false);
    assert_eq!(bench.get("/stage/state").await, "idle");
    assert_eq!(bench.jobs.lock().status().holder, None, "and lets it go");
    // An absolute move, an axis not given staying where it is.
    let moved = bench
        .invoke("/stage/move_absolute", json!({"y": 500.0}))
        .await;
    bench.waiters(2).await;
    bench.clock().advance(ms(50));
    at(completed(&bench.ended(&moved).await), 1000.0, 500.0, 0.0);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_jog_returns_at_once_and_the_latest_wins_halting_a_move_under_way() {
    let bench = Bench::start(Pace::Timed).await;
    let mut arrived = Sse::open(bench.at, "/stage/arrived").await;
    // It starts, and gives where the stage is as it does.
    let record = bench.run("/stage/jog", json!({"x": 500.0})).await;
    at(completed(&record), 0.0, 0.0, 0.0);
    assert_eq!(bench.stage.reading().unwrap().state, StageState::Moving);
    // The stage's timer: a jog doesn't wait.
    bench.waiters(1).await;
    bench.clock().advance(ms(50));
    at(&arrived.next().await, 500.0, 0.0, 0.0);
    // During a move that holds the lock, which it doesn't take, it halts the move first.
    let told = bench.stage.subscribe();
    let moved = bench
        .invoke("/stage/move_relative", json!({"x": 10_000.0}))
        .await;
    let _told = told_of(told, moving).await;
    bench.waiters(2).await;
    bench.clock().advance(ms(200));
    let record = bench.run("/stage/jog", json!({"y": 1000.0})).await;
    at(completed(&record), 2500.0, 0.0, 0.0);
    // The move ends once the stage is still, short of its target, and says so.
    bench.waiters(1).await;
    bench.clock().advance(ms(100));
    let record = bench.ended(&moved).await;
    let x = completed(&record)["x"].as_f64().unwrap();
    assert!((x - 2500.0).abs() < 0.01, "{record}");
    assert!(logged(&record, "stopped short"), "{record}");
    at(
        &arrived.until(|p| p["y"] == 1000.0).await,
        2500.0,
        1000.0,
        0.0,
    );
    at(
        &bench.stage.reading().unwrap().position_json(),
        2500.0,
        1000.0,
        0.0,
    );
    // A stop halts it; and nothing, on the defaults, moves nothing.
    let record = bench.run("/stage/jog", json!({"x": 5000.0})).await;
    completed(&record);
    bench.waiters(1).await;
    bench.clock().advance(ms(100));
    let record = bench.run("/stage/jog", json!({"stop": true})).await;
    at(completed(&record), 3500.0, 1000.0, 0.0);
    assert_eq!(bench.stage.reading().unwrap().state, StageState::Idle);
    let record = bench.run("/stage/jog", json!({})).await;
    at(completed(&record), 3500.0, 1000.0, 0.0);
    assert_eq!(bench.stage.reading().unwrap().state, StageState::Idle);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_halt_mid_move_stops_the_stage_where_it_is_and_the_move_ends_there() {
    let bench = Bench::start(Pace::Timed).await;
    let mut arrived = Sse::open(bench.at, "/stage/arrived").await;
    let told = bench.stage.subscribe();
    let moved = bench
        .invoke("/stage/move_relative", json!({"x": 10_000.0}))
        .await;
    let _told = told_of(told, moving).await;
    bench.waiters(2).await;
    bench.clock().advance(ms(300));
    let record = bench.run("/stage/halt", json!(null)).await;
    at(completed(&record), 3000.0, 0.0, 0.0);
    let record = bench.ended(&moved).await;
    at(completed(&record), 3000.0, 0.0, 0.0);
    assert!(logged(&record, "stopped short"), "{record}");
    at(&arrived.next().await, 3000.0, 0.0, 0.0);
    // It stays there.
    bench.clock().advance(Duration::from_secs(1));
    at(&bench.get("/stage/position").await, 3000.0, 0.0, 0.0);
    assert_eq!(bench.get("/stage/moving").await, false);
    // A halt while it is still is nothing.
    at(
        completed(&bench.run("/stage/halt", json!(null)).await),
        3000.0,
        0.0,
        0.0,
    );
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_move_halts_the_stage() {
    let bench = Bench::start(Pace::Timed).await;
    let told = bench.stage.subscribe();
    let moved = bench
        .invoke("/stage/move_relative", json!({"x": 10_000.0}))
        .await;
    let _told = told_of(told, moving).await;
    bench.waiters(2).await;
    bench.clock().advance(ms(100));
    let path = api(&format!("/action_invocations/{}", moved.id()));
    let (status, said) = request(bench.at, "DELETE", &path, "").await;
    assert!((200..300).contains(&status), "{status}: {said}");
    let record = bench.ended(&moved).await;
    assert_eq!(record["status"], "cancelled", "{record}");
    assert_eq!(bench.stage.reading().unwrap().state, StageState::Idle);
    // Halted: the time it would have taken passes, and it hasn't moved.
    bench.clock().advance(Duration::from_secs(1));
    at(
        &bench.stage.reading().unwrap().position_json(),
        1000.0,
        0.0,
        0.0,
    );
    assert_eq!(bench.jobs.lock().status().holder, None);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_while_another_holds_the_lock_is_busy_and_a_jog_runs_beside_it() {
    let bench = Bench::start(Pace::Instant).await;
    let scan = Claim::action("smart_scan", "A scan", "test");
    let held = bench
        .jobs
        .lock()
        .acquire(&scan, Duration::ZERO, &Cancel::new())
        .unwrap();
    let moved = bench
        .invoke("/stage/move_relative", json!({"x": 100.0}))
        .await;
    // It waits 50 ms on the lock's clock.
    bench.waiters(1).await;
    bench.clock().advance(ms(50));
    let record = bench.ended(&moved).await;
    let problem = failed(&record);
    assert_eq!(problem["status"], 409, "{record}");
    assert!(
        problem["detail"].as_str().unwrap().contains("smart_scan"),
        "{record}"
    );
    at(&bench.get("/stage/position").await, 0.0, 0.0, 0.0);
    // A jog and a halt take nothing.
    let record = bench.run("/stage/jog", json!({"x": 100.0})).await;
    completed(&record);
    at(
        &bench.stage.reading().unwrap().position_json(),
        100.0,
        0.0,
        0.0,
    );
    completed(&bench.run("/stage/halt", json!(null)).await);
    // Setting the origin takes it too.
    let zeroed = bench.invoke("/stage/set_zero_position", json!(null)).await;
    bench.waiters(1).await;
    bench.clock().advance(ms(50));
    assert_eq!(failed(&bench.ended(&zeroed).await)["status"], 409);
    // A camera setting written takes it in the write: 409.
    let at = bench.at;
    let written =
        tokio::spawn(async move { request(at, "PUT", &api("/camera/exposure"), "20").await });
    bench.waiters(1).await;
    bench.clock().advance(ms(50));
    let (status, said) = written.await.unwrap();
    assert_eq!(status, 409, "{said}");
    drop(held);
    // Let go, a move runs.
    let record = bench.run("/stage/move_relative", json!({"y": 100.0})).await;
    at_xyz(completed(&record), 100.0, 100.0);
    bench.stop().await;
}

/// Whether `position` is at `x` and `y`, and 0 in z.
#[track_caller]
fn at_xyz(position: &Value, x: f64, y: f64) {
    at(position, x, y, 0.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_origin_and_the_axes_inversions_set_the_things_frame_and_the_stage_keeps_its_own() {
    let bench = Bench::start(Pace::Instant).await;
    // What the Thing shows is read once it has seen each move end.
    let mut arrived = Sse::open(bench.at, "/stage/arrived").await;
    let record = bench
        .run("/stage/move_absolute", json!({"x": 5000.0, "y": 2000.0}))
        .await;
    at(completed(&record), 5000.0, 2000.0, 0.0);
    at(&arrived.next().await, 5000.0, 2000.0, 0.0);
    // x inverted: shown the other way, and moved the other way.
    let inverted = json!({"x": true, "y": false, "z": false});
    assert_eq!(
        bench.put("/stage/axis_inverted", inverted.clone()).await.0,
        201
    );
    assert_eq!(bench.get("/stage/axis_inverted").await, inverted);
    at(&bench.get("/stage/position").await, -5000.0, 2000.0, 0.0);
    let record = bench
        .run("/stage/move_relative", json!({"x": 1000.0}))
        .await;
    at(completed(&record), -4000.0, 2000.0, 0.0);
    at(
        &bench.stage.reading().unwrap().position_json(),
        4000.0,
        2000.0,
        0.0,
    );
    at(&arrived.next().await, -4000.0, 2000.0, 0.0);
    // The origin set where it is.
    at(
        completed(&bench.run("/stage/set_zero_position", json!(null)).await),
        0.0,
        0.0,
        0.0,
    );
    at(&bench.get("/stage/position").await, 0.0, 0.0, 0.0);
    let record = bench
        .run("/stage/move_relative", json!({"x": -500.0, "z": 10.0}))
        .await;
    at(completed(&record), -500.0, 0.0, 10.0);
    at(
        &bench.stage.reading().unwrap().position_json(),
        4500.0,
        2000.0,
        10.0,
    );
    let record = bench.run("/stage/move_absolute", json!({"y": 250.0})).await;
    at(completed(&record), -500.0, 250.0, 10.0);
    let record = bench.run("/stage/move_to_origin", json!(null)).await;
    at(completed(&record), 0.0, 0.0, 0.0);
    at(
        &bench.stage.reading().unwrap().position_json(),
        4000.0,
        2000.0,
        0.0,
    );
    // On the defaults, a move moves nothing.
    at(
        completed(&bench.run("/stage/move_relative", json!({})).await),
        0.0,
        0.0,
        0.0,
    );
    at(
        completed(&bench.run("/stage/move_absolute", json!({})).await),
        0.0,
        0.0,
        0.0,
    );
    // A target beyond the travel is refused, and it stays.
    let record = bench
        .run("/stage/move_absolute", json!({"x": 1_000_000.0}))
        .await;
    failed(&record);
    at(
        &arrived.until(|p| p["y"] == 0.0 && p["z"] == 0.0).await,
        0.0,
        0.0,
        0.0,
    );
    at(&bench.get("/stage/position").await, 0.0, 0.0, 0.0);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_frame_among_the_hosts_services_is_the_things_so_the_workflows_count_in_it_too() {
    let bench = Bench::with(Given {
        framed: true,
        ..Given::default()
    })
    .await;
    let mut arrived = Sse::open(bench.at, "/stage/arrived").await;
    let record = bench
        .run("/stage/move_absolute", json!({"x": 5000.0, "y": 2000.0}))
        .await;
    at(completed(&record), 5000.0, 2000.0, 0.0);
    at(&arrived.next().await, 5000.0, 2000.0, 0.0);
    // The origin and an inversion set through the Thing are the host's stage's.
    completed(&bench.run("/stage/set_zero_position", json!(null)).await);
    let inverted = json!({"x": true, "y": false, "z": false});
    assert_eq!(bench.put("/stage/axis_inverted", inverted).await.0, 201);
    let instruments = &bench.instruments;
    at(
        &instruments.reading().unwrap().position_json(),
        0.0,
        0.0,
        0.0,
    );
    // A workflow's move, through the host's stage, is in the Thing's frame, and the Thing
    // sees it there.
    let to = StagePos::new(Um(100.0), Um(0.0), Um(0.0));
    instruments.move_to(to, None).unwrap();
    let moved = instruments.wait(NET, &Cancel::new()).unwrap();
    at(&moved.position_json(), 100.0, 0.0, 0.0);
    at(&arrived.next().await, 100.0, 0.0, 0.0);
    at(&bench.get("/stage/position").await, 100.0, 0.0, 0.0);
    // The stage keeps its own.
    at(
        &bench.stage.reading().unwrap().position_json(),
        4900.0,
        2000.0,
        0.0,
    );
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn its_axes_and_steps_are_the_stages_and_its_backlash_and_inversions_are_kept() {
    let settings = Arc::new(MemorySettings::new());
    let given = || Given {
        settings: Some(settings.clone()),
        ..Given::default()
    };
    let bench = Bench::with(given()).await;
    assert_eq!(bench.get("/stage/axis_names").await, json!(["x", "y", "z"]));
    assert_eq!(
        bench.get("/stage/um_per_step").await,
        json!({"x": 0.1, "y": 0.1, "z": 0.1})
    );
    let none = json!({"x": 0, "y": 0, "z": 0});
    assert_eq!(bench.get("/stage/backlash_steps").await, none);
    let caps = bench.get("/stage/capabilities").await;
    assert_eq!(caps["model"], "Tetera fake stage", "{caps}");
    // Set in steps, in the stage's own frame.
    let steps = json!({"x": 100, "y": 0, "z": -50});
    assert_eq!(
        bench.put("/stage/backlash_steps", steps.clone()).await.0,
        201
    );
    assert_eq!(bench.get("/stage/backlash_steps").await, steps);
    let backlash = Backlash {
        x: Um(10.0),
        y: Um(0.0),
        z: Um(-5.0),
    };
    assert_backlash(bench.stage.backlash(), backlash);
    let inverted = json!({"x": false, "y": true, "z": false});
    assert_eq!(
        bench.put("/stage/axis_inverted", inverted.clone()).await.0,
        201
    );
    // One the stage refuses isn't kept.
    bench.stage.inject(StageFault::RefuseSetting);
    let (status, said) = bench
        .put("/stage/backlash_steps", json!({"x": 1, "y": 1, "z": 1}))
        .await;
    assert_eq!(status, 500, "{said}");
    assert_eq!(bench.get("/stage/backlash_steps").await, steps);
    // One that isn't steps is a 422.
    let (status, said) = bench.put("/stage/backlash_steps", json!({"x": 0.5})).await;
    assert_eq!(status, 422, "{said}");
    bench.stop().await;
    // Kept, they are put back when the server starts again, on a stage that doesn't know.
    let bench = Bench::with(given()).await;
    assert_backlash(bench.stage.backlash(), backlash);
    assert_eq!(bench.get("/stage/backlash_steps").await, steps);
    assert_eq!(bench.get("/stage/axis_inverted").await, inverted);
    bench.stop().await;
}

#[track_caller]
fn assert_backlash(got: Backlash, want: Backlash) {
    let near = |a: Um, b: Um| (a.0 - b.0).abs() < 1e-9;
    assert!(
        near(got.x, want.x) && near(got.y, want.y) && near(got.z, want.z),
        "{got:?} isn't {want:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stage_that_goes_is_followed_and_homing_brings_it_out_of_alarm() {
    let bench = Bench::start(Pace::Timed).await;
    let mut moving_now = Sse::open(bench.at, "/stage/moving").await;
    let mut state = Sse::open(bench.at, "/stage/state").await;
    let mut position = Sse::open(bench.at, "/stage/position").await;
    let told = bench.stage.subscribe();
    let moved = bench
        .invoke("/stage/move_relative", json!({"x": 10_000.0}))
        .await;
    let told = told_of(told, moving).await;
    assert_eq!(moving_now.next().await, true);
    bench.waiters(2).await;
    bench.clock().advance(ms(100));
    // Gone mid-move: the move fails, and the Thing takes it as still.
    bench.stage.inject(StageFault::Disconnect);
    let record = bench.ended(&moved).await;
    assert!(
        failed(&record)["detail"]
            .as_str()
            .unwrap()
            .contains("hardware"),
        "{record}"
    );
    assert_eq!(moving_now.until(|m| *m == false).await, false);
    assert_eq!(state.until(|s| *s == "alarm").await, "alarm");
    let record = bench.run("/stage/move_relative", json!({"x": 10.0})).await;
    assert!(
        failed(&record)["detail"]
            .as_str()
            .unwrap()
            .contains("disconnected"),
        "{record}"
    );
    // Back, in alarm, where it stopped, it refuses to move until it is homed.
    bench.stage.inject(StageFault::Reconnect);
    let _told = told_of(told, |e| {
        matches!(
            e,
            StageEvent::State {
                state: StageState::Alarm,
                ..
            }
        )
    })
    .await;
    at(
        &position.until(|p| p["x"] == 1000.0).await,
        1000.0,
        0.0,
        0.0,
    );
    let record = bench.run("/stage/move_relative", json!({"x": 10.0})).await;
    assert!(
        failed(&record)["detail"]
            .as_str()
            .unwrap()
            .contains("alarm"),
        "{record}"
    );
    let homed = bench.invoke("/stage/home", json!(null)).await;
    bench.waiters(2).await;
    // From 1 mm, at 10 mm/s.
    bench.clock().advance(ms(100));
    at(completed(&bench.ended(&homed).await), 0.0, 0.0, 0.0);
    assert_eq!(state.until(|s| *s == "idle").await, "idle");
    let moved = bench
        .invoke("/stage/move_relative", json!({"x": 10.0}))
        .await;
    bench.waiters(2).await;
    bench.clock().advance(ms(1));
    at(completed(&bench.ended(&moved).await), 10.0, 0.0, 0.0);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_homing_halted_leaves_the_stage_in_alarm_where_it_stopped() {
    let bench = Bench::start(Pace::Timed).await;
    let moved = bench
        .invoke("/stage/move_absolute", json!({"x": 5000.0}))
        .await;
    bench.waiters(2).await;
    bench.clock().advance(ms(500));
    completed(&bench.ended(&moved).await);
    let told = bench.stage.subscribe();
    let homed = bench.invoke("/stage/home", json!(null)).await;
    let _told = told_of(told, moving).await;
    bench.waiters(2).await;
    bench.clock().advance(ms(100));
    let record = bench.run("/stage/halt", json!(null)).await;
    at(completed(&record), 4000.0, 0.0, 0.0);
    let record = bench.ended(&homed).await;
    assert!(
        failed(&record)["detail"]
            .as_str()
            .unwrap()
            .contains("alarm"),
        "{record}"
    );
    assert_eq!(bench.stage.reading().unwrap().state, StageState::Alarm);
    // A jog won't run during a homing, which a halt ends.
    let homed = bench.invoke("/stage/home", json!(null)).await;
    bench.waiters(2).await;
    let record = bench.run("/stage/jog", json!({"x": 10.0})).await;
    let problem = failed(&record);
    assert_eq!(problem["status"], 409, "{record}");
    assert!(
        problem["detail"].as_str().unwrap().contains("homing"),
        "{record}"
    );
    bench.clock().advance(ms(400));
    at(completed(&bench.ended(&homed).await), 0.0, 0.0, 0.0);
    bench.stop().await;
}

/// What `reading` says of where the stage is, as the API gives a position.
trait PositionJson {
    fn position_json(&self) -> Value;
}

impl PositionJson for tetera_ext_api::hal::StageReading {
    fn position_json(&self) -> Value {
        serde_json::to_value(self.position).unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cameras_exposure_gain_and_mode_are_its_configurations_and_one_refused_is_a_422() {
    let bench = Bench::start(Pace::Instant).await;
    let mut configured = Sse::open(bench.at, "/camera/configured").await;
    // On its defaults.
    assert_eq!(bench.get("/camera/exposure").await, 10.0);
    assert_eq!(bench.get("/camera/gain").await, 1.0);
    assert_eq!(bench.get("/camera/mode").await, 0);
    // Rounded, as the camera applies it.
    assert_eq!(bench.put("/camera/exposure", json!(20.004)).await.0, 201);
    let exposure = bench.get("/camera/exposure").await.as_f64().unwrap();
    assert!((exposure - 20.0).abs() < 1e-6, "{exposure}");
    let told = configured
        .until(|c| c["exposure"].as_f64() > Some(19.0))
        .await;
    assert_eq!(told["mode"], 0, "{told}");
    for refused in [json!(5000.0), json!(-1.0)] {
        let (status, said) = bench.put("/camera/exposure", refused.clone()).await;
        assert_eq!(status, 422, "{refused}: {said}");
    }
    assert_eq!(bench.put("/camera/gain", json!(2.04)).await.0, 201);
    let gain = bench.get("/camera/gain").await.as_f64().unwrap();
    assert!((gain - 2.0).abs() < 1e-6, "{gain}");
    let (status, said) = bench.put("/camera/gain", json!(null)).await;
    assert_eq!(status, 422, "{said}");
    // A mode keeps the format, and takes the exposure nearest.
    assert_eq!(bench.put("/camera/mode", json!(1)).await.0, 201);
    assert_eq!(bench.get("/camera/mode").await, 1);
    let exposure = bench.get("/camera/exposure").await.as_f64().unwrap();
    assert!((exposure - 20.0).abs() < 1e-6, "{exposure}");
    let (status, said) = bench.put("/camera/mode", json!(7)).await;
    assert_eq!(status, 422, "{said}");
    let caps = bench.get("/camera/capabilities").await;
    assert_eq!(caps["modes"].as_array().unwrap().len(), 2, "{caps}");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cameras_config_is_the_configuration_it_applied_as_configured_last_told_it() {
    let bench = Bench::start(Pace::Instant).await;
    let mut configured = Sse::open(bench.at, "/camera/configured").await;
    // As a page that has just loaded reads it, before anything is told: on its defaults, the
    // whole of it, the region the whole mode's.
    let config = bench.get("/camera/config").await;
    assert_eq!(config["mode"], 0, "{config}");
    assert_eq!(config["exposure"], 10.0, "{config}");
    assert_eq!(config["gain"], 1.0, "{config}");
    assert!(config["roi"].is_null(), "{config}");
    for part in [
        "format",
        "binning",
        "binning_mode",
        "exposure_auto",
        "white_balance_auto",
        "trigger",
    ] {
        assert!(config.get(part).is_some(), "{part}: {config}");
    }
    // After each change, what `configured` told.
    assert_eq!(bench.put("/camera/mode", json!(1)).await.0, 201);
    let told = configured.until(|c| c["mode"] == 1).await;
    assert_eq!(bench.get("/camera/config").await, told);
    assert_eq!(bench.put("/camera/exposure", json!(20.0)).await.0, 201);
    let told = configured
        .until(|c| c["exposure"].as_f64() > Some(19.0))
        .await;
    assert_eq!(bench.get("/camera/config").await, told);
    assert_eq!(told["mode"], 1, "{told}");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_camera_settings_is_a_panel_of_its_settings_and_vendor_features() {
    let bench = Bench::start(Pace::Instant).await;
    let panel = bench.get("/camera/manual_camera_settings").await;
    let sections = panel["elements"].as_array().unwrap();
    let camera = &sections[0];
    assert_eq!(camera["title"], "Camera", "{panel}");
    let exposure = &camera["elements"][0];
    assert_eq!(exposure["property"], "exposure", "{panel}");
    assert_eq!(exposure["min"], 0.01, "{panel}");
    assert_eq!(exposure["unit"], "ms", "{panel}");
    assert_eq!(exposure.get("broken"), None, "it is served: {panel}");
    assert_eq!(camera["elements"][1]["property"], "gain", "{panel}");
    let mode = &camera["elements"][2];
    assert_eq!(mode["property"], "mode", "{panel}");
    assert_eq!(
        mode["options"][1],
        json!({"label": "binned", "value": 1}),
        "{panel}"
    );
    // Each vendor feature by its kind: a choice, a number, an integer, a toggle, text.
    let features = &sections[1];
    assert_eq!(features["title"], "Vendor features", "{panel}");
    let kinds: Vec<&str> = (features["elements"].as_array().unwrap().iter())
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        &kinds[..5],
        ["select", "number", "integer", "toggle", "text"],
        "{panel}"
    );
    assert_eq!(
        features["elements"][0]["property"], "TestPattern",
        "{panel}"
    );
    for element in features["elements"].as_array().unwrap() {
        assert_eq!(element.get("broken"), None, "each is served: {panel}");
    }
    bench.stop().await;
}

/// The fake camera, whose exposures run half as long once a vendor feature is set, as a
/// GenICam camera's do once its link's throughput limit is lowered (ADR-0038).
struct Narrowing {
    camera: FakeCamera,
    set: AtomicBool,
}

impl Camera for Narrowing {
    fn capabilities(&self) -> CameraCapabilities {
        let mut caps = self.camera.capabilities();
        if self.set.load(Ordering::Acquire) {
            for f in caps.modes.iter_mut().flat_map(|m| m.formats.iter_mut()) {
                f.exposure_ms.span.max /= 2.0;
            }
        }
        caps
    }

    fn config(&self) -> CameraConfig {
        self.camera.config()
    }

    fn configure(&self, config: &CameraConfig) -> Result<()> {
        self.camera.configure(config)
    }

    fn start(&self, sink: Arc<dyn FrameSink>) -> Result<()> {
        self.camera.start(sink)
    }

    fn stop(&self) -> Result<()> {
        self.camera.stop()
    }

    fn is_streaming(&self) -> bool {
        self.camera.is_streaming()
    }

    fn snap(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        self.camera.snap(timeout, cancel)
    }

    fn trigger(&self) -> Result<()> {
        self.camera.trigger()
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<CameraConfig> {
        self.camera.wait(timeout, cancel)
    }

    fn features(&self) -> Vec<Feature> {
        self.camera.features()
    }

    fn feature(&self, name: &str) -> Result<Value> {
        self.camera.feature(name)
    }

    fn set_feature(&self, name: &str, value: &Value) -> Result<()> {
        self.camera.set_feature(name, value)?;
        self.set.store(true, Ordering::Release);
        Ok(())
    }

    fn subscribe(&self) -> Receiver<CameraEvent> {
        self.camera.subscribe()
    }
}

/// The most the panel's exposure takes, in ms.
fn longest_in(panel: &Value) -> f64 {
    let exposure = &panel["elements"][0]["elements"][0];
    assert_eq!(exposure["property"], "exposure", "{panel}");
    exposure["max"].as_f64().expect("its most")
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_camera_can_do_is_asked_again_once_a_vendor_feature_changes_it() {
    let camera = Narrowing {
        camera: FakeCamera::new(Arc::new(ManualClock::default()), 30.0),
        set: AtomicBool::new(false),
    };
    let bench = Bench::with(Given {
        camera: Some(Arc::new(camera)),
        ..Given::default()
    })
    .await;
    let capabilities = async || -> CameraCapabilities {
        serde_json::from_value(bench.get("/camera/capabilities").await).expect("capabilities")
    };
    let before = capabilities().await;
    let longest = before.modes[0].formats[0].exposure_ms.span.max;
    let manual = bench.get("/camera/manual_camera_settings").await;
    assert_eq!(longest_in(&manual), longest);
    let (status, said) = bench.put("/camera/Gamma", json!(2.0)).await;
    assert!((200..300).contains(&status), "{status}: {said}");
    let after = capabilities().await;
    assert_eq!(
        after.modes[0].formats[0].exposure_ms.span.max,
        longest / 2.0
    );
    let manual = bench.get("/camera/manual_camera_settings").await;
    assert_eq!(
        longest_in(&manual),
        longest / 2.0,
        "the panel's, as the camera's now"
    );
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_vendor_feature_is_a_property_of_its_kind_set_under_the_lock() {
    let bench = Bench::start(Pace::Instant).await;
    for (name, value) in [
        ("TestPattern", json!("Ramp")),
        ("Gamma", json!(1.0)),
        ("BlackLevel", json!(0)),
        ("Denoise", json!(false)),
        ("DeviceUserID", json!("")),
        ("DeviceTemperature", json!(21.5)),
    ] {
        assert_eq!(bench.get(&format!("/camera/{name}")).await, value, "{name}");
    }
    // Typed by its kind, with its limits, its unit and its title.
    let base = "http://localhost:5000/";
    let td = teta_wot::server::thing_description(&bench.runtime, "camera", base, &options());
    let td = td.unwrap();
    let property = |name: &str| td["properties"][name].clone();
    let gamma = property("Gamma");
    assert_eq!(gamma["type"], "number", "{gamma}");
    assert_eq!(
        (&gamma["minimum"], &gamma["maximum"]),
        (&json!(0.25), &json!(4.0))
    );
    assert_eq!(gamma["title"], "Gamma", "{gamma}");
    let level = property("BlackLevel");
    assert_eq!(level["type"], "integer", "{level}");
    assert_eq!(level["maximum"], 255, "{level}");
    assert_eq!(property("Denoise")["type"], "boolean");
    assert_eq!(property("DeviceUserID")["maxLength"], 32);
    let warmth = property("DeviceTemperature");
    assert_eq!(warmth["readOnly"], true, "{warmth}");
    assert_eq!(warmth["unit"], "°C", "{warmth}");
    // Set, the camera has it, and says so.
    let mut set = Sse::open(bench.at, "/camera/feature_set").await;
    let (status, said) = bench.put("/camera/Gamma", json!(2.0)).await;
    assert!((200..300).contains(&status), "{status}: {said}");
    assert_eq!(bench.fakes.camera.feature("Gamma").unwrap(), 2.0);
    assert_eq!(bench.get("/camera/Gamma").await, 2.0);
    assert_eq!(set.next().await, json!({"name": "Gamma", "value": 2.0}));
    // One out of its range, of its length, or not among its choices is a 422, and nothing
    // changes.
    for (name, value) in [
        ("Gamma", json!(10.0)),
        ("BlackLevel", json!(300)),
        ("TestPattern", json!("Wavy")),
        ("DeviceUserID", json!("x".repeat(33))),
    ] {
        let (status, said) = bench.put(&format!("/camera/{name}"), value).await;
        assert_eq!(status, 422, "{name}: {said}");
    }
    assert_eq!(bench.fakes.camera.feature("TestPattern").unwrap(), "Ramp");
    assert_eq!(bench.fakes.camera.feature("Gamma").unwrap(), 2.0);
    // One that can only be read can't be set.
    let (status, said) = bench.put("/camera/DeviceTemperature", json!(30.0)).await;
    assert!((400..500).contains(&status), "{status}: {said}");
    assert_eq!(bench.get("/camera/DeviceTemperature").await, 21.5);
    // Setting one takes the instrument lock: busy, 409, while another holds it.
    let scan = Claim::action("smart_scan", "A scan", "test");
    let lock = bench.jobs.lock();
    let held = lock.acquire(&scan, Duration::ZERO, &Cancel::new()).unwrap();
    let at = bench.at;
    let written =
        tokio::spawn(async move { request(at, "PUT", &api("/camera/Denoise"), "true").await });
    bench.waiters(1).await;
    bench.clock().advance(ms(50));
    let (status, said) = written.await.unwrap();
    // teta-wot's lock-busy error for a property, which says nothing of who holds it.
    assert_eq!(status, 409, "{said}");
    assert_eq!(bench.fakes.camera.feature("Denoise").unwrap(), false);
    drop(held);
    let (status, said) = bench.put("/camera/Denoise", json!(true)).await;
    assert!((200..300).contains(&status), "{status}: {said}");
    assert_eq!(bench.fakes.camera.feature("Denoise").unwrap(), true);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_device_serves_its_providers_panel_and_settings_with_what_isnt_served_marked() {
    let panel = Panel::new(vec![
        Number::new("x_min_um", "Least x").unit("µm").into(),
        ReadOnly::new("position", "Position").into(),
        Button::new("home", "Home").into(),
        Number::new("x_max_um", "Most x").into(),
    ]);
    let stage = Provider::new("test-stage", Role::Stage, panel.clone());
    let camera = Provider::new(
        "test-camera",
        Role::Camera,
        Panel::new(vec![Number::new("x_min_um", "Least x").into()]),
    );
    let bench = Bench::with(Given {
        providers: vec![stage, camera],
        ..Given::default()
    })
    .await;
    let served = bench.get("/stage/settings_ui").await;
    let elements = served["elements"].as_array().unwrap();
    for element in &elements[..3] {
        assert_eq!(element.get("broken"), None, "it is served: {served}");
    }
    assert_eq!(
        elements[3]["broken"], true,
        "the provider has no such setting: {served}"
    );
    // A provider's setting is a property, kept for the provider, where the server reads it
    // as it makes the device.
    assert_eq!(bench.get("/stage/x_min_um").await, 0.0);
    let (status, said) = bench.put("/stage/x_min_um", json!(-250.0)).await;
    assert!((200..300).contains(&status), "{status}: {said}");
    assert_eq!(bench.get("/stage/x_min_um").await, -250.0);
    let owner = OwnerId::new("device.test-stage").unwrap();
    let kept = bench.fakes.settings.load(&owner).unwrap().unwrap();
    assert_eq!(kept.values["x_min_um"], -250.0, "{kept:?}");
    // One its schema refuses is a 422, and nothing is kept.
    for refused in [json!("far"), json!(-5000.0)] {
        let (status, said) = bench.put("/stage/x_min_um", refused.clone()).await;
        assert_eq!(status, 422, "{refused}: {said}");
    }
    assert_eq!(bench.get("/stage/x_min_um").await, -250.0);
    // Each device's provider's are its own.
    assert_eq!(bench.get("/camera/x_min_um").await, 0.0);
    let served = bench.get("/camera/settings_ui").await;
    assert_eq!(served["elements"][0].get("broken"), None, "{served}");
    // The camera's settings for the Settings tab end with its provider's.
    let manual = bench.get("/camera/manual_camera_settings").await;
    let last = manual["elements"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["property"], "x_min_um", "{manual}");
    assert_eq!(last.get("broken"), None, "{manual}");
    // A device no provider made has an empty one.
    for thing in ["illumination", "objective"] {
        let served = bench.get(&format!("/{thing}/settings_ui")).await;
        assert_eq!(served, json!({"elements": []}), "{thing}");
    }
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_providers_setting_is_left_out_where_the_thing_has_its_name_or_teta_wot_cant_serve_it() {
    let properties = json!({
        "position": {"type": "number"},
        "properties": {"type": "number"},
        "x_min_um": {"type": "number"},
    });
    let defaults = json!({"position": 1.0, "properties": 2.0, "x_min_um": 3.0});
    let stage = Provider::settled(
        "test-stage",
        Role::Stage,
        Panel::default(),
        properties,
        defaults,
    );
    let bench = Bench::with(Given {
        providers: vec![stage],
        ..Given::default()
    })
    .await;
    // The stage's own position, and the setting that can be served.
    at(&bench.get("/stage/position").await, 0.0, 0.0, 0.0);
    assert_eq!(bench.get("/stage/x_min_um").await, 3.0);
    let base = "http://localhost:5000/";
    let td = teta_wot::server::thing_description(&bench.runtime, "stage", base, &options());
    let td = td.unwrap();
    assert_eq!(td["properties"]["position"]["readOnly"], true, "{td}");
    assert_eq!(td["properties"].get("properties"), None, "{td}");
    assert_eq!(td["properties"]["x_min_um"]["type"], "number", "{td}");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn their_descriptions_and_the_openapi_document_have_every_affordance() {
    let bench = Bench::start(Pace::Instant).await;
    let base = "http://localhost:5000/";
    let td = |thing: &str| {
        teta_wot::server::thing_description(&bench.runtime, thing, base, &options()).unwrap()
    };
    let stage = td("stage");
    let properties = stage["properties"].as_object().unwrap();
    for name in [
        "position",
        "moving",
        "state",
        "axis_names",
        "um_per_step",
        "backlash_steps",
        "axis_inverted",
        "capabilities",
        "settings_ui",
    ] {
        assert!(properties.contains_key(name), "stage's {name}: {stage}");
    }
    assert_eq!(
        stage["properties"]["position"]["observable"], true,
        "{stage}"
    );
    assert_eq!(stage["properties"]["position"]["readOnly"], true, "{stage}");
    let actions = stage["actions"].as_object().unwrap();
    for name in [
        "move_relative",
        "move_absolute",
        "move_to_origin",
        "set_zero_position",
        "jog",
        "halt",
        "home",
    ] {
        assert!(actions.contains_key(name), "stage's {name}: {stage}");
    }
    assert!(stage["events"].get("arrived").is_some(), "{stage}");
    let camera = td("camera");
    for name in [
        "exposure",
        "gain",
        "mode",
        "config",
        "capabilities",
        "manual_camera_settings",
    ] {
        assert!(
            camera["properties"].get(name).is_some(),
            "camera's {name}: {camera}"
        );
    }
    assert_eq!(camera["properties"]["config"]["readOnly"], true, "{camera}");
    let light = td("illumination");
    for name in ["set_led", "flash"] {
        assert!(
            light["actions"].get(name).is_some(),
            "illumination's {name}: {light}"
        );
    }
    assert!(light["properties"].get("led_on").is_some(), "{light}");
    let objective = td("objective");
    for name in ["positions", "current", "turning_to"] {
        assert!(
            objective["properties"].get(name).is_some(),
            "objective's {name}"
        );
    }
    let openapi = teta_wot::server::openapi(&bench.runtime, &options());
    let paths = openapi["paths"].as_object().unwrap();
    for path in [
        "/api/v1/stage/jog",
        "/api/v1/stage/position",
        "/api/v1/camera/manual_camera_settings",
        "/api/v1/camera/config",
        "/api/v1/illumination/flash",
        "/api/v1/objective/select",
    ] {
        assert!(paths.contains_key(path), "{path}");
    }
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn set_led_turns_the_first_channel_on_or_off_and_led_on_follows() {
    let bench = Bench::start(Pace::Instant).await;
    let mut led_on = Sse::open(bench.at, "/illumination/led_on").await;
    assert_eq!(bench.get("/illumination/led_on").await, false);
    let light = bench.get("/illumination/light").await;
    assert_eq!(light[0]["channel"], "transmitted", "{light}");
    assert_eq!(light[1]["channel"], "reflected", "{light}");
    // On its defaults, on.
    assert_eq!(
        *completed(&bench.run("/illumination/set_led", json!({})).await),
        true
    );
    assert_eq!(led_on.next().await, true);
    assert_eq!(bench.get("/illumination/led_on").await, true);
    let record = bench
        .run(
            "/illumination/set_led",
            json!({"led_on": true, "level": 0.5}),
        )
        .await;
    assert_eq!(*completed(&record), true);
    let light = bench.get("/illumination/light").await;
    assert_eq!(light[0]["level"], 0.5, "{light}");
    let record = bench
        .run("/illumination/set_led", json!({"led_on": false}))
        .await;
    assert_eq!(*completed(&record), false);
    assert_eq!(led_on.until(|on| *on == false).await, false);
    // A level the light doesn't take fails, and changes nothing.
    let record = bench
        .run("/illumination/set_led", json!({"level": 2.0}))
        .await;
    failed(&record);
    let lit = bench.fakes.illumination.state("transmitted").unwrap();
    assert!(!lit.on, "{lit:?}");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn flash_blinks_the_led_on_the_clock_and_ends_on_even_when_cancelled() {
    let bench = Bench::start(Pace::Instant).await;
    let mut led_on = Sse::open(bench.at, "/illumination/led_on").await;
    assert_eq!(
        *completed(&bench.run("/illumination/set_led", json!({})).await),
        true
    );
    assert_eq!(led_on.next().await, true);
    // On its defaults: 10 flashes, each 500 ms off and 500 ms on, seen as they come.
    let flashed = bench.invoke("/illumination/flash", json!({})).await;
    for _ in 0..10 {
        assert_eq!(led_on.next().await, false);
        bench.waiters(1).await;
        bench.clock().advance(ms(500));
        assert_eq!(led_on.next().await, true);
        bench.waiters(1).await;
        bench.clock().advance(ms(500));
    }
    assert_eq!(*completed(&bench.ended(&flashed).await), true);
    // Cancelled while it is off, it ends on.
    let flashed = bench
        .invoke(
            "/illumination/flash",
            json!({"number_of_flashes": 3, "dt": 100}),
        )
        .await;
    bench.waiters(1).await;
    let lit = bench.fakes.illumination.state("transmitted").unwrap();
    assert!(!lit.on, "{lit:?}");
    let path = api(&format!("/action_invocations/{}", flashed.id()));
    let (status, said) = request(bench.at, "DELETE", &path, "").await;
    assert!((200..300).contains(&status), "{status}: {said}");
    let record = bench.ended(&flashed).await;
    assert_eq!(record["status"], "cancelled", "{record}");
    let lit = bench.fakes.illumination.state("transmitted").unwrap();
    assert!(lit.on, "{lit:?}");
    // Out of its bounds, refused.
    for refused in [
        json!({"number_of_flashes": 0}),
        json!({"dt": 0}),
        json!({"dt": 60_000}),
    ] {
        let (status, said) = request(
            bench.at,
            "POST",
            &api("/illumination/flash"),
            &refused.to_string(),
        )
        .await;
        assert_eq!(status, 422, "{refused}: {said}");
    }
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn select_turns_the_turret_and_current_follows() {
    let bench = Bench::start(Pace::Instant).await;
    let mut turning = Sse::open(bench.at, "/objective/turning_to").await;
    let positions = bench.get("/objective/positions").await;
    let names: Vec<&str> = (positions.as_array().unwrap().iter())
        .map(|o| o["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["5x", "10x", "20x", "50x"]);
    assert_eq!(bench.get("/objective/current").await["name"], "5x");
    let selected = bench
        .invoke("/objective/select", json!({"name": "20x"}))
        .await;
    assert_eq!(turning.next().await, "20x");
    // The turret's timer, and the select's wait: 200 ms on the clock.
    bench.waiters(2).await;
    bench.clock().advance(ms(200));
    let record = bench.ended(&selected).await;
    assert_eq!(completed(&record)["name"], "20x", "{record}");
    assert_eq!(bench.get("/objective/current").await["name"], "20x");
    assert_eq!(turning.next().await, Value::Null);
    let record = bench.run("/objective/select", json!({"name": "7x"})).await;
    assert!(
        failed(&record)["detail"]
            .as_str()
            .unwrap()
            .contains("not_found"),
        "{record}"
    );
    let (status, said) = request(bench.at, "POST", &api("/objective/select"), "{}").await;
    assert_eq!(status, 422, "{said}");
    bench.stop().await;
}
