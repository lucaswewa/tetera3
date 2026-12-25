//! The `extensions` Thing, served in process by teta-wot's runtime over the HAL's fakes: who
//! registered what. Moved with its Thing from `tetera-api-system`'s tests at M2's kickoff;
//! the Thing is read through the runtime here, as `tetera-api-core`'s tests read theirs.

use serde_json::{Value, json};
use std::sync::Arc;
use teta_wot::prelude::ThingServer;
use tetera_api_core::{API_PREFIX, Host};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Clock, Result};
use tetera_ext_api::extension::{self, About};
use tetera_ext_api::job::FakeJobService;
use tetera_ext_api::panels::{PanelEntry, PanelPlace};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{Panel, ReadOnly};
use tetera_ext_api::workflow::Instrument;
use tetera_ext_api::workflow::fake::FakeInstrument;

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
}
