//! The API's core (ADR-0015, ADR-0021): the [`Host`] every API crate is given, the
//! [`ThingSet`] each gives back, which the server serves through teta-wot, and what every
//! API crate follows.
//!
//! Each API crate has one entry point, `pub fn things(host: &Host) -> ThingSet`: the Things
//! it serves for the instrument the host holds, and any routes it serves beside them. The
//! server calls every crate's once, at start, and refuses a Thing's name that two crates
//! give. It serves them all under [`API_PREFIX`].
//!
//! What they follow (ADR-0021):
//!
//! - [`names`]: OpenFlexure's Thing and affordance names, the names each crate's Things are
//!   served under, and those the server keeps;
//! - [`units`]: micrometres and milliseconds at the API's edge, said in each schema;
//! - [`error`]: errors as HTTP problem details, for properties, actions and routes;
//! - [`lock`]: the instrument lock, as an action outside a job takes it;
//! - [`panels`]: a Thing's panel, served as its `settings_ui`;
//! - [`forward`]: a thread that passes on what a service tells through a channel.
//!
//! This crate's own Things ([`things`]) are `panels`, the panels extensions add, and one for
//! each workflow registered ([`workflow`]): its settings as properties, its panel as
//! `settings_ui`, and `run`, which runs it as a job.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_api_core::Host;
//! use tetera_ext_api::Registrar;
//! use tetera_ext_api::core::{Clock, ManualClock};
//! use tetera_ext_api::job::FakeJobService;
//! use tetera_ext_api::workflow::fake::FakeInstrument;
//!
//! let bench = FakeInstrument::new();
//! let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
//! let jobs = Arc::new(FakeJobService::new(clock.clone()));
//! let host = Host::builder(Arc::new(Registrar::new()), bench.instrument(), jobs, clock).build();
//! // No workflow is registered: the panels alone.
//! assert_eq!(tetera_api_core::things(&host).names(), ["panels"]);
//! ```

pub mod error;
pub mod forward;
pub mod host;
pub mod lock;
pub mod names;
pub mod panels;
pub mod thing_set;
pub mod units;
pub mod workflow;

pub use host::{Backend, Host, HostBuilder, Services, Slot};
pub use thing_set::ThingSet;

/// Where the API is served, as microscope's was: every Thing, and every route a crate's
/// [`ThingSet`] serves beside them. A Thing named `camera` is at `/api/v1/camera/`, and a
/// crate's route `/captures/{id}/zip` at `/api/v1/captures/{id}/zip`.
///
/// teta-wot's own pages stay at the root, `/openapi.json`, `/docs`, `/redoc` and
/// `/.well-known/wot`, and so does the app the server serves. So nothing a crate serves
/// shares the root with the app, and a change that breaks the API has `/api/v2` to go to.
pub const API_PREFIX: &str = "/api/v1";

/// The Things this crate serves for `host`: [`names::PANELS`], the panels its registrar's
/// extensions add, then a Thing for each workflow it holds, named by its ID, in their IDs'
/// order. A workflow that can't be served is left out, and logged with why
/// ([`workflow`]).
pub fn things(host: &Host) -> ThingSet {
    let entries = (host.registrar().panels().iter())
        .map(|(_, registered)| registered.clone())
        .collect();
    let set = ThingSet::new().thing(names::PANELS, panels::PanelsThing::new(entries));
    workflow::add_all(host, set)
}
