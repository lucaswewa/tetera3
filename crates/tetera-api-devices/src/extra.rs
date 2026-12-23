//! The properties a device's Thing has only at run time (ADR-0021): its provider's settings,
//! and a camera's vendor features, each a property named as it is, so that the panels that
//! bind them, its `settings_ui` and the camera's `manual_camera_settings`, draw them.
//!
//! - **A provider's setting** is read and written through the settings kept for its
//!   provider, `device.<kind>`, which the server reads as it makes the device: a write is
//!   checked as the provider's settings check it, and one refused is a 422. The device takes
//!   it when the server next starts.
//! - **A vendor feature** is read from the camera and written to it, taking the instrument
//!   lock: a value the camera refuses is a 422, and one it can't take while it streams, a
//!   409.
//!
//! Each is typed by its schema's `type`, with the limits teta-wot can say, its default, its
//! unit, its title and its description, and is read only where its schema says so. One named
//! as an affordance the Thing has already, its own or one before it, or as teta-wot can't
//! serve, is left out, and the log says why: an element bound to it is drawn broken.
//!
//! **How a Thing gets them.** teta-wot asks a Thing's type for its definition, with no
//! instance to ask, as the server is built. So each device's Thing is added from a
//! configuration, by [`ThingSet::thing_from_config`]: a token, under which the Thing and the
//! properties it is to have wait here until the server's builder makes it. The
//! configuration's reading takes them out, and `from_config` gives the properties to the
//! type's `definition`, which teta-wot calls next, in the same thread. This is how
//! `tetera-api-core` gives each workflow's Thing its settings, ported. A configuration whose
//! Thing doesn't wait is refused, and so is the server, as teta-wot's `InvalidConfig`.
//!
//! **A set dropped unbuilt.** `thing_from_config` takes its kwargs as they are, so there is
//! no ticket, as the workflows' Things have, to take a Thing back out when its set is
//! dropped before a server is built of it. Such a Thing waits until the process ends, which
//! costs its memory, and keeps the device it holds from being closed until then. The server
//! builds the set it makes.

use crate::device::{Provider, locked};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use teta_wot::prelude::{FromConfig, FunctionalProperty, PropertyError, Thing, ThingDefinition};
use teta_wot::{Constraints, PropValue, affordance_name_problem};
use tetera_api_core::{ThingSet, error, names, units};
use tetera_core::Error;
use tetera_ext_api::ui::Panel;
use tetera_hal::Feature;

/// Where a property known only at run time is read and written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// The settings kept for the device's provider.
    Setting,
    /// The camera's vendor features.
    Feature,
}

/// What a device's Thing does with its properties known only at run time.
pub(crate) trait Extended: Thing {
    /// The value of the property `name`, from `source`.
    fn read_extra(&self, source: Source, name: &str) -> Result<Value, PropertyError>;

    /// Sets the property `name` to `value`, through `source`.
    fn write_extra(&self, source: Source, name: &str, value: Value) -> Result<(), PropertyError>;
}

/// The provider's setting `name`, from `source`, for a Thing whose only properties known at
/// run time are its provider's settings: a 422 for any other, as for a name it doesn't have.
pub(crate) fn provider<'a>(
    provider: Option<&'a Provider>,
    source: Source,
    name: &str,
) -> Result<&'a Provider, PropertyError> {
    match (provider, source) {
        (Some(provider), Source::Setting) => Ok(provider),
        _ => Err(error::property(
            Error::not_found(format!("the device has no setting `{name}`")),
            None,
        )),
    }
}

/// The names in `lists`: a Thing's own affordances, which its properties known only at run
/// time can't be named as.
pub(crate) fn taken(lists: &[&[&str]]) -> Vec<String> {
    (lists.iter().copied().flatten())
        .map(|&name| name.to_owned())
        .collect()
}

/// The type a property is served as, from its schema's `type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Type {
    Number,
    Integer,
    Boolean,
    String,
    /// Anything else, as JSON: an array, an object, or a type the schema doesn't say.
    Json,
}

impl Type {
    fn of(schema: &Value) -> Self {
        match schema.get("type").and_then(Value::as_str) {
            Some("number") => Self::Number,
            Some("integer") => Self::Integer,
            Some("boolean") => Self::Boolean,
            Some("string") => Self::String,
            _ => Self::Json,
        }
    }
}

/// The limits of a property of type `of` whose schema is `schema`, as teta-wot's
/// [`Constraints`] can say them: bounds of numbers, a multiple of integers, and the lengths
/// of strings. Its source's own check holds the rest, such as a choice's.
fn constraints(of: Type, schema: &Value) -> Constraints {
    let mut limits = Constraints::new();
    let number = |key: &str| schema.get(key).and_then(Value::as_f64);
    let integer = |key: &str| schema.get(key).and_then(Value::as_i64);
    let length = |key: &str| schema.get(key).and_then(Value::as_u64);
    match of {
        Type::Number => {
            limits.ge = number("minimum").map(Into::into);
            limits.le = number("maximum").map(Into::into);
            limits.gt = number("exclusiveMinimum").map(Into::into);
            limits.lt = number("exclusiveMaximum").map(Into::into);
        }
        Type::Integer => {
            limits.ge = integer("minimum").map(Into::into);
            limits.le = integer("maximum").map(Into::into);
            limits.gt = integer("exclusiveMinimum").map(Into::into);
            limits.lt = integer("exclusiveMaximum").map(Into::into);
            limits.multiple_of = integer("multipleOf").filter(|m| *m > 0).map(Into::into);
        }
        Type::String => {
            limits.min_length = length("minLength");
            limits.max_length = length("maxLength");
        }
        Type::Boolean | Type::Json => {}
    }
    limits
}

/// A property known only at run time, as its Thing's definition is to give it.
#[derive(Debug, Clone)]
pub(crate) struct Extra {
    name: String,
    source: Source,
    of: Type,
    limits: Constraints,
    default: Option<Value>,
    unit: Option<String>,
    title: Option<String>,
    description: String,
    read_only: bool,
}

impl Extra {
    /// The property `name`, from `source`, whose schema is `schema` and default `default`:
    /// its unit its schema's, or else the first `panel` shows it in; its description its
    /// schema's, then `said`.
    fn new(
        name: &str,
        source: Source,
        schema: &Value,
        default: Option<Value>,
        panel: &Panel,
        said: &str,
    ) -> Self {
        let text = |key: &str| schema.get(key).and_then(Value::as_str).map(str::to_owned);
        // A setting with no default reads as null until it is set: any JSON, then.
        let of = match (source, &default) {
            (Source::Setting, None) => Type::Json,
            _ => Type::of(schema),
        };
        let description = match text("description") {
            Some(own) => format!("{own}\n\n{said}"),
            None => said.to_owned(),
        };
        Self {
            name: name.to_owned(),
            source,
            of,
            limits: constraints(of, schema),
            default,
            unit: units::of_setting(name, schema, panel),
            title: text("title"),
            description,
            read_only: schema.get("readOnly").and_then(Value::as_bool) == Some(true),
        }
    }

    /// Its name.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    fn add_to<T: Extended>(self, definition: ThingDefinition<T>) -> ThingDefinition<T> {
        match self.of {
            Type::Number => self.typed::<T, f64>(definition),
            Type::Integer => self.typed::<T, i64>(definition),
            Type::Boolean => self.typed::<T, bool>(definition),
            Type::String => self.typed::<T, String>(definition),
            Type::Json => self.typed::<T, Value>(definition),
        }
    }

    fn typed<T: Extended, V: PropValue>(
        self,
        definition: ThingDefinition<T>,
    ) -> ThingDefinition<T> {
        let (source, read, write) = (self.source, self.name.clone(), self.name.clone());
        let mut property = FunctionalProperty::<T, V>::blocking_getter(move |t: &T| {
            let value = t.read_extra(source, &read)?;
            serde_json::from_value(value).map_err(|e| {
                let e = Error::internal(format!("`{read}` doesn't read as its schema says: {e}"));
                error::property(e, None)
            })
        });
        if !self.read_only {
            property = property.blocking_setter(move |t: &T, value: V| {
                let value = serde_json::to_value(value).map_err(|e| {
                    error::property(Error::internal(format!("`{write}` won't write: {e}")), None)
                })?;
                t.write_extra(source, &write, value)
            });
        }
        property = property.constraints(self.limits);
        if let Some(default) = (self.default).and_then(|d| serde_json::from_value::<V>(d).ok()) {
            property = property.default_value(default);
        }
        if let Some(unit) = self.unit {
            property = property.unit(unit);
        }
        if let Some(title) = self.title {
            property = property.title(title);
        }
        definition.property(self.name, property.description(self.description))
    }
}

/// Why a property named `name` can't be served beside the affordances named in `taken`, if
/// it can't: it isn't an affordance's name, it is a path teta-wot serves for the Thing as a
/// whole, or it is taken.
fn problem(name: &str, taken: &[String]) -> Option<String> {
    if let Some(problem) = affordance_name_problem(name) {
        return Some(problem);
    }
    if names::THING_PATHS.contains(&name) {
        return Some(format!(
            "teta-wot serves `/{{thing}}/{name}` for the Thing as a whole"
        ));
    }
    if taken.iter().any(|t| t == name) {
        return Some(format!(
            "the Thing has an affordance named `{name}` already"
        ));
    }
    None
}

/// The settings of `provider` as properties of the Thing `thing`, in its schema's order,
/// then any that only its defaults name: but those [`problem`] refuses beside `taken`, each
/// logged. Each one served is then taken.
pub(crate) fn settings(
    thing: &str,
    provider: Option<&Provider>,
    taken: &mut Vec<String>,
) -> Vec<Extra> {
    let Some(provider) = provider else {
        return Vec::new();
    };
    let schema = provider.schema();
    let properties = schema.schema.get("properties").and_then(Value::as_object);
    let mut order: Vec<&str> = (properties.into_iter().flatten())
        .map(|(name, _)| name.as_str())
        .collect();
    for name in schema.defaults.keys() {
        if !order.contains(&name.as_str()) {
            order.push(name);
        }
    }
    let said = format!(
        "A setting of the device's provider, `{}`, kept for it: the device takes it when the \
         server next starts.",
        provider.kind
    );
    let mut extras = Vec::new();
    for name in order {
        if let Some(problem) = problem(name, taken) {
            tracing::error!(
                thing,
                "`{thing}` doesn't serve its provider `{}`'s setting `{name}`: {problem}",
                provider.kind
            );
            continue;
        }
        let own = properties.and_then(|p| p.get(name)).unwrap_or(&Value::Null);
        let default = schema.defaults.get(name).cloned();
        let extra = Extra::new(name, Source::Setting, own, default, &provider.panel, &said);
        taken.push(name.to_owned());
        extras.push(extra);
    }
    extras
}

/// The camera's vendor `features` as properties of the Thing `thing`, in their order: but
/// those [`problem`] refuses beside `taken`, each logged. Each one served is then taken.
pub(crate) fn features(thing: &str, features: &[Feature], taken: &mut Vec<String>) -> Vec<Extra> {
    let said = "A vendor feature of the camera, as it names it. Setting it takes the \
                instrument lock.";
    let mut extras = Vec::new();
    for feature in features {
        let name = feature.name.as_str();
        if let Some(problem) = problem(name, taken) {
            tracing::error!(
                thing,
                "`{thing}` doesn't serve the camera's vendor feature `{name}`: {problem}"
            );
            continue;
        }
        let schema = feature.schema();
        let extra = Extra::new(
            name,
            Source::Feature,
            &schema,
            None,
            &Panel::default(),
            said,
        );
        taken.push(name.to_owned());
        extras.push(extra);
    }
    extras
}

/// A device's Thing, with the properties its definition is to have.
pub(crate) struct Made<T> {
    thing: T,
    extras: Vec<Extra>,
}

impl<T: FromConfig<Config = Claimed<T>>> Made<T> {
    /// `thing`, with `extras`.
    pub(crate) fn new(thing: T, extras: Vec<Extra>) -> Self {
        Self { thing, extras }
    }

    /// `set`, with the Thing as `name`, which waits under a token of its own until the
    /// server's builder makes it.
    pub(crate) fn add_to(self, set: ThingSet, name: &str) -> ThingSet {
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        locked(&WAITING).insert(token, Box::new(self));
        set.thing_from_config::<T>(name, json!({ "token": token }))
    }
}

/// The next token.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// The devices' Things that wait for a server's builder, by token.
static WAITING: Mutex<BTreeMap<u64, Box<dyn Any + Send>>> = Mutex::new(BTreeMap::new());

thread_local! {
    /// The properties of the Thing the server's builder is making in this thread, with its
    /// type: given by its configuration, and taken by its type's `definition`, which
    /// teta-wot calls next.
    static DEFINING: RefCell<Option<(TypeId, Vec<Extra>)>> = const { RefCell::new(None) };
}

/// A device Thing's configuration, read: the Thing, and the properties it is to have, taken
/// from where they waited under the configuration's token.
pub(crate) struct Claimed<T>(Made<T>);

impl<'de, T: 'static> Deserialize<'de> for Claimed<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Token {
            token: u64,
        }
        let Token { token } = Token::deserialize(deserializer)?;
        let waited = (locked(&WAITING).remove(&token))
            .ok_or_else(|| D::Error::custom(format!("no device's Thing waits as {token}")))?;
        let made = waited.downcast::<Made<T>>().map_err(|_| {
            D::Error::custom(format!(
                "the Thing that waited as {token} is another type's"
            ))
        })?;
        Ok(Self(*made))
    }
}

impl<T: 'static> Claimed<T> {
    /// The Thing, its properties given to the definition of its type, which teta-wot asks
    /// for next, in this thread.
    pub(crate) fn thing(self) -> T {
        let Made { thing, extras } = self.0;
        DEFINING.with(|defining| *defining.borrow_mut() = Some((TypeId::of::<T>(), extras)));
        thing
    }
}

/// `definition`, with the properties given to the Thing of type `T` that is being made in
/// this thread, if one is.
pub(crate) fn extended<T: Extended>(definition: ThingDefinition<T>) -> ThingDefinition<T> {
    let given = DEFINING.with(|defining| {
        let mut defining = defining.borrow_mut();
        match &*defining {
            Some((of, _)) if *of == TypeId::of::<T>() => defining.take().map(|(_, extras)| extras),
            _ => None,
        }
    });
    (given.into_iter().flatten()).fold(definition, |definition, extra| extra.add_to(definition))
}

#[cfg(test)]
mod tests {
    use super::*;
    use teta_wot::prelude::ThingServer;
    use tetera_api_core::API_PREFIX;

    /// A Thing, for the tests.
    struct One;

    /// Another, for the tests.
    struct Another;

    impl Thing for One {
        fn definition() -> ThingDefinition<Self> {
            ThingDefinition::new("One")
        }
    }

    impl Thing for Another {
        fn definition() -> ThingDefinition<Self> {
            ThingDefinition::new("Another")
        }
    }

    impl FromConfig for One {
        type Config = Claimed<Self>;

        fn from_config(config: Claimed<Self>) -> Self {
            config.thing()
        }
    }

    impl Extended for One {
        fn read_extra(&self, _: Source, _: &str) -> Result<Value, PropertyError> {
            Ok(Value::Null)
        }

        fn write_extra(&self, _: Source, _: &str, _: Value) -> Result<(), PropertyError> {
            Ok(())
        }
    }

    impl Extended for Another {
        fn read_extra(&self, _: Source, _: &str) -> Result<Value, PropertyError> {
            Ok(Value::Null)
        }

        fn write_extra(&self, _: Source, _: &str, _: Value) -> Result<(), PropertyError> {
            Ok(())
        }
    }

    fn waiting_as<T: Send + 'static>(thing: T) -> u64 {
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        let made = Made {
            thing,
            extras: Vec::new(),
        };
        locked(&WAITING).insert(token, Box::new(made));
        token
    }

    #[test]
    fn a_configuration_whose_thing_isnt_waiting_is_refused_and_the_server_isnt_built() {
        let read = serde_json::from_value::<Claimed<One>>(json!({"token": u64::MAX}));
        let refused = read.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("no device's Thing waits"), "{refused}");
        assert!(serde_json::from_value::<Claimed<One>>(json!({"token": null})).is_err());
        let set = ThingSet::new().thing_from_config::<One>("one", json!({"token": u64::MAX}));
        let built = set
            .add_to(ThingServer::builder().api_prefix(API_PREFIX))
            .build();
        let refused = built.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("no device's Thing waits"), "{refused}");
        assert!(refused.contains("one"), "it names the Thing: {refused}");
    }

    #[test]
    fn a_configuration_claims_only_the_thing_that_waits_under_its_token_as_its_type() {
        let token = waiting_as(One);
        assert!(serde_json::from_value::<Claimed<One>>(json!({ "token": token })).is_ok());
        // Claimed once, it waits no more.
        assert!(serde_json::from_value::<Claimed<One>>(json!({ "token": token })).is_err());
        let token = waiting_as(One);
        assert!(serde_json::from_value::<Claimed<Another>>(json!({ "token": token })).is_err());
        for refused in [
            json!({}),
            json!({"token": "one"}),
            json!({"token": 1, "more": 2}),
        ] {
            assert!(
                serde_json::from_value::<Claimed<One>>(refused.clone()).is_err(),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_things_properties_go_to_its_own_types_definition_alone() {
        let schema = json!({"type": "number"});
        let level = Extra::new(
            "level",
            Source::Setting,
            &schema,
            None,
            &Panel::default(),
            "",
        );
        DEFINING.with(|defining| *defining.borrow_mut() = Some((TypeId::of::<One>(), vec![level])));
        let _ = extended(ThingDefinition::<Another>::new("Another"));
        assert!(
            DEFINING.with(|defining| defining.borrow().is_some()),
            "another type took them"
        );
        let _ = extended(ThingDefinition::<One>::new("One"));
        assert!(DEFINING.with(|defining| defining.borrow().is_none()));
    }

    #[test]
    fn a_name_is_refused_where_teta_wot_cant_serve_it_or_the_thing_has_it() {
        let taken = vec!["position".to_owned()];
        for refused in ["position", "properties", "actions", "events", "a b", ""] {
            assert!(problem(refused, &taken).is_some(), "{refused}");
        }
        for served in ["x_min_um", "TestPattern", "camera-2"] {
            assert_eq!(problem(served, &taken), None, "{served}");
        }
    }

    #[test]
    fn a_propertys_type_and_limits_are_read_from_its_schema() {
        let panel = Panel::default();
        let schema = json!({"type": "integer", "minimum": 0, "maximum": 255, "multipleOf": 5});
        let level = Extra::new("level", Source::Feature, &schema, None, &panel, "");
        assert_eq!(level.of, Type::Integer);
        assert_eq!(level.limits.ge, Some(0.into()));
        assert_eq!(level.limits.multiple_of, Some(5.into()));
        let schema = json!({"type": "number", "unit": "°C", "readOnly": true, "title": "T"});
        let warmth = Extra::new("warmth", Source::Feature, &schema, None, &panel, "Said.");
        assert_eq!(
            (warmth.of, warmth.unit.as_deref(), warmth.read_only),
            (Type::Number, Some("°C"), true)
        );
        assert_eq!(
            (warmth.title.as_deref(), warmth.description.as_str()),
            (Some("T"), "Said.")
        );
        // A setting with no default may read as null: any JSON.
        let schema = json!({"type": "string", "description": "Its own."});
        let named = Extra::new("named", Source::Setting, &schema, None, &panel, "Said.");
        assert_eq!(named.of, Type::Json);
        assert_eq!(named.description, "Its own.\n\nSaid.");
    }
}
