//! The [`ThingSet`]: the Things an API crate serves, by name, and the routes it serves
//! beside them, as its `things` gives them to the server (ADR-0015).
//!
//! A set holds each Thing as it will be added to teta-wot's server, so that Things of
//! different types travel together; the server adds every crate's set to one
//! [`ThingServerBuilder`], once it has checked that no two crates give the same name. The
//! Things and the routes are served under [`API_PREFIX`].

use crate::API_PREFIX;
use serde_json::Value;
use std::fmt;
use std::sync::Arc;
use teta_wot::http::axum::Router;
use teta_wot::server::ThingServerBuilder;
use teta_wot::{FromConfig, Thing};

/// Adds one Thing to a server's builder.
pub(crate) type Add = Box<dyn FnOnce(ThingServerBuilder) -> ThingServerBuilder + Send>;

/// The Things an API crate serves, by name, in the order it gives them, and the routes it
/// serves beside them.
///
/// ```
/// use tetera_api_core::{API_PREFIX, ThingSet};
///
/// let set = ThingSet::new();
/// assert!(set.is_empty());
/// let builder = teta_wot::server::ThingServer::builder().api_prefix(API_PREFIX);
/// let server = set.add_to(builder).build().unwrap();
/// assert_eq!(server.runtime().things().count(), 0);
/// ```
#[must_use]
#[derive(Default)]
pub struct ThingSet {
    things: Vec<(String, Add)>,
    routes: Option<Router>,
}

impl ThingSet {
    /// A set with no Things and no routes.
    pub fn new() -> Self {
        Self::default()
    }

    /// The same, with `thing` as `name`.
    pub fn thing<T: Thing>(mut self, name: impl Into<String>, thing: T) -> Self {
        let name = name.into();
        let named = name.clone();
        let add: Add = Box::new(move |builder| builder.thing(named, thing));
        self.things.push((name, add));
        self
    }

    /// The same, with `thing` as `name`, shared with whoever else holds it.
    pub fn thing_arc<T: Thing>(mut self, name: impl Into<String>, thing: Arc<T>) -> Self {
        let name = name.into();
        let named = name.clone();
        let add: Add = Box::new(move |builder| builder.thing_arc(named, thing));
        self.things.push((name, add));
        self
    }

    /// The same, with a Thing as `name` that the server's builder makes from `kwargs`, as
    /// teta-wot's [`thing_from_config`](ThingServerBuilder::thing_from_config) does: they are
    /// read into `T::Config` as the server is built, and refused then if they don't read.
    ///
    /// A Thing whose properties are known only at run time is added so, as a workflow's is
    /// ([`workflow`](crate::workflow)): teta-wot asks a Thing's type for its definition with
    /// no instance to ask, so the configuration carries what the type's `definition` needs,
    /// through `from_config`, which teta-wot calls just before it, in the same thread.
    pub fn thing_from_config<T: FromConfig>(self, name: impl Into<String>, kwargs: Value) -> Self {
        let name = name.into();
        let named = name.clone();
        let add: Add = Box::new(move |builder| builder.thing_from_config::<T>(named, kwargs));
        self.add(name, add)
    }

    /// The same, with a Thing as `name` that `add` adds to the server's builder: one made
    /// as the server is built, as a workflow's Thing is.
    pub(crate) fn add(mut self, name: impl Into<String>, add: Add) -> Self {
        self.things.push((name.into(), add));
        self
    }

    /// The same, with `routes` merged into its routes, which are served under
    /// [`API_PREFIX`]: a crate writes `/captures/{id}/zip`, and the server serves
    /// `/api/v1/captures/{id}/zip`. A handler sees its path without the prefix, as axum's
    /// `nest` gives it; its `OriginalUri` has the whole.
    ///
    /// teta-wot serves them in front of the Things' (its [`merge`](ThingServerBuilder::merge)),
    /// so they have no fallback; two that answer the same path and method can't be merged, so
    /// each crate's routes keep to paths of their own.
    pub fn routes(mut self, routes: Router) -> Self {
        self.routes = Some(match self.routes.take() {
            Some(kept) => kept.merge(routes),
            None => routes,
        });
        self
    }

    /// The Things' names, in the order they were given.
    pub fn names(&self) -> Vec<&str> {
        self.things.iter().map(|(name, _)| name.as_str()).collect()
    }

    /// How many Things it has.
    pub fn len(&self) -> usize {
        self.things.len()
    }

    /// Whether it has no Things and no routes.
    pub fn is_empty(&self) -> bool {
        self.things.is_empty() && self.routes.is_none()
    }

    /// Whether it has routes beside its Things.
    pub fn has_routes(&self) -> bool {
        self.routes.is_some()
    }

    /// `builder`, with its Things, in order, and its routes under [`API_PREFIX`]: beside
    /// the Things when the builder takes `.api_prefix(API_PREFIX)`, as the server's does.
    pub fn add_to(self, mut builder: ThingServerBuilder) -> ThingServerBuilder {
        for (_, add) in self.things {
            builder = add(builder);
        }
        match self.routes {
            Some(routes) => builder.merge(Router::new().nest(API_PREFIX, routes)),
            None => builder,
        }
    }
}

impl fmt::Debug for ThingSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThingSet")
            .field("things", &self.names())
            .field("routes", &self.has_routes())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use teta_wot::Prop;
    use teta_wot::http::axum::routing::get;
    use teta_wot::server::{HttpOptions, ThingServer};

    /// A Thing with one property, for the tests.
    #[derive(teta_wot::Thing)]
    struct Probe {
        /// How bright it is.
        #[property(default = 1)]
        level: Prop<i64>,
    }

    /// What a configured probe starts at, for the tests.
    #[derive(serde::Deserialize)]
    struct ProbeConfig {
        level: i64,
    }

    /// A Thing made from its configuration, for the tests.
    #[derive(teta_wot::Thing)]
    #[thing(config = ProbeConfig)]
    struct Configured {
        /// How bright it is.
        #[property(default = config.level)]
        level: Prop<i64>,
    }

    fn served(set: ThingSet) -> Vec<String> {
        let builder = ThingServer::builder().api_prefix(API_PREFIX);
        let server = set.add_to(builder).build().unwrap();
        let mut names: Vec<_> = (server.runtime().things())
            .map(|thing| thing.name().to_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_set_adds_its_things_by_their_names() {
        let shared = Arc::new(Probe::default());
        let set = ThingSet::new()
            .thing("probe", Probe::default())
            .thing_arc("shared_probe", shared.clone());
        assert_eq!(set.names(), ["probe", "shared_probe"]);
        assert_eq!(set.len(), 2);
        assert!(!set.has_routes());
        assert_eq!(served(set), ["probe", "shared_probe"]);
        assert_eq!(shared.level.get(), 1);
    }

    #[test]
    fn a_thing_is_made_from_its_configuration_as_the_server_is_built() {
        let set = ThingSet::new()
            .thing("probe", Probe::default())
            .thing_from_config::<Configured>("configured", json!({ "level": 7 }));
        assert_eq!(set.names(), ["probe", "configured"]);
        assert_eq!(set.len(), 2);
        let builder = ThingServer::builder().api_prefix(API_PREFIX);
        let server = set.add_to(builder).build().unwrap();
        let made = server.runtime().thing("configured").unwrap();
        assert_eq!(made.instance::<Configured>().unwrap().level.get(), 7);
        assert!(made.property("level").is_some());
    }

    #[test]
    fn a_configuration_that_doesnt_read_is_refused_when_the_server_is_built() {
        for kwargs in [json!({ "level": "bright" }), json!({}), json!([7])] {
            let set = ThingSet::new().thing_from_config::<Configured>("configured", kwargs.clone());
            let builder = ThingServer::builder().api_prefix(API_PREFIX);
            let built = set.add_to(builder).build();
            let refused = built.err().map(|e| e.to_string()).unwrap_or_default();
            assert!(refused.contains("configured"), "{kwargs}: {refused:?}");
        }
    }

    #[test]
    fn routes_alone_make_a_set_that_isnt_empty() {
        let set = ThingSet::new()
            .routes(Router::new().route("/a", get(|| async { "a" })))
            .routes(Router::new().route("/b", get(|| async { "b" })));
        assert!(!set.is_empty());
        assert_eq!(set.len(), 0);
        assert!(set.has_routes());
        assert_eq!(format!("{set:?}"), "ThingSet { things: [], routes: true }");
        assert!(served(set).is_empty());
    }

    #[test]
    fn its_things_and_routes_are_built_under_the_prefix() {
        let set = ThingSet::new().thing("probe", Probe::default()).routes(
            Router::new()
                .route("/captures/{id}/zip", get(|| async { "zip" }))
                .route("/files/{*path}", get(|| async { "file" })),
        );
        let builder = ThingServer::builder().api_prefix(API_PREFIX);
        let server = set
            .add_to(builder)
            .build()
            .expect("teta-wot takes the prefix");
        let options = HttpOptions {
            api_prefix: API_PREFIX.to_owned(),
            ..HttpOptions::default()
        };
        let document = teta_wot::server::openapi(server.runtime(), &options);
        let paths: Vec<_> = document["paths"].as_object().unwrap().keys().collect();
        assert!(
            paths.contains(&&"/api/v1/probe/level".to_owned()),
            "{paths:?}"
        );
        assert!(
            (paths.iter()).all(|p| p.starts_with("/api/v1/") || *p == "/.well-known/wot"),
            "{paths:?}"
        );
    }

    #[test]
    fn two_things_of_one_name_are_refused_when_the_server_is_built() {
        let set = ThingSet::new()
            .thing("probe", Probe::default())
            .thing("probe", Probe::default());
        let builder = ThingServer::builder().api_prefix(API_PREFIX);
        assert!(set.add_to(builder).build().is_err());
    }
}
