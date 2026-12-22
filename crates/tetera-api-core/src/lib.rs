//! The API's core (ADR-0015): the [`Host`] every API crate is given, and the [`ThingSet`]
//! each gives back, which the server serves through teta-wot.
//!
//! Each API crate has one entry point, `pub fn things(host: &Host) -> ThingSet`: the Things
//! it serves for the instrument the host holds, and any routes it serves beside them. The
//! server calls every crate's once, at start, and refuses a Thing's name that two crates
//! give. It serves them all under [`API_PREFIX`].
//!
//! P1.00 made this skeleton: the [`Host`], the [`ThingSet`], and this crate's own
//! [`things`], which serves nothing yet. P1.09 fills it: the conventions and errors
//! (ADR-0021), and a Thing for each registered workflow, with the panels.

pub mod host;
pub mod thing_set;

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

/// The Things this crate serves for `host`: once P1.09 fills it, one for each workflow its
/// registrar holds, with its settings, its panel and `run`. None yet.
pub fn things(host: &Host) -> ThingSet {
    let _ = host;
    ThingSet::new()
}
