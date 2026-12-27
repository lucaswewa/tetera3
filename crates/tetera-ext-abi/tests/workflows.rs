//! The workflows fixture's library, loaded as the server loads it (P2.12): its workflow,
//! served as a Thing beside the server's own, runs from it as a job on an instrument of
//! fakes, moving the stage, snapping and writing its dataset, and is cancelled by its
//! invocation, keeping what it wrote; without the `instrument` permission it is refused the
//! instrument; its settings are checked by their schema and its own check; its panel and
//! card type are registered; and the SDK's log reaches the server's.
//!
//! The libraries are built by the gates before the tests: see `libraries.rs`. A panel, a
//! workflow or a card type that breaks the host's rules is refused as the library describes
//! itself: the crate's own tests craft such descriptions (`src/tests/workflows.rs`).
//!
//! Ported from Tetera's `tetera-ext/src/tests/workflows.rs`.

mod common;

use common::{about, library};
use serde_json::{Value, json};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::time::Duration;
use teta_wot::prelude::{Runtime, ThingServer};
use teta_wot::server::HttpOptions;
use tetera_api_core::{API_PREFIX, Host};
use tetera_core::{Clock, ErrorKind, Um};
use tetera_ext_abi::{Library, load};
use tetera_ext_api::data::{DatasetState, Query};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::{FakeJobService, JobEvent, JobQuery, JobService, JobState};
use tetera_ext_api::ui::Values;
use tetera_ext_api::workflow::Instrument;
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_api::{Permission, Provides, Registrar};

/// The workflows fixture's extension.
const WORKFLOWS: &str = "org.example.workflows";

/// How long a test waits for what it expects, in real time, before it fails: a safety net,
/// never a measure.
const NET: Duration = Duration::from_secs(10);

/// What its manifest would provide.
fn provides() -> Provides {
    let mut provides = Provides::default();
    provides.workflows = vec!["dwell".into(), "walk".into()];
    provides.panels = vec!["workflows.walk".into()];
    provides.card_types = vec!["workflows.walks".into()];
    provides
}

/// The fixture's library, loaded, lent `permissions`.
fn workflows(permissions: &[Permission]) -> Library {
    let mut library = load(about(WORKFLOWS), &library("ext-fixture-workflows")).unwrap();
    library.permit(permissions);
    library
}

/// A registrar with the fixture's library, lent `permissions`, checked against its
/// manifest first, as the server installs it.
fn installed(permissions: &[Permission]) -> Registrar {
    let library = workflows(permissions);
    library.check(&provides()).unwrap();
    let mut registrar = Registrar::new();
    registrar.install(&library).unwrap();
    registrar
}

/// An instrument of fakes, with the fixture's workflows, its library lent `permissions`.
fn bench(permissions: &[Permission]) -> FakeInstrument {
    let bench = FakeInstrument::new();
    let registrar = installed(permissions);
    for (_, registered) in registrar.workflows().iter() {
        bench.add(registered.item.clone());
    }
    bench
}

/// `json`, as settings.
fn values(json: Value) -> Values {
    serde_json::from_value(json).unwrap()
}

/// The server's log, as far as the libraries write into it: each message with the
/// extension that wrote it, as the host's `log` gives them.
static LOGGED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// The server's log, kept from now on by the test's process's subscriber, [`Logged`].
fn server_log() -> &'static Mutex<Vec<(String, String)>> {
    static SET: Once = Once::new();
    SET.call_once(|| {
        tracing::subscriber::set_global_default(Logged).expect("the test's subscriber");
    });
    &LOGGED
}

/// A subscriber that keeps each event's message in [`LOGGED`] with its `extension` field,
/// if it has one.
struct Logged;

/// An event's message and extension, as it is visited.
#[derive(Default)]
struct Fields {
    message: String,
    extension: Option<String>,
}

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "extension" {
            self.extension = Some(value.to_owned());
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => self.message = format!("{value:?}"),
            "extension" => self.extension = Some(format!("{value:?}")),
            _ => {}
        }
    }
}

impl tracing::Subscriber for Logged {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        if let Some(extension) = fields.extension {
            let mut logged = LOGGED.lock().unwrap_or_else(PoisonError::into_inner);
            logged.push((extension, fields.message));
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

/// A server of the fixture's library, lent the instrument: its host and its Things, on an
/// instrument of fakes.
struct Served {
    bench: FakeInstrument,
    jobs: Arc<FakeJobService>,
    host: Host,
    server: ThingServer,
}

impl Served {
    fn new() -> Self {
        let registrar = installed(&[Permission::Instrument]);
        let bench = FakeInstrument::new();
        let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
        let jobs = Arc::new(FakeJobService::new(clock.clone()));
        let instrument = Instrument::new(
            bench.store.clone(),
            bench.settings.clone(),
            Arc::new(registrar.workflows().clone()),
            bench.log.clone(),
        )
        .with_devices(bench.devices())
        .with_frames(bench.frames.clone());
        let given: Arc<dyn JobService> = jobs.clone();
        let host = Host::builder(Arc::new(registrar), instrument, given, clock).build();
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

    fn runtime(&self) -> &Runtime {
        self.server.runtime()
    }

    /// The Thing `thing`'s description.
    fn td(&self, thing: &str) -> Value {
        let base = "http://localhost:5000/";
        let options = HttpOptions {
            api_prefix: API_PREFIX.to_owned(),
            ..HttpOptions::default()
        };
        teta_wot::server::thing_description(self.runtime(), thing, base, &options).unwrap()
    }

    /// Lets the camera's next snap expose, once it waits on the clock: a panic if it
    /// doesn't in [`NET`], in real time.
    fn expose(&self) {
        let exposing = self.bench.clock.wait_for_waiters(1, NET);
        assert!(
            exposing,
            "the snap exposes: {:?}",
            self.jobs.list(&JobQuery::all())
        );
        self.bench
            .clock
            .advance(self.bench.camera.config().exposure);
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

#[test]
fn the_fixtures_library_registers_its_workflows_panel_and_card_type_as_its_manifest_says() {
    let registrar = installed(&[Permission::Instrument]);
    let ids: Vec<&str> = registrar.workflows().iter().map(|(id, _)| id).collect();
    assert_eq!(ids, ["dwell", "walk"]);
    let walk = registrar.workflows().get("walk").unwrap();
    assert_eq!(walk.by, WORKFLOWS);
    let descriptor = walk.item.descriptor();
    assert_eq!(descriptor.name, "Walk");
    let panel = serde_json::to_string(&descriptor.panel).unwrap();
    assert!(
        panel.contains("\"dx\"") && panel.contains("µm"),
        "its panel: {panel}"
    );

    let panel = registrar.panels().get("workflows.walk").unwrap();
    assert_eq!(
        (panel.by.as_str(), panel.item.thing.as_str()),
        (WORKFLOWS, "walk")
    );
    let card = registrar.card_types().get("workflows.walks").unwrap();
    assert_eq!(card.item.workflow.as_deref(), Some("walk"));

    // What its manifest doesn't provide is refused, as a library's nodes are.
    let mut fewer = provides();
    fewer.workflows = vec!["walk".into()];
    let refused = workflows(&[]).check(&fewer).unwrap_err();
    assert!(
        refused.message().ends_with(
            "it registers workflows [\"dwell\", \"walk\"], and its manifest provides [\"walk\"]"
        ),
        "{refused}"
    );
}

#[test]
fn the_fixtures_settings_are_checked_by_their_schema_then_by_its_own_check() {
    let registrar = installed(&[Permission::Instrument]);
    let walk = registrar.workflows().get("walk").unwrap().item.clone();
    let defaults = walk.settings().schema().defaults.clone();
    walk.check(&defaults).unwrap();
    // The host checks the schema, as the library's own settings do: no more than 100 steps.
    let mut many = defaults.clone();
    many.extend(values(json!({ "steps": 200 })));
    let refused = walk.settings().check(&many).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidArgument, "{refused}");
    assert!(refused.message().contains("steps"), "{refused}");
    // Then the library's check, across the boundary: a walk takes a step.
    let mut none = defaults;
    none.extend(values(json!({ "steps": 0 })));
    walk.settings().check(&none).unwrap();
    let refused = walk.check(&none).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidArgument);
    assert_eq!(refused.message(), "steps: a walk takes one");
}

#[test]
fn without_the_permission_the_fixtures_walk_is_refused_the_instrument() {
    let bench = bench(&[]);
    let ended = bench.run(bench.request("walk")).unwrap();
    assert_eq!(ended.state, JobState::Failed);
    let error = ended.error.unwrap();
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert_eq!(
        error.message,
        "the instrument isn't lent: the manifest doesn't name the `instrument` permission"
    );
    assert_eq!(
        bench.stage.reading().unwrap().position.x,
        Um(0.0),
        "it never moved"
    );
    assert_eq!(bench.clock.waiting(), 0, "nothing snapped");
}

#[test]
fn the_sdks_log_reaches_the_servers_log_during_the_servers_calls() {
    let logged = server_log();
    let bench = bench(&[Permission::Instrument]);
    let job = bench.submit(bench.request("walk")).unwrap();
    for _ in 0..2 {
        let exposing = bench.clock.wait_for_waiters(1, NET);
        assert!(exposing, "the snap exposes: {:?}", bench.jobs.get(job.id));
        bench.clock.advance(bench.camera.config().exposure);
    }
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    let logged = logged
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let walked = (WORKFLOWS.to_owned(), format!("{WORKFLOWS} walks 2 steps"));
    assert!(logged.contains(&walked), "{logged:?}");
    // The job's log is the run's context's, as a server's own workflow's.
    assert_eq!(bench.log.messages(), ["walked 2 steps"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fixtures_walk_runs_from_its_thing_moving_snapping_and_writing_its_dataset() {
    let served = Served::new();
    assert_eq!(
        tetera_api_core::things(&served.host).names(),
        ["panels", "dwell", "walk"]
    );
    // Its settings, as its schema says them, with the unit its panel gives.
    let td = served.td("walk");
    assert_eq!(td["title"], "Walk");
    let dx = &td["properties"]["dx"];
    assert_eq!(dx["unit"], "µm", "{dx}");
    assert_eq!(td["properties"]["steps"]["maximum"], 100, "{td}");

    served.runtime().start().await.unwrap();
    let run = served
        .runtime()
        .thing("walk")
        .unwrap()
        .action("run")
        .unwrap();
    let invocation = run.invoke(json!({})).unwrap();
    for _ in 0..2 {
        served.expose();
    }
    let status = tokio::time::timeout(NET, invocation.wait()).await.unwrap();
    assert_eq!(status.as_str(), "completed", "{:?}", invocation.error());
    let job = invocation.output().unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["spec"]["kind"], "walk");
    assert_eq!(job["result"]["summary"], "Walked 2 steps");

    // The stage moved, and the dataset is the job's, in the host's store, whole.
    assert_eq!(served.bench.stage.reading().unwrap().position.x, Um(20.0));
    let page = served.host.store().list(&Query::default()).unwrap();
    assert_eq!(page.datasets.len(), 1, "{page:?}");
    let dataset = &page.datasets[0];
    assert_eq!(job["result"]["datasets"], json!([dataset.id]), "{job}");
    assert_eq!(
        (dataset.name.as_str(), dataset.state),
        ("Walk", DatasetState::Complete)
    );
    let reader = served.host.store().read(dataset.id).unwrap();
    assert_eq!(reader.spec().workflow.as_deref(), Some("walk"));
    let frames = reader.frames(0, 10).unwrap();
    let xs: Vec<Um> = (frames.iter())
        .map(|entry| entry.record.stage.unwrap().x)
        .collect();
    assert_eq!(xs, [Um(10.0), Um(20.0)]);
    served.runtime().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fixtures_walk_is_cancelled_by_its_invocation_and_keeps_what_it_wrote() {
    let served = Served::new();
    served.runtime().start().await.unwrap();
    let run = served
        .runtime()
        .thing("walk")
        .unwrap()
        .action("run")
        .unwrap();
    let told = served.jobs.subscribe();
    let invocation = run.invoke(json!({ "settings": { "steps": 3 } })).unwrap();
    // Its first frame, and then the second snap waits on the clock, which moves only when
    // it is told: as the invocation is cancelled.
    served.expose();
    told_of(told, |event| {
        matches!(event, JobEvent::Progress { progress, .. } if progress.message == "step 1 of 3")
    })
    .await;
    let waiting = served.bench.clock.wait_for_waiters(1, NET);
    assert!(waiting, "the second snap waits");
    assert_eq!(invocation.status().as_str(), "running");
    let invocations = served.runtime().invocations();
    invocations.cancel(invocation.id()).unwrap();
    let status = tokio::time::timeout(NET, invocation.wait()).await.unwrap();
    assert_eq!(status.as_str(), "cancelled", "{:?}", invocation.error());

    // The job was cancelled by the invocation, and says so.
    let jobs = served.jobs.list(&JobQuery::all()).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].state, JobState::Cancelled, "{:?}", jobs[0]);
    let by = format!("{:?}", jobs[0].cancel);
    assert!(by.contains(&invocation.id().to_string()), "{by}");
    let error = jobs[0].error.clone().unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled, "{error:?}");

    // What it wrote is kept, as the host's: its first frame, the dataset incomplete.
    let page = served.host.store().list(&Query::default()).unwrap();
    assert_eq!(page.datasets.len(), 1, "{page:?}");
    let dataset = &page.datasets[0];
    assert_eq!(dataset.state, DatasetState::Incomplete, "{dataset:?}");
    let reader = served.host.store().read(dataset.id).unwrap();
    assert_eq!(reader.frames(0, 10).unwrap().len(), 1);
    assert_eq!(served.bench.stage.reading().unwrap().position.x, Um(20.0));
    served.runtime().stop().await;
}
