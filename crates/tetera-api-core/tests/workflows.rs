//! A workflow registered in a host, served as a Thing: its settings, its panel and `run`,
//! in its Thing Description and in the OpenAPI document; `run` as a job, followed, cancelled
//! and refused; and the workflows that can't be served, left out (P1.09's done-when).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use teta_wot::prelude::{PropertyError, Runtime, ThingServer};
use teta_wot::server::HttpOptions;
use tetera_api_core::{API_PREFIX, Host};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Cancel, Clock, Error, Result};
use tetera_ext_api::extension::{self, About};
use tetera_ext_api::job::{
    CancelReason, FakeJobService, InstrumentLock, Job, JobEvent, JobId, JobQuery, JobResult,
    JobService, JobSpec, JobState, Progress, Work,
};
use tetera_ext_api::panels::{PanelEntry, PanelPlace};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{
    Binding, Button, Element, Group, Integer, Number, Panel, ReadOnly, Settings, SettingsSchema,
    TextField, Toggle,
};
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_api::workflow::{
    Category, Context, Instrument, Workflow, WorkflowDescriptor, parse,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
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

/// `path` in the API, under its prefix: `/toy_scan/run` is `/api/v1/toy_scan/run`.
fn api(path: &str) -> String {
    format!("{API_PREFIX}{path}")
}

/// The toy's settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct ToySettings {
    /// How long each frame is exposed.
    #[schemars(range(min = 0.1, max = 1000.0), extend("unit" = "ms"))]
    exposure: f64,
    /// How many frames it takes.
    #[schemars(range(min = 1, max = 100))]
    frames: u32,
    /// Whether it focuses first.
    autofocus: bool,
    /// What its datasets are called.
    #[schemars(length(min = 1, max = 64))]
    name: String,
    /// How it moves between frames: a setting whose schema is no plain type, served as any
    /// JSON, which the settings' own check checks.
    mode: Mode,
}

/// How the toy moves between frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Mode {
    /// Straight there.
    Fast,
    /// In small steps.
    Fine,
}

impl Default for ToySettings {
    fn default() -> Self {
        Self {
            exposure: 20.0,
            frames: 3,
            autofocus: true,
            name: "toy".into(),
            mode: Mode::Fast,
        }
    }
}

/// How a run of the toy goes: as it is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    /// It says how far it is, and ends well.
    Succeed,
    /// It waits on the clock, until it is cancelled.
    Wait,
    /// It fails, as something holds the instrument.
    Busy,
}

/// A toy workflow, to serve.
struct Toy {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    plan: Mutex<Plan>,
    /// The settings each run ran with.
    ran: Mutex<Vec<ToySettings>>,
}

impl Toy {
    fn new(id: &str) -> Arc<Self> {
        let settings = Settings::typed::<ToySettings>(1).unwrap();
        let panel = Panel::new(vec![
            Number::new("exposure", "Exposure").into(),
            Integer::new("frames", "Frames").into(),
            Element::from(Group::section(
                "More",
                vec![
                    Toggle::new("autofocus", "Focus first").into(),
                    TextField::new("name", "Name").into(),
                    // Served by the devices' crate: not in this test's server.
                    ReadOnly::new(Binding::of("stage", "position"), "Where").into(),
                    Button::new("run", "Run").into(),
                ],
            )),
        ]);
        let descriptor =
            WorkflowDescriptor::new(id, "Toy scan", Category::Scan, settings.schema().clone())
                .blurb("Takes a few frames, as a scan would.")
                .panel(panel);
        Arc::new(Self {
            descriptor,
            settings,
            plan: Mutex::new(Plan::Succeed),
            ran: Mutex::default(),
        })
    }

    fn plan(&self, plan: Plan) {
        *self.plan.lock().unwrap() = plan;
    }

    fn ran(&self) -> Vec<ToySettings> {
        self.ran.lock().unwrap().clone()
    }
}

impl Workflow for Toy {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &tetera_ext_api::ui::Values) -> Result<()> {
        let toy: ToySettings = parse(settings.clone())?;
        if toy.frames > 50 {
            return Err(Error::invalid_argument(
                "frames: it is more than the toy keeps, 50",
            ));
        }
        Ok(())
    }

    fn run(&self, ctx: &Context, settings: tetera_ext_api::ui::Values) -> Result<JobResult> {
        let toy: ToySettings = parse(settings)?;
        self.ran.lock().unwrap().push(toy.clone());
        match *self.plan.lock().unwrap() {
            Plan::Succeed => {}
            Plan::Wait => {
                ctx.progress(Progress::new("waiting").in_phase("scanning"));
                ctx.sleep(Duration::from_secs(3_600))?;
            }
            Plan::Busy => return Err(Error::busy("`stage.jog` holds the stage")),
        }
        for frame in 1..=toy.frames {
            let done = f64::from(frame) / f64::from(toy.frames);
            ctx.progress(Progress::new(format!("frame {frame}")).with_fraction(done));
        }
        Ok(JobResult::summary(format!("{} frames", toy.frames)))
    }
}

/// A bench: the fakes, the registrar with what `register` registers, the host, and its
/// server, built.
struct Bench {
    bench: FakeInstrument,
    jobs: Arc<FakeJobService>,
    host: Host,
    server: ThingServer,
}

impl Bench {
    fn with(register: impl Fn(&mut Registrar) -> Result<()> + Send + Sync) -> Self {
        Self::serving(register, |jobs| -> Arc<dyn JobService> { jobs })
    }

    /// The same, with the host given the job service `given` makes of the fake.
    fn serving(
        register: impl Fn(&mut Registrar) -> Result<()> + Send + Sync,
        given: impl FnOnce(Arc<FakeJobService>) -> Arc<dyn JobService>,
    ) -> Self {
        // Invocations' logs, as the server keeps them; nothing on the console.
        let layer = teta_wot::logging::invocation_log_layer(false);
        let _ = tracing_subscriber::registry().with(layer).try_init();
        let mut registrar = Registrar::new();
        let about = About::new("tetera.test", "Test", Version::new(1, 0, 0));
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        let bench = FakeInstrument::new();
        let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
        let jobs = Arc::new(FakeJobService::new(clock.clone()));
        let workflows = Arc::new(registrar.workflows().clone());
        let instrument = Instrument::new(
            bench.store.clone(),
            bench.settings.clone(),
            workflows,
            bench.log.clone(),
        )
        .with_devices(bench.devices());
        let host =
            Host::builder(Arc::new(registrar), instrument, given(jobs.clone()), clock).build();
        let set = tetera_api_core::things(&host);
        let builder = ThingServer::builder().api_prefix(API_PREFIX);
        let server = set.add_to(builder).build().unwrap();
        Self {
            bench,
            jobs,
            host,
            server,
        }
    }

    fn toy(toy: &Arc<Toy>) -> Self {
        let toy = toy.clone();
        Self::with(move |r| r.workflow(toy.clone()))
    }

    fn runtime(&self) -> &Runtime {
        self.server.runtime()
    }

    fn td(&self, thing: &str) -> Value {
        let base = "http://localhost:5000/";
        teta_wot::server::thing_description(self.runtime(), thing, base, &options()).unwrap()
    }

    async fn read(&self, property: &str) -> Value {
        let thing = self.runtime().thing("toy_scan").unwrap();
        thing.property(property).unwrap().read().await.unwrap()
    }
}

/// Waits, off the async threads, for the first of the events `told` tells that `ok` is
/// true of: a panic if none is told in [`NET`], in real time.
async fn told_of(told: Receiver<JobEvent>, ok: impl Fn(&JobEvent) -> bool + Send + 'static) {
    let waited = tokio::task::spawn_blocking(move || {
        loop {
            match told.recv_timeout(NET) {
                Ok(event) if ok(&event) => return Ok(()),
                Ok(_) => {}
                Err(e) => return Err(e),
            }
        }
    });
    waited.await.unwrap().expect("the job service told of it");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_is_a_thing_with_its_settings_its_panel_and_run_in_the_openapi_document_too() {
    let toy = Toy::new("toy_scan");
    let bench = Bench::toy(&toy);
    assert_eq!(
        tetera_api_core::things(&bench.host).names(),
        ["panels", "toy_scan"]
    );
    let td = bench.td("toy_scan");
    assert_eq!(td["title"], "Toy scan");
    assert_eq!(td["description"], "Takes a few frames, as a scan would.");
    let properties = td["properties"].as_object().unwrap();
    let names: Vec<&str> = properties.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "autofocus",
            "exposure",
            "frames",
            "mode",
            "name",
            "settings_ui"
        ]
    );
    let exposure = &properties["exposure"];
    assert_eq!(exposure["type"], "number", "{exposure}");
    assert_eq!(exposure["unit"], "ms", "{exposure}");
    assert_eq!(exposure["minimum"], 0.1, "{exposure}");
    assert_eq!(exposure["maximum"], 1000.0, "{exposure}");
    assert_eq!(exposure["description"], "How long each frame is exposed.");
    let frames = &properties["frames"];
    assert_eq!(frames["type"], "integer", "{frames}");
    assert_eq!(
        (frames["minimum"].as_i64(), frames["maximum"].as_i64()),
        (Some(1), Some(100))
    );
    let name = &properties["name"];
    assert_eq!(
        (name["minLength"].as_u64(), name["maxLength"].as_u64()),
        (Some(1), Some(64))
    );
    assert_eq!(properties["autofocus"]["type"], "boolean");
    assert_eq!(properties["settings_ui"]["readOnly"], true);
    let actions = td["actions"].as_object().unwrap();
    assert_eq!(actions.keys().collect::<Vec<_>>(), ["run"]);
    let input = &actions["run"]["input"];
    for part in ["project", "settings", "title", "owner"] {
        assert!(input["properties"].get(part).is_some(), "{part}: {input}");
    }
    // Its forms are under the API's prefix.
    assert_eq!(actions["run"]["forms"][0]["href"], api("/toy_scan/run"));
    assert_eq!(exposure["forms"][0]["href"], api("/toy_scan/exposure"));
    // In the OpenAPI document too.
    let openapi = teta_wot::server::openapi(bench.runtime(), &options());
    let paths = openapi["paths"].as_object().unwrap();
    for path in [
        "/toy_scan/run",
        "/toy_scan/settings_ui",
        "/toy_scan/exposure",
        "/toy_scan/frames",
        "/toy_scan/autofocus",
        "/toy_scan/name",
        "/panels/entries",
    ] {
        let path = api(path);
        assert!(
            paths.contains_key(&path),
            "{path} isn't in the OpenAPI document"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn its_panel_is_served_with_what_the_server_lacks_marked_once_it_has_started() {
    let toy = Toy::new("toy_scan");
    let bench = Bench::toy(&toy);
    let panel = serde_json::to_value(&toy.descriptor.panel).unwrap();
    // Before it starts, every Thing is taken to be served.
    assert_eq!(bench.read("settings_ui").await, panel);
    bench.runtime().start().await.unwrap();
    let served = bench.read("settings_ui").await;
    let more = &served["elements"][2]["elements"];
    assert_eq!(more[2]["broken"], true, "the stage isn't served: {more}");
    for (i, element) in more.as_array().unwrap().iter().enumerate() {
        if i != 2 {
            assert!(element.get("broken").is_none(), "{element}");
        }
    }
    assert_eq!(served["elements"][0], panel["elements"][0]);
    bench.runtime().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setting_is_read_and_written_as_the_workflow_keeps_it_and_one_refused_is_a_422() {
    let toy = Toy::new("toy_scan");
    let bench = Bench::toy(&toy);
    let thing = bench.runtime().thing("toy_scan").unwrap();
    assert_eq!(bench.read("exposure").await, json!(20.0));
    let exposure = thing.property("exposure").unwrap();
    exposure.write(json!(35.5)).await.unwrap();
    assert_eq!(bench.read("exposure").await, json!(35.5));
    let owner = toy.descriptor.owner().unwrap();
    let kept = toy.settings.read(&*bench.bench.settings, &owner).unwrap();
    assert_eq!(kept["exposure"], json!(35.5));
    // Out of its schema's bounds: teta-wot refuses it, as invalid, which HTTP answers with a
    // 422 ([`the_api_answers_as_adr_0021_says`]).
    let refused = exposure.write(json!(5000.0)).await.unwrap_err();
    assert!(matches!(refused, PropertyError::Invalid(_)), "{refused}");
    // A value the settings' own check refuses is invalid too.
    let mode = thing.property("mode").unwrap();
    let refused = mode.write(json!("slow")).await.unwrap_err();
    assert!(matches!(refused, PropertyError::Invalid(_)), "{refused}");
    assert!(refused.to_string().contains("slow"), "{refused}");
    assert_eq!(bench.read("mode").await, json!("fast"));
    mode.write(json!("fine")).await.unwrap();
    assert_eq!(bench.read("mode").await, json!("fine"));
    // Reset, it is the default again.
    assert!(exposure.is_resettable());
    exposure.reset().await.unwrap();
    assert_eq!(bench.read("exposure").await, json!(20.0));
}

#[tokio::test(flavor = "multi_thread")]
async fn run_runs_it_as_a_job_with_its_settings_and_ends_with_the_job() {
    let toy = Toy::new("toy_scan");
    let bench = Bench::toy(&toy);
    bench.runtime().start().await.unwrap();
    let thing = bench.runtime().thing("toy_scan").unwrap();
    thing
        .property("frames")
        .unwrap()
        .write(json!(4))
        .await
        .unwrap();
    let run = thing.action("run").unwrap();
    let invocation = run.invoke(json!({})).unwrap();
    let status = tokio::time::timeout(NET, invocation.wait()).await.unwrap();
    assert_eq!(status.as_str(), "completed", "{:?}", invocation.error());
    let job = invocation.output().unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["spec"]["kind"], "toy_scan");
    assert_eq!(job["spec"]["title"], "Toy scan");
    assert_eq!(job["spec"]["owner"], "app");
    assert_eq!(job["spec"]["lock"], "exclusive");
    assert_eq!(job["result"]["summary"], "4 frames");
    assert_eq!(toy.ran().last().unwrap().frames, 4);
    // Its log tells the job's progress.
    let log: Vec<String> = invocation.logs().into_iter().map(|l| l.message).collect();
    assert!(
        log.iter().any(|l| l.contains("is queued as job")),
        "{log:?}"
    );
    assert!(log.iter().any(|l| l == "100%: frame 4"), "{log:?}");
    // Settings for one run, into a project of its own, under a title of its own: those
    // kept stay as they are.
    let given = json!({
        "project": "Slides",
        "settings": {"frames": 2, "name": "once"},
        "title": "Slide 3",
        "owner": "script",
    });
    let invocation = run.invoke(given).unwrap();
    tokio::time::timeout(NET, invocation.wait()).await.unwrap();
    let job = invocation.output().unwrap();
    assert_eq!(
        (job["spec"]["title"].as_str(), job["spec"]["owner"].as_str()),
        (Some("Slide 3"), Some("script"))
    );
    let ran = toy.ran().last().cloned().unwrap();
    assert_eq!((ran.frames, ran.name.as_str()), (2, "once"));
    assert_eq!(bench.read("frames").await, json!(4));
    let projects = bench.host.store().projects().unwrap();
    assert!(projects.iter().any(|p| p.name == "Slides"), "{projects:?}");
    bench.runtime().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_its_invocation_cancels_the_job() {
    let toy = Toy::new("toy_scan");
    toy.plan(Plan::Wait);
    let bench = Bench::toy(&toy);
    bench.runtime().start().await.unwrap();
    let run = bench
        .runtime()
        .thing("toy_scan")
        .unwrap()
        .action("run")
        .unwrap();
    let told = bench.jobs.subscribe();
    let invocation = run.invoke(json!({})).unwrap();
    // Once the job runs, and waits on the clock, which moves only when it is told.
    told_of(told, |event| {
        matches!(event, JobEvent::Progress { progress, .. } if progress.message == "waiting")
    })
    .await;
    assert_eq!(invocation.status().as_str(), "running");
    bench
        .runtime()
        .invocations()
        .cancel(invocation.id())
        .unwrap();
    let status = tokio::time::timeout(NET, invocation.wait()).await.unwrap();
    assert_eq!(status.as_str(), "cancelled", "{:?}", invocation.error());
    let jobs = bench.jobs.list(&JobQuery::all()).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].state, JobState::Cancelled, "{:?}", jobs[0]);
    let by = format!("{:?}", jobs[0].cancel);
    assert!(by.contains(&invocation.id().to_string()), "{by}");
    bench.runtime().stop().await;
}

/// A job service that runs jobs as the fake does, and tells no one of them.
#[derive(Debug)]
struct Deaf(Arc<FakeJobService>);

impl JobService for Deaf {
    fn submit(&self, spec: JobSpec, work: Work) -> Result<Job> {
        self.0.submit(spec, work)
    }

    fn get(&self, id: JobId) -> Result<Job> {
        self.0.get(id)
    }

    fn list(&self, query: &JobQuery) -> Result<Vec<Job>> {
        self.0.list(query)
    }

    fn cancel(&self, id: JobId, reason: CancelReason) -> Result<Job> {
        self.0.cancel(id, reason)
    }

    fn wait(&self, id: JobId, timeout: Duration, cancel: &Cancel) -> Result<Job> {
        self.0.wait(id, timeout, cancel)
    }

    fn subscribe(&self) -> Receiver<JobEvent> {
        std::sync::mpsc::channel().1
    }

    fn lock(&self) -> Arc<dyn InstrumentLock> {
        self.0.lock()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_whose_job_service_tells_nothing_still_ends_as_its_job_ends() {
    let toy = Toy::new("toy_scan");
    let registered = toy.clone();
    let bench = Bench::serving(
        move |r| r.workflow(registered.clone()),
        |jobs| -> Arc<dyn JobService> { Arc::new(Deaf(jobs)) },
    );
    bench.runtime().start().await.unwrap();
    let run = bench
        .runtime()
        .thing("toy_scan")
        .unwrap()
        .action("run")
        .unwrap();
    let invocation = run.invoke(json!({})).unwrap();
    let status = tokio::time::timeout(NET, invocation.wait()).await.unwrap();
    assert_eq!(status.as_str(), "completed", "{:?}", invocation.error());
    assert_eq!(invocation.output().unwrap()["state"], "succeeded");
    let log: Vec<String> = invocation.logs().into_iter().map(|l| l.message).collect();
    assert!(log.iter().any(|l| l.contains("tells no more")), "{log:?}");
    // Cancelled, it cancels its job all the same.
    toy.plan(Plan::Wait);
    let told = bench.jobs.subscribe();
    let invocation = run.invoke(json!({})).unwrap();
    told_of(told, |event| {
        matches!(event, JobEvent::Progress { progress, .. } if progress.message == "waiting")
    })
    .await;
    bench
        .runtime()
        .invocations()
        .cancel(invocation.id())
        .unwrap();
    let status = tokio::time::timeout(NET, invocation.wait()).await.unwrap();
    assert_eq!(status.as_str(), "cancelled", "{:?}", invocation.error());
    let jobs = bench.jobs.list(&JobQuery::all()).unwrap();
    assert_eq!(jobs[0].state, JobState::Cancelled, "{:?}", jobs[0]);
    bench.runtime().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_refused_for_a_run_are_its_error_and_nothing_is_queued() {
    let toy = Toy::new("toy_scan");
    let bench = Bench::toy(&toy);
    bench.runtime().start().await.unwrap();
    let run = bench
        .runtime()
        .thing("toy_scan")
        .unwrap()
        .action("run")
        .unwrap();
    let invocation = run.invoke(json!({"settings": {"frames": 70}})).unwrap();
    let status = tokio::time::timeout(NET, invocation.wait()).await.unwrap();
    assert_eq!(status.as_str(), "error");
    let problem = invocation.error().unwrap();
    let detail = problem.detail.clone().unwrap_or_default();
    assert!(detail.starts_with("invalid_argument: "), "{detail}");
    assert!(detail.contains("more than the toy keeps"), "{detail}");
    assert!(bench.jobs.list(&JobQuery::all()).unwrap().is_empty());
    // An input it doesn't know is refused before it runs.
    assert!(run.invoke(json!({"setting": {}})).is_err());
    assert!(
        run.invoke(Value::Null).is_err(),
        "a missing body is refused"
    );
    bench.runtime().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_fails_as_busy_is_a_409_saying_what_is_busy() {
    let toy = Toy::new("toy_scan");
    toy.plan(Plan::Busy);
    let bench = Bench::toy(&toy);
    bench.runtime().start().await.unwrap();
    let run = bench
        .runtime()
        .thing("toy_scan")
        .unwrap()
        .action("run")
        .unwrap();
    let invocation = run.invoke(json!({})).unwrap();
    tokio::time::timeout(NET, invocation.wait()).await.unwrap();
    let problem = invocation.error().unwrap();
    assert_eq!(problem.status, Some(409), "{problem:?}");
    let detail = problem.detail.unwrap_or_default();
    assert!(detail.contains("`stage.jog` holds the stage"), "{detail}");
    bench.runtime().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_that_cant_be_served_is_left_out_and_the_rest_are_served() {
    // `stage` is the devices' crate's; a setting named `run` is every workflow Thing's
    // action.
    let (kept, theirs) = (Toy::new("toy_scan"), Toy::new("stage"));
    let clashing = Arc::new(Clashing::new());
    let bench = Bench::with(move |r| {
        r.workflow(kept.clone())?;
        r.workflow(theirs.clone())?;
        r.workflow(clashing.clone())
    });
    assert_eq!(
        tetera_api_core::things(&bench.host).names(),
        ["panels", "toy_scan"]
    );
    assert!(bench.runtime().thing("stage").is_none());
    assert!(bench.runtime().thing("clashing").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_panels_extensions_add_are_served_by_id_with_what_the_server_lacks_marked() {
    let bench = Bench::with(|r| {
        let panel = Panel::new(vec![
            ReadOnly::new(Binding::of("stage", "position"), "Where").into(),
            ReadOnly::new(Binding::of("panels", "entries"), "Panels").into(),
        ]);
        r.panel(PanelEntry::new(
            "tetera.test.where",
            "Where",
            PanelPlace::View,
            "stage",
            panel,
        ))
    });
    bench.runtime().start().await.unwrap();
    let panels = bench.runtime().thing("panels").unwrap();
    let entries = panels.property("entries").unwrap().read().await.unwrap();
    let entry = &entries[0];
    assert_eq!(entry["id"], "tetera.test.where");
    assert_eq!(entry["place"], "view");
    assert_eq!(entry["by"], "tetera.test");
    let elements = &entry["panel"]["elements"];
    assert_eq!(elements[0]["broken"], true, "{elements}");
    assert!(elements[1].get("broken").is_none(), "{elements}");
    bench.runtime().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_api_answers_as_adr_0021_says() {
    let toy = Toy::new("toy_scan");
    let Bench {
        bench: _fakes,
        jobs: _jobs,
        host: _host,
        server,
    } = Bench::toy(&toy);
    let runtime = server.runtime().clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(server.serve_with(listener, async {
        let _ = stopped.await;
    }));
    // A setting written; one out of its bounds, or that its settings refuse, a 422.
    let exposure = api("/toy_scan/exposure");
    assert_eq!(request(at, "PUT", &exposure, "35.5").await.0, 201);
    let (status, said) = request(at, "PUT", &exposure, "5000").await;
    assert_eq!(status, 422, "{said}");
    let (status, said) = request(at, "PUT", &api("/toy_scan/mode"), "\"slow\"").await;
    assert_eq!(status, 422, "{said}");
    assert_eq!(request(at, "GET", &exposure, "").await.1, "35.5");
    // Nothing of the API is at the root, which is the app's.
    assert_eq!(request(at, "GET", "/toy_scan/exposure", "").await.0, 404);
    // The panel, with the stage, which this server lacks, marked.
    let (status, said) = request(at, "GET", &api("/toy_scan/settings_ui"), "").await;
    assert_eq!(status, 200, "{said}");
    let panel: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(
        panel["elements"][2]["elements"][2]["broken"], true,
        "{panel}"
    );
    // A run's input it doesn't know is a 422; a run, 201, and it ends with its job.
    let run = api("/toy_scan/run");
    let (status, said) = request(at, "POST", &run, r#"{"setting": {}}"#).await;
    assert_eq!(status, 422, "{said}");
    let (status, said) = request(at, "POST", &run, "{}").await;
    assert_eq!(status, 201, "{said}");
    let record: Value = serde_json::from_str(&said).unwrap();
    let id = record["id"].as_str().unwrap().parse().unwrap();
    let invocation = runtime.invocations().get(id).unwrap();
    tokio::time::timeout(NET, invocation.wait()).await.unwrap();
    // Its invocation is under the API's prefix, as teta-wot's own routes are.
    let path = api(&format!("/action_invocations/{id}"));
    assert_eq!(record["href"], format!("http://{at}{path}"), "{record}");
    let (status, said) = request(at, "GET", &path, "").await;
    assert_eq!(status, 200, "{said}");
    let record: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(record["status"], "completed", "{record}");
    assert_eq!(record["output"]["state"], "succeeded", "{record}");
    stop.send(()).unwrap();
    serving.await.unwrap().unwrap();
}

/// `method` `path` with `body`, as JSON, on a connection of its own to `at`: the status, and
/// the body of the answer.
async fn request(at: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(at).await.unwrap();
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

/// A workflow with a setting named as every workflow Thing's action.
struct Clashing {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl Clashing {
    fn new() -> Self {
        let schema = json!({"type": "object", "properties": {"run": {"type": "boolean"}}});
        let schema = SettingsSchema::new(1, schema, json!({"run": false})).unwrap();
        let settings = Settings::new(schema.clone());
        let descriptor = WorkflowDescriptor::new("clashing", "Clashing", Category::Capture, schema)
            .blurb("Has a setting named as its Thing's action.");
        Self {
            descriptor,
            settings,
        }
    }
}

impl Workflow for Clashing {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn run(&self, _: &Context, _: tetera_ext_api::ui::Values) -> Result<JobResult> {
        Ok(JobResult::default())
    }
}
