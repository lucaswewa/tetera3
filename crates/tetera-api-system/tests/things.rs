//! The system Things, served in process by teta-wot's server on a port the system picks,
//! under the API's prefix, over the HAL's fakes on a manual clock and a fake of Windows'
//! programs: the status as the devices, the jobs, the lock, the host's readings and the
//! packages say; the log, in pages, filtered, as it is kept, and its files; the settings,
//! across a restart; the host; and the power actions, which run nothing but the fake.
//! P1.16's test kit isn't written yet, so this serves them as `tetera-api-core`'s and
//! `tetera-api-devices`' tests do (P1.18's notes). The extensions' test went with their
//! Thing to `tetera-api-ext`, at M2's kickoff.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use teta_wot::Invocation;
use teta_wot::prelude::{Action, Runtime, Thing, ThingDefinition, ThingServer};
use tetera_api_core::{API_PREFIX, Backend, Host, Slot};
use tetera_api_system::health::EVERY;
use tetera_api_system::{
    FakePrograms, Gpu, Listening, Logs, Machine, PowerSettings, Programs, Windows,
};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Cancel, Clock, Result, UtcTime};
use tetera_ext_api::extension::{self, About};
use tetera_ext_api::hal::Stage;
use tetera_ext_api::hal::fake::{CameraFault, FakeStage, Pace, StageFault};
use tetera_ext_api::job::{
    Claim, FakeJobService, JobContext, JobResult, JobService, JobSpec, LockUse,
};
use tetera_ext_api::panels::{PanelEntry, PanelPlace};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{Panel, ReadOnly, SettingsStore};
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_api::workflow::{Device, Devices, Instrument, Role};
use tetera_ext_host::Extensions;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// How long a test waits for what it expects, in real time, before it fails: a safety net,
/// never a measure.
const NET: Duration = Duration::from_secs(10);

/// `path` in the API, under its prefix: `/status/level` is `/api/v1/status/level`.
fn api(path: &str) -> String {
    format!("{API_PREFIX}{path}")
}

/// The process's log: the subscriber every test's records go to, with invocations' logs as
/// the server keeps them, and nothing on the console. Each test finds its own records by
/// their target or their text, as the tests run side by side.
fn process_logs() -> Logs {
    static LOGS: OnceLock<Logs> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::new(None);
        let kept = logs.layer().with_filter(LevelFilter::INFO);
        let invocations = teta_wot::logging::invocation_log_layer(false);
        let _ = tracing_subscriber::registry()
            .with(kept)
            .with(invocations)
            .try_init();
        logs
    })
    .clone()
}

/// A folder of the test's own, under the system's temporary folder, removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("tetera-api-system-things-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What the bench's `echo` Thing says.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct Said {
    text: String,
}

/// A Thing beside the system Things whose action logs, so that a record is logged in an
/// invocation.
struct Echo;

impl Thing for Echo {
    fn definition() -> ThingDefinition<Self> {
        let say = Action::new(|_: Arc<Echo>, _ctx, said: Said| async move {
            tracing::info!(target: "things::echo", "echo: {}", said.text);
            Ok(said.text)
        })
        .global_lock(false);
        ThingDefinition::new("Echo").action("say", say)
    }
}

/// The machine a bench's host shows.
fn machine() -> Machine {
    Machine {
        hostname: "LAB-MICROSCOPE-2".into(),
        windows: Some(Windows {
            name: "Windows 11 Pro".into(),
            release: Some("26H2".into()),
            build: "26300.10251".into(),
        }),
        gpus: vec![Gpu {
            name: "NVIDIA GeForce RTX 3070 Ti Laptop GPU".into(),
            vendor: Some("NVIDIA".into()),
            driver: Some("32.0.16.2124".into()),
            memory_bytes: 8 << 30,
        }],
    }
}

/// What a bench is made of, besides the fakes.
#[derive(Default)]
struct Given {
    /// The log the host gives the `logs` Thing: the process's, unless given.
    logs: Option<Logs>,
    /// The settings store: the fakes' own, unless given.
    settings: Option<Arc<dyn SettingsStore>>,
    /// The devices, and the slots the configuration names: all four fakes, made, unless
    /// given.
    devices: Option<(Devices, Vec<Slot>)>,
    /// The fakes, as the test has set them before the server starts: new ones, unless given.
    fakes: Option<FakeInstrument>,
    /// The server doesn't say where it listens.
    port_unsaid: bool,
    /// Windows' programs, faked: a healthy host's readings, in a console, unless given.
    programs: Option<Arc<FakePrograms>>,
    /// The compute backend: CUDA on the laptop's GPU, unless given.
    backend: Option<Backend>,
    /// The packages this start loaded: none among the host's services, unless given.
    packages: Option<Arc<Extensions>>,
    /// The configuration's `[power]`: none among the host's services, unless given.
    power: Option<PowerSettings>,
}

/// The fakes, the host's job service, and the system Things, with `echo`, served on a port
/// the system picked.
struct Bench {
    fakes: FakeInstrument,
    programs: Arc<FakePrograms>,
    jobs: Arc<FakeJobService>,
    runtime: Arc<Runtime>,
    at: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    serving: Option<JoinHandle<std::result::Result<(), teta_wot::server::ServeError>>>,
}

impl Bench {
    async fn start() -> Self {
        Self::with(Given::default()).await
    }

    async fn with(given: Given) -> Self {
        let logs = given.logs.unwrap_or_else(process_logs);
        let _ = process_logs();
        let fakes = given.fakes.unwrap_or_default();
        let clock: Arc<dyn Clock> = Arc::new(fakes.clock.clone());
        let mut registrar = Registrar::new();
        let about = About::new("tetera.test", "Test", Version::new(1, 0, 0));
        let register = |r: &mut Registrar| -> Result<()> {
            let panel = Panel::new(vec![ReadOnly::new("hostname", "Host").into()]);
            r.panel(PanelEntry::new(
                "test.host",
                "Host",
                PanelPlace::Settings,
                "system",
                panel,
            ))
        };
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        let jobs = Arc::new(FakeJobService::new(clock.clone()));
        let settings: Arc<dyn SettingsStore> = given.settings.unwrap_or(fakes.settings.clone());
        let workflows = Arc::new(registrar.workflows().clone());
        let listening = Arc::new(Listening::new());
        let (devices, slots) = given.devices.unwrap_or_else(|| {
            let slot = |&role: &Role| Slot::made(role, format!("fake-{role}"));
            (fakes.devices(), Role::ORDER.iter().map(slot).collect())
        });
        let instrument =
            Instrument::new(fakes.store.clone(), settings, workflows, fakes.log.clone())
                .with_devices(devices);
        let programs = given
            .programs
            .unwrap_or_else(|| Arc::new(FakePrograms::healthy()));
        let backend = given.backend.unwrap_or_else(|| {
            Backend::new("cuda", "CUDA on the NVIDIA GeForce RTX 3070 Ti Laptop GPU")
        });
        let mut host = Host::builder(Arc::new(registrar), instrument, jobs.clone(), clock)
            .data_root(r"C:\ProgramData\Tetera")
            .backend(backend)
            .service(Arc::new(logs.clone()))
            .service(Arc::new(machine()))
            .service(listening.clone())
            .service(Arc::new(Programs::new(programs.clone())));
        if let Some(packages) = given.packages {
            host = host.service(packages);
        }
        if let Some(power) = given.power {
            host = host.service(Arc::new(power));
        }
        for slot in slots {
            host = host.slot(slot);
        }
        let host = host.build();
        let set = tetera_api_system::things(&host);
        assert_eq!(
            set.names(),
            ["system", "status", "settings", "logs", "power"]
        );
        assert!(
            set.has_routes(),
            "the log's files are downloaded beside the Things"
        );
        let server = set
            .add_to(ThingServer::builder().api_prefix(API_PREFIX))
            .thing("echo", Echo)
            .build()
            .unwrap();
        let runtime = server.runtime().clone();
        logs.attach(runtime.invocations());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        if !given.port_unsaid {
            listening.set(at);
        }
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve_with(listener, async {
            let _ = stopped.await;
        }));
        // Answered once the Things have started.
        assert_eq!(request(at, "GET", &api("/things/"), "").await.0, 200);
        Self {
            fakes,
            programs,
            jobs,
            runtime,
            at,
            stop: Some(stop),
            serving: Some(serving),
        }
    }

    async fn get(&self, path: &str) -> Value {
        let (status, said) = request(self.at, "GET", &api(path), "").await;
        assert_eq!(status, 200, "GET {path}: {said}");
        serde_json::from_str(&said).unwrap()
    }

    /// Invokes the action at `path` with `input`: its invocation.
    async fn invoke(&self, path: &str, input: Value) -> Arc<Invocation> {
        let (status, said) = request(self.at, "POST", &api(path), &input.to_string()).await;
        assert_eq!(status, 201, "POST {path}: {said}");
        let record: Value = serde_json::from_str(&said).unwrap();
        let id = record["id"].as_str().unwrap().parse().unwrap();
        self.runtime.invocations().get(id).unwrap()
    }

    /// Invokes the action at `path` with `input`, and waits for it to end: its record, as
    /// the API gives it.
    async fn run(&self, path: &str, input: Value) -> Value {
        let invocation = self.invoke(path, input).await;
        let ended = tokio::time::timeout(NET, invocation.wait()).await;
        if ended.is_err() {
            panic!("{:?} didn't end", invocation.record());
        }
        let id = invocation.id();
        self.get(&format!("/action_invocations/{id}")).await
    }

    /// The status, once `ok` is true of it: now, or as `changed`, opened before, says it
    /// next. A change after `changed` was opened is in one or the other.
    async fn status_until(&self, changed: &mut Sse, ok: impl Fn(&Value) -> bool) -> Value {
        let now = self.get("/status/status").await;
        if ok(&now) {
            return now;
        }
        changed.until(ok).await
    }

    /// The page of the log `query` asks for.
    async fn search(&self, query: Value) -> Value {
        completed(&self.run("/logs/search", query).await).clone()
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
    /// Ends what a failed test leaves waiting, so that it fails instead of hanging.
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

/// The messages of a page's records.
fn messages(page: &Value) -> Vec<String> {
    (page["entries"].as_array().into_iter().flatten())
        .map(|entry| entry["message"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// `method` `path` with `body`, as JSON, on a connection of its own to `at`: the status, its
/// head, and the body of the answer.
async fn exchange(at: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String, String) {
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
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
    (status, head.to_ascii_lowercase(), body.to_owned())
}

/// The same: the status, and the body.
async fn request(at: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String) {
    let (status, _, body) = exchange(at, method, path, body).await;
    (status, body)
}

/// A stream of server-sent events: what an event's values are, as they come.
struct Sse {
    stream: TcpStream,
    read: String,
}

impl Sse {
    /// Subscribes to the event at `path`, from now on.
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

/// The health of the device in `role`, as `status` says it.
fn device<'a>(status: &'a Value, role: &str) -> &'a Value {
    let devices = status["devices"].as_array().expect("devices");
    devices.iter().find(|d| d["role"] == role).expect(role)
}

#[tokio::test]
async fn the_status_is_degraded_while_the_camera_is_disconnected_and_healthy_once_it_is_back() {
    let bench = Bench::start().await;
    let status = bench.get("/status/status").await;
    assert_eq!(status["level"], "healthy", "{status}");
    let roles: Vec<&str> = (status["devices"].as_array().unwrap().iter())
        .map(|d| d["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["stage", "objective", "illumination", "camera"]);
    assert_eq!(device(&status, "camera")["kind"], "fake-camera");

    let mut changed = Sse::open(bench.at, "/status/changed").await;
    bench.fakes.camera.inject(CameraFault::Disconnect);
    let degraded = changed.until(|s| s["level"] == "degraded").await;
    let camera = device(&degraded, "camera");
    assert_eq!(camera["level"], "degraded");
    assert_eq!(
        camera["reasons"],
        json!(["disconnected: the fake camera was disconnected"])
    );
    assert_eq!(device(&degraded, "stage")["level"], "healthy");
    assert_eq!(bench.get("/status/level").await, "degraded");

    bench.fakes.camera.inject(CameraFault::Reconnect);
    let healthy = changed.until(|s| s["level"] == "healthy").await;
    assert_eq!(device(&healthy, "camera")["reasons"], json!([]));
    assert_eq!(bench.get("/status/level").await, "healthy");
    bench.stop().await;
}

#[tokio::test]
async fn a_stage_in_alarm_is_a_fault_until_it_is_homed() {
    let bench = Bench::start().await;
    let mut changed = Sse::open(bench.at, "/status/changed").await;
    bench.fakes.stage.inject(StageFault::Alarm);
    let fault = changed.until(|s| s["level"] == "fault").await;
    assert_eq!(
        device(&fault, "stage")["reasons"],
        json!([
            "in alarm: home it to clear it",
            "it failed: hardware: the stage hit a limit"
        ])
    );
    bench.fakes.stage.home().unwrap();
    let healthy = changed.until(|s| s["level"] == "healthy").await;
    assert_eq!(device(&healthy, "stage")["reasons"], json!([]));
    bench.stop().await;
}

#[tokio::test]
async fn a_stage_that_doesnt_home_in_alarm_is_a_fault_until_it_is_unlocked() {
    let mut fakes = FakeInstrument::new();
    let clock: Arc<dyn Clock> = Arc::new(fakes.clock.clone());
    fakes.stage = Arc::new(FakeStage::new(clock, Pace::Instant).without_home());
    let bench = Bench::with(Given {
        fakes: Some(fakes),
        ..Given::default()
    })
    .await;
    let mut changed = Sse::open(bench.at, "/status/changed").await;
    bench.fakes.stage.inject(StageFault::Alarm);
    let fault = changed.until(|s| s["level"] == "fault").await;
    assert_eq!(
        device(&fault, "stage")["reasons"],
        json!([
            "in alarm: unlock it to clear it",
            "it failed: hardware: the stage hit a limit"
        ])
    );
    // `home` unlocks it where it stands.
    bench.fakes.stage.home().unwrap();
    let healthy = changed.until(|s| s["level"] == "healthy").await;
    assert_eq!(device(&healthy, "stage")["reasons"], json!([]));
    bench.stop().await;
}

#[tokio::test]
async fn the_status_shows_who_holds_the_lock_and_the_jobs_running() {
    let bench = Bench::start().await;
    let mut changed = Sse::open(bench.at, "/status/changed").await;
    let lock = bench.jobs.lock();
    let claim = Claim::action("stage.move_absolute", "Move to the slide", "test");
    let held = lock
        .acquire(&claim, Duration::ZERO, &Cancel::new())
        .unwrap();
    let holding = changed
        .until(|s| s["lock"]["holder"]["claim"]["title"] == "Move to the slide")
        .await;
    assert_eq!(holding["level"], "healthy", "holding the lock is no fault");
    drop(held);
    changed.until(|s| s["lock"]["holder"].is_null()).await;

    let (go, wait) = std::sync::mpsc::channel::<()>();
    let spec = JobSpec::new("test.wait", "Waiting for the test", "test", LockUse::OptOut);
    let work = Box::new(move |_: &JobContext| {
        let _ = wait.recv();
        Ok(JobResult::default())
    });
    bench.jobs.submit(spec, work).unwrap();
    let running = |s: &Value| {
        (s["jobs"].as_array().into_iter().flatten())
            .any(|job| job["title"] == "Waiting for the test" && job["state"] == "running")
    };
    let status = changed.until(running).await;
    assert_eq!(status["jobs"][0]["kind"], "test.wait");
    go.send(()).unwrap();
    changed
        .until(|s| s["jobs"].as_array().is_some_and(Vec::is_empty))
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn a_device_the_configuration_names_that_wasnt_made_degrades_the_status() {
    let fakes = FakeInstrument::new();
    let devices = Devices::new().with(Device::Stage(fakes.stage.clone()));
    let slots = vec![
        Slot::made(Role::Stage, "fake-stage"),
        Slot::missing(Role::Camera, "basler", "no camera answered"),
    ];
    let bench = Bench::with(Given {
        devices: Some((devices, slots)),
        ..Given::default()
    })
    .await;
    let status = bench.get("/status/status").await;
    assert_eq!(status["level"], "degraded");
    assert_eq!(status["devices"].as_array().unwrap().len(), 2);
    let camera = device(&status, "camera");
    assert_eq!(camera["kind"], "basler");
    assert_eq!(
        camera["reasons"],
        json!(["it wasn't made: no camera answered"])
    );
    assert_eq!(device(&status, "stage")["level"], "healthy");
    bench.stop().await;
}

#[tokio::test]
async fn the_log_pages_back_from_the_newest_and_on_from_a_record_and_filters_by_level() {
    let bench = Bench::start().await;
    for i in 0..25 {
        if i % 5 == 4 {
            tracing::warn!(target: "things::paging", "paging {i}");
        } else {
            tracing::info!(target: "things::paging", "paging {i}");
        }
    }
    let named = |from: u32, to: u32| {
        (from..to)
            .map(|i| format!("paging {i}"))
            .collect::<Vec<_>>()
    };
    let newest = bench
        .search(json!({"target": "things::paging", "limit": 10}))
        .await;
    assert_eq!(messages(&newest), named(15, 25));
    assert_eq!(newest["more"], true);
    let first = newest["entries"][0]["seq"].as_u64().unwrap();
    let back = bench
        .search(json!({"target": "things::paging", "limit": 10, "before": first}))
        .await;
    assert_eq!(messages(&back), named(5, 15));
    let first = back["entries"][0]["seq"].as_u64().unwrap();
    let oldest = bench
        .search(json!({"target": "things::paging", "limit": 10, "before": first}))
        .await;
    assert_eq!(messages(&oldest), named(0, 5));
    assert_eq!(oldest["more"], false, "nothing older");

    let warnings = bench
        .search(json!({"target": "things::paging", "level": "warn"}))
        .await;
    assert_eq!(
        messages(&warnings),
        [
            "paging 4",
            "paging 9",
            "paging 14",
            "paging 19",
            "paging 24"
        ]
    );
    assert!(
        (warnings["entries"].as_array().unwrap().iter()).all(|e| e["level"] == "warn"),
        "{warnings}"
    );
    let seen = warnings["entries"][3]["seq"].as_u64().unwrap();
    let on = bench
        .search(json!({"target": "things::paging", "after": seen, "limit": 2}))
        .await;
    assert_eq!(messages(&on), ["paging 20", "paging 21"]);
    assert_eq!(on["more"], true, "newer ones match");
    let text = bench
        .search(json!({"target": "things::paging", "text": "PAGING 1"}))
        .await;
    assert_eq!(messages(&text).len(), 11, "1, and 10 to 19");

    let (status, said) = request(
        bench.at,
        "POST",
        &api("/logs/search"),
        &json!({"level": "loud"}).to_string(),
    )
    .await;
    assert_eq!(status, 422, "a level that isn't one: {said}");
    let ring = bench.get("/logs/ring").await;
    assert_eq!(ring["capacity"], 10_000);
    assert!(ring["last_seq"].as_u64().unwrap() >= 25, "{ring}");
    bench.stop().await;
}

#[tokio::test]
async fn a_record_logged_in_an_action_names_its_invocation_thing_and_action() {
    let bench = Bench::start().await;
    let record = bench
        .run("/echo/say", json!({"text": "named by its action"}))
        .await;
    assert_eq!(completed(&record), "named by its action");
    let id = record["id"].as_str().unwrap();
    let page = bench.search(json!({"invocation": id})).await;
    let entries = page["entries"].as_array().unwrap();
    let echoed = (entries.iter())
        .find(|e| e["message"] == "echo: named by its action")
        .unwrap_or_else(|| panic!("{page}"));
    assert_eq!(echoed["invocation"], id);
    assert_eq!(echoed["thing"], "echo");
    assert_eq!(echoed["action"], "say");
    assert_eq!(echoed["target"], "things::echo");
    bench.stop().await;
}

#[tokio::test]
async fn each_record_is_said_as_it_is_kept() {
    // A log of the test's own, which only this thread's record goes to: teta-wot keeps five
    // messages for a subscriber, and the process's log would pass on every test's records.
    let logs = Logs::new(None);
    let bench = Bench::with(Given {
        logs: Some(logs.clone()),
        ..Given::default()
    })
    .await;
    let mut record = Sse::open(bench.at, "/logs/record").await;
    let own = tracing_subscriber::registry().with(logs.layer());
    tracing::subscriber::with_default(own, || {
        tracing::warn!(target: "things::record", "said as it was kept");
    });
    let said = record.next().await;
    assert_eq!(said["message"], "said as it was kept", "{said}");
    assert_eq!(said["level"], "warn");
    assert_eq!(said["target"], "things::record");
    assert_eq!(said["seq"], 1, "the first record its log kept");
    bench.stop().await;
}

#[tokio::test]
async fn the_log_files_are_listed_and_downloaded_as_text_and_no_other_file_is() {
    let scratch = Scratch::new();
    let file = scratch.path().join("tetera-server.log");
    std::fs::write(&file, "this run\nits second line\n").unwrap();
    std::fs::write(
        scratch.path().join("tetera-server.previous.log"),
        "the run before\n",
    )
    .unwrap();
    std::fs::write(scratch.path().join("secret.txt"), "not a log\n").unwrap();
    let bench = Bench::with(Given {
        logs: Some(Logs::new(Some(file))),
        ..Given::default()
    })
    .await;
    let files = bench.get("/logs/files").await;
    let names: Vec<&str> = (files.as_array().unwrap().iter())
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["tetera-server.log", "tetera-server.previous.log"]);
    assert_eq!(files[0]["run"], "this");
    assert_eq!(files[0]["bytes"], 25);
    assert_eq!(files[1]["run"], "previous");

    let href = files[0]["href"].as_str().unwrap();
    assert_eq!(href, "/api/v1/logs/files/tetera-server.log");
    let (status, head, body) = exchange(bench.at, "GET", href, "").await;
    assert_eq!(status, 200, "{head}");
    assert!(
        head.contains("content-type: text/plain; charset=utf-8"),
        "{head}"
    );
    assert!(
        head.contains("content-disposition: attachment; filename=\"tetera-server.log\""),
        "{head}"
    );
    assert_eq!(body, "this run\nits second line\n");
    let (status, _, body) = exchange(bench.at, "GET", files[1]["href"].as_str().unwrap(), "").await;
    assert_eq!((status, body.as_str()), (200, "the run before\n"));

    for other in ["secret.txt", "..%5Csecret.txt", "tetera-server.log.part"] {
        let (status, head, body) =
            exchange(bench.at, "GET", &api(&format!("/logs/files/{other}")), "").await;
        assert_eq!(status, 404, "{other}: {body}");
        assert!(
            head.contains("content-type: application/problem+json"),
            "{head}"
        );
        let problem: Value = serde_json::from_str(&body).unwrap();
        assert!(
            problem["type"].as_str().unwrap().ends_with("#not_found"),
            "{problem}"
        );
    }
    bench.stop().await;
}

#[tokio::test]
async fn settings_survive_a_restart() {
    let scratch = Scratch::new();
    let folder = scratch.path().join("settings");
    let store = tetera_api_system::settings(&folder).unwrap();
    let bench = Bench::with(Given {
        settings: Some(store),
        ..Given::default()
    })
    .await;
    let written = bench
        .run(
            "/settings/write",
            json!({"owner": "app.display", "values": {"theme": "dark", "accent": "teal"}}),
        )
        .await;
    assert_eq!(
        completed(&written),
        &json!({"version": 1, "values": {"theme": "dark", "accent": "teal"}})
    );
    let set = bench
        .run(
            "/settings/set",
            json!({"owner": "app.display", "name": "theme", "value": "light"}),
        )
        .await;
    assert_eq!(
        completed(&set)["values"]["accent"],
        "teal",
        "the others kept"
    );
    bench.stop().await;

    let store = tetera_api_system::settings(&folder).unwrap();
    let bench = Bench::with(Given {
        settings: Some(store),
        ..Given::default()
    })
    .await;
    let read = bench
        .run("/settings/read", json!({"owner": "app.display"}))
        .await;
    assert_eq!(
        completed(&read),
        &json!({"version": 1, "values": {"theme": "light", "accent": "teal"}})
    );
    assert_eq!(bench.get("/settings/owners").await, json!(["app.display"]));
    let none = bench
        .run("/settings/read", json!({"owner": "app.stage"}))
        .await;
    assert_eq!(completed(&none), &Value::Null, "nothing kept");
    bench.stop().await;
}

#[tokio::test]
async fn only_the_apps_settings_are_written_here_and_each_change_is_said() {
    let bench = Bench::start().await;
    let mut changed = Sse::open(bench.at, "/settings/changed").await;
    let refused = bench
        .run(
            "/settings/write",
            json!({"owner": "device.fake-stage", "values": {"x_min_um": 1}}),
        )
        .await;
    let problem = failed(&refused);
    let detail = problem["detail"].as_str().unwrap_or_default();
    assert!(detail.starts_with("invalid_argument: "), "{problem}");
    assert!(detail.contains("device.fake-stage"), "{problem}");
    let refused = bench
        .run("/settings/reset", json!({"owner": "workflow.capture"}))
        .await;
    failed(&refused);

    bench
        .run(
            "/settings/set",
            json!({"owner": "app", "name": "accent", "value": "teal"}),
        )
        .await;
    let said = changed.next().await;
    assert_eq!(
        said,
        json!({"owner": "app", "stored": {"version": 1, "values": {"accent": "teal"}}})
    );
    let reset = bench.run("/settings/reset", json!({"owner": "app"})).await;
    assert_eq!(completed(&reset), true);
    assert_eq!(
        changed.next().await,
        json!({"owner": "app", "stored": null})
    );
    let again = bench.run("/settings/reset", json!({"owner": "app"})).await;
    assert_eq!(completed(&again), false, "nothing was kept");

    let (status, said) = request(
        bench.at,
        "POST",
        &api("/settings/read"),
        &json!({"owner": "Not An Owner"}).to_string(),
    )
    .await;
    assert_ne!(status, 201, "an owner that isn't one: {said}");
    bench.stop().await;
}

#[tokio::test]
async fn the_system_says_the_host_its_versions_its_gpus_and_its_backend() {
    let bench = Bench::start().await;
    assert_eq!(bench.get("/system/hostname").await, "LAB-MICROSCOPE-2");
    assert_eq!(
        bench.get("/system/version").await,
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(
        bench.get("/system/extension_api").await,
        tetera_ext_api::version::API
    );
    assert_eq!(
        bench.get("/system/windows").await,
        json!({"name": "Windows 11 Pro", "release": "26H2", "build": "26300.10251"})
    );
    let gpus = bench.get("/system/gpus").await;
    assert_eq!(gpus[0]["name"], "NVIDIA GeForce RTX 3070 Ti Laptop GPU");
    assert_eq!(gpus[0]["memory_bytes"], 8u64 << 30);
    assert_eq!(
        bench.get("/system/backend").await,
        json!({"name": "cuda", "why": "CUDA on the NVIDIA GeForce RTX 3070 Ti Laptop GPU"})
    );
    assert_eq!(
        bench.get("/system/data_root").await,
        r"C:\ProgramData\Tetera"
    );
    assert_eq!(bench.get("/system/port").await, bench.at.port());
    assert_eq!(bench.get("/system/started").await, "1970-01-01T00:00:00Z");
    assert_eq!(bench.get("/system/uptime").await, 0.0);
    bench.fakes.clock.advance(Duration::from_millis(1_500));
    assert_eq!(bench.get("/system/uptime").await, 1_500.0);
    bench.stop().await;
}

#[tokio::test]
async fn a_stage_already_in_alarm_as_the_server_starts_is_a_fault() {
    let fakes = FakeInstrument::new();
    fakes.stage.inject(StageFault::Alarm);
    let bench = Bench::with(Given {
        fakes: Some(fakes),
        ..Given::default()
    })
    .await;
    let status = bench.get("/status/status").await;
    assert_eq!(status["level"], "fault", "{status}");
    assert_eq!(
        device(&status, "stage")["reasons"],
        json!(["in alarm: home it to clear it"])
    );
    bench.stop().await;
}

#[tokio::test]
async fn the_port_is_null_until_the_server_says_where_it_listens() {
    let bench = Bench::with(Given {
        port_unsaid: true,
        ..Given::default()
    })
    .await;
    assert_eq!(bench.get("/system/port").await, Value::Null);
    bench.stop().await;
}

/// The request the power Thing makes of `input`.
async fn ask(bench: &Bench, input: Value) -> Value {
    completed(&bench.run("/power/request", input).await).clone()
}

/// What the power Thing does with the request `token`: its outcome.
async fn confirm(bench: &Bench, token: &Value) -> Value {
    completed(&bench.run("/power/confirm", json!({ "token": token })).await).clone()
}

/// Why the action at `path` refused `input`: its problem's detail.
async fn refusal(bench: &Bench, path: &str, input: Value) -> String {
    let record = bench.run(path, input).await;
    failed(&record)["detail"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// A healthy host whose `sc` says this process is the service `Tetera`, which may restart
/// itself. Its programs are a fake's: nothing here powers anything off.
fn as_the_service() -> Arc<FakePrograms> {
    let programs = Arc::new(FakePrograms::healthy());
    programs.service(Some(std::process::id()));
    programs
}

/// Whether nothing that acts ran: no `shutdown`, and nothing started.
fn nothing_acted(programs: &FakePrograms) -> bool {
    programs.with("shutdown.exe").is_empty() && programs.started().is_empty()
}

#[tokio::test]
async fn each_power_action_runs_its_command_after_its_confirmation_alone_and_once() {
    let programs = as_the_service();
    let bench = Bench::with(Given {
        programs: Some(programs.clone()),
        ..Given::default()
    })
    .await;
    let actions = bench.get("/power/actions").await;
    assert_eq!(actions["dry_run"], false, "{actions}");
    assert_eq!(actions["confirm_within_s"], 30.0);
    let listed = actions["actions"].as_array().unwrap();
    let names: Vec<&str> = (listed.iter())
        .map(|a| a["action"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["restart_service", "reboot", "shutdown"]);
    assert!(
        listed.iter().all(|a| a["unavailable"].is_null()),
        "each can be asked for of the service: {actions}"
    );

    let runs = [
        (
            "reboot",
            r#"\shutdown.exe /r /t 5 /d p:0:0 /c "Tetera: the PC restarts""#,
        ),
        (
            "shutdown",
            r#"\shutdown.exe /s /t 5 /d p:0:0 /c "Tetera: the PC shuts down""#,
        ),
        (
            "restart_service",
            r#"\powershell.exe -NoLogo -NoProfile -NonInteractive -Command "Restart-Service -Name Tetera -Force""#,
        ),
    ];
    for (action, line) in runs {
        let request = ask(&bench, json!({ "action": action })).await;
        assert_eq!(request["action"], action, "{request}");
        assert_eq!(request["dry_run"], false);
        let said = request["commands"][0].as_str().unwrap();
        assert!(said.ends_with(line), "{said}");
        let token = request["token"].clone();
        assert_eq!(
            token.as_str().unwrap().len(),
            32,
            "128 bits, in hex: {token}"
        );
        assert!(
            programs.with(line).is_empty(),
            "{action} doesn't run on its request"
        );
        let outcome = confirm(&bench, &token).await;
        assert_eq!(outcome["action"], action, "{outcome}");
        assert_eq!(outcome["commands"], request["commands"]);
        assert_eq!(programs.with(line).len(), 1, "{action} ran once");
        if action == "restart_service" {
            // Started and left running, as the service's stop ends this process.
            let said = outcome["output"][0].as_str().unwrap_or_default();
            assert!(said.starts_with("started as process 4000"), "{outcome}");
        } else {
            assert_eq!(outcome["output"], json!([""]), "what it printed: {outcome}");
        }
        let again = refusal(&bench, "/power/confirm", json!({ "token": token })).await;
        assert!(
            again.starts_with("not_found: "),
            "a token is given back once: {again}"
        );
        assert_eq!(programs.with(line).len(), 1, "and runs once");
    }
    assert_eq!(programs.started().len(), 1, "{:?}", programs.started());

    let (status, said) = request(
        bench.at,
        "POST",
        &api("/power/request"),
        &json!({ "action": "explode" }).to_string(),
    )
    .await;
    assert_ne!(status, 201, "an action that isn't one: {said}");
    let made_up = json!({ "token": "0123456789abcdef0123456789abcdef" });
    let unknown = refusal(&bench, "/power/confirm", made_up).await;
    assert!(unknown.starts_with("not_found: "), "{unknown}");
    bench.stop().await;
}

#[tokio::test]
async fn a_request_not_confirmed_within_30_s_is_refused() {
    let programs = as_the_service();
    let bench = Bench::with(Given {
        programs: Some(programs.clone()),
        ..Given::default()
    })
    .await;
    let request = ask(&bench, json!({ "action": "reboot" })).await;
    let made: UtcTime = serde_json::from_value(request["expires"].clone()).unwrap();
    assert_eq!(
        made,
        bench
            .fakes
            .clock
            .utc()
            .saturating_add(Duration::from_secs(30)),
        "it expires 30 s after it was made"
    );
    bench.fakes.clock.advance(Duration::from_secs(30));
    let stale = refusal(
        &bench,
        "/power/confirm",
        json!({ "token": request["token"] }),
    )
    .await;
    assert!(
        stale.starts_with("not_found: ") && stale.contains("expired 30 s after it was made"),
        "{stale}"
    );
    assert!(nothing_acted(&programs), "{:?}", programs.ran());
    bench.stop().await;
}

#[tokio::test]
async fn a_dry_run_says_what_it_would_run_and_runs_nothing_by_request_or_by_the_server() {
    let programs = as_the_service();
    let bench = Bench::with(Given {
        programs: Some(programs.clone()),
        ..Given::default()
    })
    .await;
    for action in ["restart_service", "reboot", "shutdown"] {
        let request = ask(&bench, json!({ "action": action, "dry_run": true })).await;
        assert_eq!(request["dry_run"], true, "{request}");
        let outcome = confirm(&bench, &request["token"]).await;
        assert_eq!(outcome["dry_run"], true, "{outcome}");
        assert_eq!(
            outcome["commands"], request["commands"],
            "it says what it would have run"
        );
        assert_eq!(outcome["output"], json!([]), "and ran nothing");
    }
    assert!(nothing_acted(&programs), "{:?}", programs.ran());
    bench.stop().await;

    // A server whose `[power] dry_run` makes every request one.
    let programs = as_the_service();
    let bench = Bench::with(Given {
        programs: Some(programs.clone()),
        power: Some(PowerSettings {
            dry_run: true,
            ..PowerSettings::default()
        }),
        ..Given::default()
    })
    .await;
    assert_eq!(bench.get("/power/actions").await["dry_run"], true);
    for action in ["restart_service", "shutdown"] {
        let request = ask(&bench, json!({ "action": action })).await;
        assert_eq!(request["dry_run"], true, "the server's dry run: {request}");
        assert_eq!(confirm(&bench, &request["token"]).await["dry_run"], true);
    }
    assert!(nothing_acted(&programs), "{:?}", programs.ran());
    bench.stop().await;
}

#[tokio::test]
async fn in_a_console_restarting_the_service_is_unavailable_and_says_why() {
    // The healthy host's `sc` says the service isn't installed: this server is a console's.
    let bench = Bench::start().await;
    let actions = bench.get("/power/actions").await;
    let restart = &actions["actions"][0];
    assert_eq!(restart["action"], "restart_service", "{actions}");
    let why = restart["unavailable"]
        .as_str()
        .expect("why it is unavailable");
    assert_eq!(
        why,
        "the server runs in a console, not as the service `Tetera`, which isn't installed: \
         restart it where it runs"
    );
    assert!(actions["actions"][1]["unavailable"].is_null(), "{actions}");
    let asks = [
        json!({ "action": "restart_service" }),
        json!({ "action": "restart_service", "dry_run": true, "force": true }),
    ];
    for input in asks {
        let refused = refusal(&bench, "/power/request", input).await;
        assert_eq!(
            refused,
            format!("invalid_argument: restart_service is unavailable: {why}")
        );
    }
    let reboot = ask(&bench, json!({ "action": "reboot", "dry_run": true })).await;
    assert_eq!(
        reboot["dry_run"], true,
        "the PC's actions are a console's too"
    );
    assert!(nothing_acted(&bench.programs));
    bench.stop().await;
}

#[tokio::test]
async fn a_hardware_job_refuses_a_power_action_naming_it_unless_it_is_forced() {
    let programs = as_the_service();
    let bench = Bench::with(Given {
        programs: Some(programs.clone()),
        ..Given::default()
    })
    .await;
    let job = |title: &str, lock: LockUse| {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let spec = JobSpec::new("test.scan", title, "test", lock);
        let work = Box::new(move |_: &JobContext| {
            let _ = wait.recv();
            Ok(JobResult::default())
        });
        (bench.jobs.submit(spec, work).unwrap(), go)
    };
    // A job that doesn't take the instrument refuses nothing.
    let (_, quiet) = job("Counting the cells", LockUse::OptOut);
    let before = ask(&bench, json!({ "action": "shutdown" })).await;

    // A hardware job, queued or running, refuses a request, and a confirmation made after
    // it started, which takes its token all the same.
    let (scan, go) = job("Scanning the slide", LockUse::Exclusive);
    let named = format!("job {}", scan.id);
    let refused = refusal(
        &bench,
        "/power/confirm",
        json!({ "token": before["token"] }),
    )
    .await;
    assert!(
        refused
            .starts_with("busy: shutdown is refused while a hardware job is queued or running: "),
        "{refused}"
    );
    assert!(
        refused.contains("Scanning the slide") && refused.contains(&named),
        "it names the job: {refused}"
    );
    assert!(!refused.contains("Counting the cells"), "{refused}");
    let taken = refusal(
        &bench,
        "/power/confirm",
        json!({ "token": before["token"] }),
    )
    .await;
    assert!(taken.starts_with("not_found: "), "{taken}");
    for input in [
        json!({ "action": "reboot" }),
        json!({ "action": "reboot", "dry_run": true }),
    ] {
        let refused = refusal(&bench, "/power/request", input).await;
        assert!(refused.starts_with("busy: reboot is refused"), "{refused}");
        assert!(refused.contains(&named), "{refused}");
    }
    assert!(nothing_acted(&programs), "{:?}", programs.ran());

    // Forced, it runs, the job running or not.
    let forced = ask(&bench, json!({ "action": "reboot", "force": true })).await;
    confirm(&bench, &forced["token"]).await;
    assert_eq!(programs.with("shutdown.exe /r").len(), 1, "forced, it ran");
    assert!(
        programs.with("shutdown.exe /s").is_empty(),
        "refused, it didn't"
    );
    go.send(()).unwrap();
    quiet.send(()).unwrap();
    bench.stop().await;
}

/// The host's check `name`, as `status` says it.
#[track_caller]
fn check<'a>(status: &'a Value, name: &str) -> &'a Value {
    let host = status["host"].as_array().expect("the host's checks");
    host.iter().find(|h| h["check"] == name).expect(name)
}

/// The names of the host's checks `status` says, in order.
fn checks(status: &Value) -> Vec<&str> {
    (status["host"].as_array().into_iter().flatten())
        .filter_map(|h| h["check"].as_str())
        .collect()
}

/// Sets a reading of the fake's.
type Reading = fn(&FakePrograms);

#[tokio::test]
async fn each_of_the_hosts_thresholds_crossed_by_a_reading_changes_the_level() {
    let bench = Bench::start().await;
    let mut changed = Sse::open(bench.at, "/status/changed").await;
    let status = (bench.status_until(&mut changed, |s| checks(s).len() == 3)).await;
    assert_eq!(checks(&status), ["disk", "memory", "gpu"], "{status}");
    assert_eq!(status["level"], "healthy");
    let disk = check(&status, "disk");
    assert_eq!(
        disk["reading"],
        r"C:\ProgramData\Tetera: 300.0 GiB free of 500.0 GiB"
    );
    assert_eq!(
        disk["reasons"],
        json!([]),
        "a healthy check says no reasons"
    );
    assert_eq!(
        check(&status, "gpu")["reading"],
        "NVIDIA GeForce RTX 3070 Ti Laptop GPU: 45 °C, 1024 of 8192 MiB in use"
    );
    assert!(
        status.get("extensions").is_none(),
        "a host without the packages says nothing of them: {status}"
    );
    assert!(status.get("host_unread").is_none(), "{status}");
    // Each check's level, and since when, as last said.
    let mut was: Vec<(String, Value, Value)> = (status["host"].as_array().unwrap().iter())
        .map(|h| {
            (
                h["check"].as_str().unwrap().to_owned(),
                h["level"].clone(),
                h["since"].clone(),
            )
        })
        .collect();

    // Each threshold, crossed one way and back, by what the host's programs say next; and a
    // reason that changes as its level doesn't, which is said too.
    let steps: [(&str, Reading, &str, &str); 12] = [
        (
            "disk",
            |f| f.disk(8 << 30, 500 << 30),
            "degraded",
            "8.0 GiB free of 500.0 GiB, low",
        ),
        (
            "disk",
            |f| f.disk(6 << 30, 500 << 30),
            "degraded",
            "6.0 GiB free of 500.0 GiB, low",
        ),
        (
            "disk",
            |f| f.disk(512 << 20, 500 << 30),
            "fault",
            ", nearly full",
        ),
        ("disk", |f| f.disk(300 << 30, 500 << 30), "healthy", ""),
        (
            "memory",
            |f| f.memory(1 << 30, 16 << 30, 20 << 30, 40 << 30),
            "degraded",
            "memory low: 1.0 GiB of 16.0 GiB free",
        ),
        (
            "memory",
            |f| f.memory(256 << 20, 16 << 30, 20 << 30, 40 << 30),
            "fault",
            "memory nearly gone: 0.2 GiB of 16.0 GiB free",
        ),
        (
            "memory",
            |f| f.memory(8 << 30, 16 << 30, 2 << 30, 40 << 30),
            "degraded",
            "committed memory near its limit: 2.0 GiB of the 40.0 GiB commit limit left",
        ),
        (
            "memory",
            |f| f.memory(8 << 30, 16 << 30, 20 << 30, 40 << 30),
            "healthy",
            "",
        ),
        (
            "gpu",
            |f| f.gpu(86.0, 1_024.0, 8_192.0),
            "degraded",
            "86 °C, warm",
        ),
        (
            "gpu",
            |f| f.gpu(96.0, 1_024.0, 8_192.0),
            "fault",
            "96 °C, hot",
        ),
        (
            "gpu",
            |f| f.gpu(45.0, 8_000.0, 8_192.0),
            "degraded",
            "memory nearly full: 8000 of 8192 MiB in use",
        ),
        ("gpu", |f| f.gpu(45.0, 1_024.0, 8_192.0), "healthy", ""),
    ];
    for (name, set, level, why) in steps {
        set(&bench.programs);
        bench.fakes.clock.advance(EVERY);
        let said = |s: &Value| {
            let reasons = check(s, name)["reasons"].to_string();
            check(s, name)["level"] == level && (why.is_empty() || reasons.contains(why))
        };
        let status = (changed.until(|s| checks(s).len() == 3 && said(s))).await;
        assert_eq!(
            status["level"], level,
            "the instrument's level is its worst: {status}"
        );
        let said = check(&status, name);
        let reasons: Vec<&str> = (said["reasons"].as_array().unwrap().iter())
            .map(|r| r.as_str().unwrap())
            .collect();
        match why {
            "" => assert!(reasons.is_empty(), "{said}"),
            why => assert!(reasons[0].contains(why), "{name}, {level}: {said}"),
        }
        let (_, last, since) = was.iter_mut().find(|(n, _, _)| n == name).unwrap();
        if *last != level {
            let changed_at = serde_json::to_value(bench.fakes.clock.utc()).unwrap();
            (*last, *since) = (json!(level), changed_at);
        }
        assert_eq!(said["since"], *since, "since its level changed: {said}");
    }
    bench.stop().await;
}

#[tokio::test]
async fn without_cuda_the_gpu_isnt_read() {
    let bench = Bench::with(Given {
        backend: Some(Backend::new("cpu", "no CUDA device")),
        ..Given::default()
    })
    .await;
    let mut changed = Sse::open(bench.at, "/status/changed").await;
    let status = (bench.status_until(&mut changed, |s| !checks(s).is_empty())).await;
    assert_eq!(checks(&status), ["disk", "memory"], "{status}");
    assert!(
        bench.programs.with("nvidia-smi").is_empty(),
        "{:?}",
        bench.programs.ran()
    );
    bench.stop().await;
}

#[tokio::test]
async fn a_package_refused_or_failed_at_the_start_makes_the_extensions_degraded_saying_why() {
    let scratch = Scratch::new();
    let root = scratch.path().join("extensions");
    let package = |id: &str, manifest: Option<&str>| {
        let version = root.join(id).join("1.2.3");
        std::fs::create_dir_all(&version).unwrap();
        let state = json!({ "version": "1.2.3", "sha256": "0".repeat(64), "enabled": true, "remove": false });
        std::fs::write(root.join(id).join("state.json"), state.to_string()).unwrap();
        if let Some(manifest) = manifest {
            std::fs::write(version.join("manifest.toml"), manifest).unwrap();
        }
    };
    let sound = format!(
        "[extension]\nid = \"org.example.invert\"\nname = \"Invert\"\npublisher = \"Example\"\n\
         version = \"1.2.3\"\nlicense = \"MIT\"\ndescription = \"Inverts an image's samples.\"\n\
         extension_api = \"={}\"\n\n[extension.provides]\nnodes = [\"example.invert\"]\n\n\
         [rust]\nlibrary = \"lib/invert.dll\"\n",
        tetera_ext_api::version::version()
    );
    package("org.example.invert", Some(&sound));
    let library = root.join(r"org.example.invert\1.2.3\lib");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::write(library.join("invert.dll"), b"a library, by its name").unwrap();
    package("org.example.broken", Some("this isn't TOML ["));
    package("org.example.gone", None);
    let packages = Arc::new(Extensions::open(&root).unwrap());
    let loading: Vec<&str> = (packages.plan().loading()).map(|p| p.id.as_str()).collect();
    assert_eq!(loading, ["org.example.invert"], "{:?}", packages.plan());

    let bench = Bench::with(Given {
        packages: Some(packages),
        ..Given::default()
    })
    .await;
    let status = bench.get("/status/status").await;
    let extensions = &status["extensions"];
    assert_eq!(extensions["level"], "degraded", "{status}");
    assert_eq!(extensions["loaded"], 1);
    let reasons: Vec<&str> = (extensions["reasons"].as_array().unwrap().iter())
        .map(|r| r.as_str().unwrap())
        .collect();
    assert_eq!(reasons.len(), 2, "{reasons:?}");
    assert!(
        reasons[0].starts_with(
            "`org.example.broken` 1.2.3 was refused by its manifest guard: the manifest isn't TOML"
        ),
        "{}",
        reasons[0]
    );
    assert!(
        reasons[1].starts_with("`org.example.gone` 1.2.3 failed to load: its files are missing: "),
        "{}",
        reasons[1]
    );
    assert_eq!(status["level"], "degraded");
    assert_eq!(bench.get("/status/level").await, "degraded");
    bench.stop().await;

    // A start whose packages all loaded is healthy, and says how many.
    std::fs::remove_dir_all(root.join("org.example.broken")).unwrap();
    std::fs::remove_dir_all(root.join("org.example.gone")).unwrap();
    let packages = Arc::new(Extensions::open(&root).unwrap());
    let bench = Bench::with(Given {
        packages: Some(packages),
        ..Given::default()
    })
    .await;
    let status = bench.get("/status/status").await;
    assert_eq!(
        status["extensions"],
        json!({ "level": "healthy", "reasons": [], "loaded": 1 }),
        "{status}"
    );
    bench.stop().await;
}
