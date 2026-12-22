//! Settings: what a device, a workflow, an extension or the app keeps between runs, by its
//! [`OwnerId`]. A [`SettingsSchema`] says what they are, as data a descriptor carries: their
//! version, their JSON Schema and their defaults. [`Settings`] reads and writes them through
//! a [`SettingsStore`], migrating what was written in an older version, one version at a
//! time.
//!
//! ```
//! use serde_json::json;
//! use tetera_ui_api::{MemorySettings, OwnerId, Settings, SettingsSchema, SettingsStore, Stored};
//!
//! // Version 2 renamed `exposure_us` to `exposure_ms`.
//! let schema = SettingsSchema::new(2, json!({"type": "object"}), json!({"exposure_ms": 10.0}))?;
//! let settings = Settings::new(schema).migration(1, |mut values| {
//!     let us = values.remove("exposure_us").and_then(|v| v.as_f64()).unwrap_or(10_000.0);
//!     values.insert("exposure_ms".into(), json!(us / 1000.0));
//!     Ok(values)
//! });
//!
//! let store = MemorySettings::new();
//! let camera = OwnerId::new("camera")?;
//! store.save(&camera, Stored::new(1, json!({"exposure_us": 2500}))?)?;
//! assert_eq!(settings.read(&store, &camera)?["exposure_ms"], 2.5);
//! assert_eq!(store.load(&camera)?.unwrap().version, 2, "written back once migrated");
//! # Ok::<(), tetera_core::Error>(())
//! ```

use crate::store::SettingsStore;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;
#[cfg(doc)]
use tetera_core::ErrorKind;
use tetera_core::{Error, Result, ResultExt, schema};

/// Settings' values, by name.
pub type Values = Map<String, Value>;

/// Whose settings they are: a device (`camera`), a workflow (`smart_scan`), an extension,
/// or a part of the app (`app.display`). A store may keep each owner's in a file of its
/// name, so an owner id is one on Windows too: from 1 to 64 characters, a lower-case ASCII
/// letter, then lower-case ASCII letters, digits, `_`, `-` or `.`, not ending in `.`, and
/// not a device name such as `con` or `com1` before its first `.`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct OwnerId(String);

impl OwnerId {
    /// `id`, if it is one, or [`ErrorKind::InvalidArgument`] saying why not.
    pub fn new(id: &str) -> Result<Self> {
        let mut chars = id.chars();
        let first = chars.next().is_some_and(|c| c.is_ascii_lowercase());
        let rest = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.".contains(c));
        let stem = id.split('.').next().unwrap_or_default();
        let device = matches!(stem, "con" | "prn" | "aux" | "nul")
            || (stem.len() == 4
                && (stem.starts_with("com") || stem.starts_with("lpt"))
                && stem.ends_with(|c: char| c.is_ascii_digit()));
        if first && rest && id.len() <= 64 && !id.ends_with('.') && !device {
            return Ok(Self(id.to_owned()));
        }
        Err(Error::invalid_argument(format!(
            "{id:?} isn't an owner id: a lower-case ASCII letter, then up to 63 lower-case \
             ASCII letters, digits, `_`, `-` or `.`, not ending in `.`, and not a Windows \
             device name"
        )))
    }

    /// It, as a string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for OwnerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0)
    }
}

impl std::str::FromStr for OwnerId {
    type Err = Error;

    fn from_str(id: &str) -> Result<Self> {
        Self::new(id)
    }
}

impl<'de> Deserialize<'de> for OwnerId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Self::new(&id).map_err(serde::de::Error::custom)
    }
}

/// What an owner's settings are: their version, from 1, which rises when what they mean
/// changes; their JSON Schema, of an object; and their defaults, a value for every setting.
/// It is data, so a descriptor carries it, and the app reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct SettingsSchema {
    /// Their version, from 1.
    pub version: u32,
    /// Their JSON Schema, of an object.
    pub schema: Value,
    /// A value for every setting.
    pub defaults: Values,
}

impl SettingsSchema {
    /// Settings at `version`, with `schema` and `defaults`, or [`ErrorKind::InvalidArgument`]
    /// if `version` is 0, `schema` isn't an object or `defaults` isn't one.
    pub fn new(version: u32, schema: Value, defaults: Value) -> Result<Self> {
        if version == 0 {
            return Err(Error::invalid_argument("settings' versions start at 1"));
        }
        if !schema.is_object() {
            return Err(Error::invalid_argument(
                "settings' schema should be an object",
            ));
        }
        let Value::Object(defaults) = defaults else {
            return Err(Error::invalid_argument(
                "settings' defaults should be an object",
            ));
        };
        Ok(Self {
            version,
            schema,
            defaults,
        })
    }

    /// The settings `T` is, at `version`: its schema, and its default's values.
    pub fn of<T: JsonSchema + Serialize + Default>(version: u32) -> Result<Self> {
        let defaults = serde_json::to_value(T::default())
            .map_err(|e| Error::internal(format!("the defaults don't serialise: {e}")))?;
        Self::new(version, schemars::schema_for!(T).to_value(), defaults)
    }

    /// The name of every setting: those of the defaults and of the schema's properties.
    pub fn names(&self) -> Vec<&str> {
        let properties = self.schema.get("properties").and_then(Value::as_object);
        let mut names: Vec<&str> = (self.defaults.keys())
            .chain(properties.into_iter().flat_map(Map::keys))
            .map(String::as_str)
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }
}

/// Settings as a store keeps them: their values, and the version they were written in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Stored {
    /// The version they were written in.
    pub version: u32,
    /// Their values.
    pub values: Values,
}

impl Stored {
    /// `values`, an object, written in `version`: [`ErrorKind::InvalidArgument`] if they
    /// aren't an object.
    pub fn new(version: u32, values: Value) -> Result<Self> {
        match values {
            Value::Object(values) => Ok(Self { version, values }),
            _ => Err(Error::invalid_argument(
                "settings' values should be an object",
            )),
        }
    }
}

type Migration = Box<dyn Fn(Values) -> Result<Values> + Send + Sync>;
type Check = Box<dyn Fn(&Values) -> Result<()> + Send + Sync>;

/// How one kind of owner's settings are read and written: their [`SettingsSchema`], the
/// migration from each older version to the next, and how their values are checked. Every
/// owner of the kind shares it, as two cameras of one model do.
///
/// - **Reading** gives the defaults, overlaid with what is kept for the owner, migrated to
///   this version and written back if it was older. A name the schema doesn't know is left
///   out, as a migration should have removed it.
/// - **Writing** checks the values, overlaid on the defaults, and keeps them at this
///   version. A name the schema doesn't know is refused.
/// - **The check** of [`Settings::typed`] reads the values as its type. Settings given as a
///   JSON Schema alone have their values checked against it by [`tetera_core::schema`],
///   within the subset that `schemars` writes, each problem at its JSON Pointer.
pub struct Settings {
    schema: SettingsSchema,
    migrations: BTreeMap<u32, Migration>,
    check: Option<Check>,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("schema", &self.schema)
            .field("migrations", &self.migrations.keys().collect::<Vec<_>>())
            .field("typed", &self.check.is_some())
            .finish()
    }
}

impl Settings {
    /// Settings as `schema` says, with no migrations yet.
    pub fn new(schema: SettingsSchema) -> Self {
        Self {
            schema,
            migrations: BTreeMap::new(),
            check: None,
        }
    }

    /// The settings `T` is, at `version`: values are checked by reading them as a `T`.
    pub fn typed<T>(version: u32) -> Result<Self>
    where
        T: JsonSchema + Serialize + DeserializeOwned + Default,
    {
        let check: Check = Box::new(|values: &Values| {
            serde_json::from_value::<T>(Value::Object(values.clone()))
                .map(drop)
                .map_err(|e| Error::invalid_argument(e.to_string()))
        });
        Ok(Self {
            check: Some(check),
            ..Self::new(SettingsSchema::of::<T>(version)?)
        })
    }

    /// Migrates values written in version `from` to version `from + 1` with `step`.
    pub fn migration(
        mut self,
        from: u32,
        step: impl Fn(Values) -> Result<Values> + Send + Sync + 'static,
    ) -> Self {
        self.migrations.insert(from, Box::new(step));
        self
    }

    /// What they are.
    pub fn schema(&self) -> &SettingsSchema {
        &self.schema
    }

    /// Whether there is a migration from every older version, and none from this one or a
    /// newer: [`ErrorKind::Internal`] naming each gap if not. An owner's tests, and the
    /// registries, call it.
    pub fn check_migrations(&self) -> Result<()> {
        let version = self.schema.version;
        let gaps: Vec<String> = (1..version)
            .filter(|from| !self.migrations.contains_key(from))
            .map(|from| format!("none from version {from}"))
            .chain(
                (self.migrations.range(version..))
                    .map(|(from, _)| format!("one from version {from}, which isn't older")),
            )
            .collect();
        if gaps.is_empty() {
            return Ok(());
        }
        Err(Error::internal(format!(
            "settings at version {version} have migrations wrong: {}",
            gaps.join(", ")
        )))
    }

    /// Whether their values can be checked: for settings given as a JSON Schema alone, a
    /// schema within the subset [`tetera_core::schema`] checks, and defaults it takes;
    /// [`ErrorKind::Internal`] naming each problem, at its place in the schema or the
    /// defaults, if not. Typed settings can always be, as their type checks them. An
    /// owner's tests, and the registries as it registers, call it, so that such a schema
    /// is refused before any value is written; every check of values calls it first.
    pub fn check_schema(&self) -> Result<()> {
        if self.check.is_some() {
            return Ok(());
        }
        let own = &self.schema.schema;
        let refused = schema::unsupported(own);
        if !refused.is_empty() {
            let why: Vec<String> = refused.into_iter().map(|f| f.message).collect();
            return Err(Error::internal(format!(
                "the settings' schema can't be checked: {}",
                why.join("; ")
            )));
        }
        let defaults = schema::validate(own, &Value::Object(self.schema.defaults.clone()));
        if !defaults.is_empty() {
            return Err(Error::internal(format!(
                "the settings' defaults fail their own schema: {}",
                said(&defaults)
            )));
        }
        Ok(())
    }

    /// `stored` migrated to this version, one version at a time: as it is, if it is this
    /// version. [`ErrorKind::InvalidArgument`] if it was written in version 0 or in a newer
    /// version than this, [`ErrorKind::Internal`] if a migration is missing, and a
    /// migration's own error, with the version it was from, if one fails.
    pub fn upgrade(&self, stored: Stored) -> Result<Stored> {
        let to = self.schema.version;
        let Stored {
            version,
            mut values,
        } = stored;
        if version == 0 || version > to {
            return Err(Error::invalid_argument(format!(
                "settings written in version {version} can't be read as version {to}"
            )));
        }
        for from in version..to {
            let step = self.migrations.get(&from).ok_or_else(|| {
                Error::internal(format!("no migration of settings from version {from}"))
            })?;
            values = step(values).context(format!("migrating settings from version {from}"))?;
        }
        Ok(Stored {
            version: to,
            values,
        })
    }

    /// `owner`'s settings: the defaults, overlaid with what is kept, migrated. What was kept
    /// in an older version is written back migrated, once.
    pub fn read(&self, store: &dyn SettingsStore, owner: &OwnerId) -> Result<Values> {
        let kept = store
            .load(owner)
            .context(format!("reading {owner}'s settings"))?;
        let kept = match kept {
            Some(kept) if kept.version != self.schema.version => {
                let mut upgrade = |kept: Option<Stored>| kept.map(|k| self.upgrade(k)).transpose();
                store.update(owner, &mut upgrade)
            }
            kept => Ok(kept),
        };
        let kept = kept.context(format!("reading {owner}'s settings"))?;
        Ok(self.overlay(kept.map(|k| k.values).unwrap_or_default()))
    }

    /// `owner`'s settings, read as a `T`.
    pub fn read_as<T: DeserializeOwned>(
        &self,
        store: &dyn SettingsStore,
        owner: &OwnerId,
    ) -> Result<T> {
        let values = self.read(store, owner)?;
        serde_json::from_value(Value::Object(values))
            .map_err(|e| Error::invalid_argument(format!("{owner}'s settings: {e}")))
    }

    /// Keeps `values` as all of `owner`'s settings, at this version: the defaults stand for
    /// any it leaves out. [`ErrorKind::InvalidArgument`] if a name isn't a setting or the
    /// check refuses them, and nothing changes.
    pub fn write(&self, store: &dyn SettingsStore, owner: &OwnerId, values: Values) -> Result<()> {
        self.check(&values)
            .and_then(|_| {
                store.save(
                    owner,
                    Stored {
                        version: self.schema.version,
                        values,
                    },
                )
            })
            .context(format!("writing {owner}'s settings"))
    }

    /// Sets `owner`'s setting `name` to `value`, keeping the others, in one step of the
    /// store; gives all of them after.
    pub fn set(
        &self,
        store: &dyn SettingsStore,
        owner: &OwnerId,
        name: &str,
        value: Value,
    ) -> Result<Values> {
        let mut set = |kept: Option<Stored>| {
            let kept = kept.map(|k| self.upgrade(k)).transpose()?;
            let mut values = kept.map(|k| k.values).unwrap_or_default();
            values.retain(|name, _| self.knows(name));
            values.insert(name.to_owned(), value.clone());
            self.check(&values)?;
            Ok(Some(Stored {
                version: self.schema.version,
                values,
            }))
        };
        let kept = store
            .update(owner, &mut set)
            .context(format!("setting {owner}'s {name}"))?;
        Ok(self.overlay(kept.map(|k| k.values).unwrap_or_default()))
    }

    /// Forgets what is kept for `owner`, so it reads as the defaults.
    pub fn reset(&self, store: &dyn SettingsStore, owner: &OwnerId) -> Result<()> {
        store
            .remove(owner)
            .map(drop)
            .context(format!("resetting {owner}'s settings"))
    }

    fn knows(&self, name: &str) -> bool {
        let properties = self
            .schema
            .schema
            .get("properties")
            .and_then(Value::as_object);
        self.schema.defaults.contains_key(name) || properties.is_some_and(|p| p.contains_key(name))
    }

    fn overlay(&self, kept: Values) -> Values {
        let mut values = self.schema.defaults.clone();
        values.extend(kept.into_iter().filter(|(name, _)| self.knows(name)));
        values
    }

    /// Whether `values`, overlaid on the defaults, are settings these take, as [`Settings::write`]
    /// and [`Settings::set`] check them before they keep them: [`ErrorKind::InvalidArgument`]
    /// if a name isn't a setting, or the check refuses them. Nothing is kept: a caller that
    /// keeps values of its own, such as a run's, checks them here.
    ///
    /// Settings given as a JSON Schema alone are checked against it, and the error names each
    /// problem as `<pointer>: <why>`, joined by `; `. Their owner's mistakes are
    /// [`ErrorKind::Internal`], whatever the values, as [`Settings::check_schema`] finds
    /// them: a schema outside the subset [`tetera_core::schema`] checks, which is never
    /// checked in part, and defaults their schema refuses.
    pub fn check(&self, values: &Values) -> Result<()> {
        let unknown: Vec<&str> = (values.keys().map(String::as_str))
            .filter(|name| !self.knows(name))
            .collect();
        if !unknown.is_empty() {
            return Err(Error::invalid_argument(format!(
                "no setting is named {}",
                unknown.join(" or ")
            )));
        }
        let values = self.overlay(values.clone());
        match &self.check {
            Some(check) => check(&values),
            None => self.check_by_schema(values),
        }
    }

    /// The check of settings given as a JSON Schema alone.
    fn check_by_schema(&self, values: Values) -> Result<()> {
        self.check_schema()?;
        let faults = schema::validate(&self.schema.schema, &Value::Object(values));
        if faults.is_empty() {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "the values have {} problem{}: {}",
            faults.len(),
            if faults.len() == 1 { "" } else { "s" },
            said(&faults)
        )))
    }
}

/// Each of `faults`, as `<pointer>: <why>`, joined by `; `.
fn said(faults: &[schema::Fault]) -> String {
    let said: Vec<String> = faults.iter().map(ToString::to_string).collect();
    said.join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::ErrorKind;

    #[test]
    fn owner_ids_are_names_a_file_may_have() {
        for good in [
            "camera",
            "smart_scan",
            "app.display",
            "sim-stage",
            "com10",
            "con2",
            "a",
        ] {
            assert_eq!(OwnerId::new(good).unwrap().as_str(), good);
        }
        let long = "a".repeat(65);
        for bad in [
            "", "Camera", "1camera", "a b", "a/b", "a\\b", "end.", "con", "nul.x", "com1", "lpt9",
            &long,
        ] {
            let err = OwnerId::new(bad).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidArgument, "{bad:?}");
        }
        assert!(serde_json::from_str::<OwnerId>("\"Con\"").is_err());
        assert_eq!(
            serde_json::from_str::<OwnerId>("\"camera\"")
                .unwrap()
                .to_string(),
            "camera"
        );
    }

    #[test]
    fn a_schema_needs_a_version_and_objects() {
        let object = || serde_json::json!({});
        assert!(SettingsSchema::new(0, object(), object()).is_err());
        assert!(SettingsSchema::new(1, serde_json::json!(true), object()).is_err());
        assert!(SettingsSchema::new(1, object(), serde_json::json!([])).is_err());
        let schema = SettingsSchema::new(
            1,
            serde_json::json!({"properties": {"b": {}, "c": {}}}),
            serde_json::json!({"a": 1, "b": 2}),
        )
        .unwrap();
        assert_eq!(schema.names(), ["a", "b", "c"]);
    }
}
