//! The `extensions` Thing, served in process by teta-wot's runtime over the HAL's fakes: who
//! registered what, and what each workflow is for. Moved with its Thing from
//! `tetera-api-system`'s tests at M2's kickoff; the Thing is read through the runtime here,
//! as `tetera-api-core`'s tests read theirs.

use serde_json::{Value, json};
use std::sync::Arc;
use teta_wot::prelude::ThingServer;
use teta_wot::server::{HttpOptions, thing_description};
use tetera_api_core::{API_PREFIX, Host};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Clock, Result};
use tetera_ext_api::extension::{self, About};
use tetera_ext_api::job::{FakeJobService, JobResult};
use tetera_ext_api::panels::{PanelEntry, PanelPlace};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{Panel, ReadOnly, Settings, SettingsSchema, Values};
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_api::workflow::{Category, Context, Instrument, Workflow, WorkflowDescriptor};

/// The Things `tetera-api-ext` serves, on a host whose one extension, `tetera.test`,
/// registers a panel.
fn server() -> ThingServer {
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
    serve(registrar)
}

/// The Things `tetera-api-ext` serves, on a host whose registries are `registrar`'s.
fn serve(registrar: Registrar) -> ThingServer {
    let fakes = FakeInstrument::new();
    let clock: Arc<dyn Clock> = Arc::new(fakes.clock.clone());
    let jobs = Arc::new(FakeJobService::new(clock.clone()));
    let workflows = Arc::new(registrar.workflows().clone());
    let instrument = Instrument::new(
        fakes.store.clone(),
        fakes.settings.clone(),
        workflows,
        fakes.log.clone(),
    )
    .with_devices(fakes.devices());
    let host = Host::builder(Arc::new(registrar), instrument, jobs, clock).build();
    let set = tetera_api_ext::things(&host);
    assert_eq!(set.names(), ["extensions"]);
    let builder = ThingServer::builder().api_prefix(API_PREFIX);
    set.add_to(builder).build().unwrap()
}

/// The `extensions` Thing's property `name`, as it reads.
async fn read(server: &ThingServer, name: &str) -> Value {
    let thing = server.runtime().thing("extensions").unwrap();
    thing.property(name).unwrap().read().await.unwrap()
}

#[tokio::test]
async fn the_extensions_say_who_registered_what() {
    let server = server();
    let extensions = read(&server, "extensions").await;
    assert_eq!(extensions[0]["id"], "tetera.test");
    assert_eq!(extensions[0]["version"], "1.0.0");
    assert_eq!(
        read(&server, "registered").await,
        json!([{"what": "panel", "id": "test.host", "version": null, "by": "tetera.test"}])
    );
    assert_eq!(read(&server, "workflows").await, json!([]));
}

/// A workflow that does nothing, as its descriptor says it is.
struct Idle {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

/// The workflow `id`, named `name`, doing nothing but what `blurb` says, for `category`.
fn idle(id: &str, name: &str, blurb: &str, category: Category) -> Arc<dyn Workflow> {
    let schema = SettingsSchema::new(1, json!({"type": "object"}), json!({})).unwrap();
    let descriptor = WorkflowDescriptor::new(id, name, category, schema.clone()).blurb(blurb);
    let settings = Settings::new(schema);
    Arc::new(Idle {
        descriptor,
        settings,
    })
}

impl Workflow for Idle {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn run(&self, _: &Context, _: Values) -> Result<JobResult> {
        Ok(JobResult::summary("Done"))
    }
}

/// Installs the extension `id` into `registrar`, registering `workflows`.
fn install(registrar: &mut Registrar, id: &str, workflows: Vec<Arc<dyn Workflow>>) {
    let about = About::new(id, id, Version::new(0, 1, 0));
    let register = move |r: &mut Registrar| -> Result<()> {
        for workflow in &workflows {
            r.workflow(workflow.clone())?;
        }
        Ok(())
    };
    registrar
        .install(&extension::from_fn(about, register))
        .unwrap();
}

#[tokio::test]
async fn the_workflows_say_what_each_is_for_and_who_registered_it() {
    let mut registrar = Registrar::new();
    let scans = vec![
        idle("stitch", "Stitch", "Stitches a scan.", Category::Process),
        idle(
            "snake_workflow",
            "Snake scan",
            "Scans a grid.",
            Category::Scan,
        ),
    ];
    install(&mut registrar, "tetera.scans", scans);
    let spiral = idle("spiral_scan", "Spiral scan", "Spirals out.", Category::Scan);
    install(&mut registrar, "org.example.spiral", vec![spiral]);
    let server = serve(registrar);

    // In the order of their IDs, whoever registered them, each with its category.
    let workflows = read(&server, "workflows").await;
    assert_eq!(
        workflows,
        json!([
            {
                "id": "snake_workflow",
                "name": "Snake scan",
                "blurb": "Scans a grid.",
                "category": "scan",
                "by": "tetera.scans",
            },
            {
                "id": "spiral_scan",
                "name": "Spiral scan",
                "blurb": "Spirals out.",
                "category": "scan",
                "by": "org.example.spiral",
            },
            {
                "id": "stitch",
                "name": "Stitch",
                "blurb": "Stitches a scan.",
                "category": "process",
                "by": "tetera.scans",
            },
        ])
    );
    // The same workflows as `registered` names, each by the same extension.
    let registered = read(&server, "registered").await;
    let named = |value: &Value, workflow: bool| -> Vec<(String, String)> {
        (value.as_array().unwrap().iter())
            .filter(|item| !workflow || item["what"] == "workflow")
            .map(|item| (item["id"].to_string(), item["by"].to_string()))
            .collect()
    };
    assert_eq!(named(&workflows, false), named(&registered, true));
    // Read only, its category one of the extension API's, as the app's generated types read it.
    let options = HttpOptions {
        api_prefix: API_PREFIX.to_owned(),
        ..HttpOptions::default()
    };
    let base = "http://localhost:5000/";
    let td = thing_description(server.runtime(), "extensions", base, &options).unwrap();
    let property = &td["properties"]["workflows"];
    assert_eq!(property["readOnly"], true, "{property}");
    let described = property.to_string();
    for name in ["capture", "scan", "calibration", "focus", "process"] {
        assert!(
            described.contains(&format!("\"{name}\"")),
            "{name} in {described}"
        );
    }
}
