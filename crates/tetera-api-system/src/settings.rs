//! The `settings` Thing: the settings the server keeps, by owner, as its store keeps them,
//! their version and their values.
//!
//! - **Any owner's settings can be read,** and the owners with settings kept are listed.
//! - **The app's own can be written, set one at a time, and reset:** those of `app` and of
//!   any owner whose ID begins `app.`, as `app.display`, which keep the app's preferences.
//!   They mean nothing to the server, which keeps them as they are written.
//! - **Every other owner's are written by its own Thing,** which checks them as their
//!   schema says: a device's by its device's Thing, a workflow's by its workflow's. Writing
//!   them here is refused, as nothing here could check them.
//! - **Each change is said** as `changed`, with the settings as they are kept after it, so
//!   that a second window of the app follows the first.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::Arc;
use teta_wot::prelude::{
    Action, ActionCtx, ActionError, Event, EventSpec, FunctionalProperty, Thing, ThingDefinition,
};
use tetera_api_core::{Host, error};
use tetera_core::{Error, Result};
use tetera_ui_api::{OwnerId, SettingsStore, Stored};

/// The app's own owner: it, and the owners whose IDs begin with it and `.`, may be
/// written through the `settings` Thing.
pub const APP: &str = "app";

/// Whether `owner` is the app's, whose settings the `settings` Thing writes.
pub fn is_apps(owner: &OwnerId) -> bool {
    let id = owner.as_str();
    id == APP
        || id
            .strip_prefix(APP)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// Whose settings an action asks for.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Whose {
    /// The owner: `app.display`, `device.sim-camera`.
    pub owner: OwnerId,
}

/// Settings to keep for one of the app's owners, in place of what is kept.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Write {
    /// The owner: `app` or `app.…`.
    pub owner: OwnerId,
    /// The version they are written in: 1 if not given.
    #[serde(default = "first")]
    pub version: u32,
    /// Their values, by name.
    pub values: Map<String, Value>,
}

/// The first version.
fn first() -> u32 {
    1
}

/// One value to set for one of the app's owners, keeping the others.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Set {
    /// The owner: `app` or `app.…`.
    pub owner: OwnerId,
    /// The value's name.
    pub name: String,
    /// The value.
    pub value: Value,
}

/// A change to an owner's settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    /// Whose settings changed.
    pub owner: OwnerId,
    /// The settings as they are kept now: null once reset.
    pub stored: Option<Stored>,
}

/// The `settings` Thing.
pub(crate) struct SettingsThing {
    /// Where the settings are kept.
    store: Arc<dyn SettingsStore>,
    /// Each change made through it.
    changed: Event<Changed>,
}

impl SettingsThing {
    /// The Thing for `host`'s settings.
    pub(crate) fn new(host: &Host) -> Self {
        Self {
            store: host.settings().clone(),
            changed: Event::new(),
        }
    }

    /// Runs `work` on the store, off the async threads, in `ctx`'s invocation: what it
    /// gives, or its error as the action's failure.
    async fn run<R: Send + 'static>(
        self: &Arc<Self>,
        ctx: &ActionCtx,
        work: impl FnOnce(&dyn SettingsStore) -> Result<R> + Send + 'static,
    ) -> std::result::Result<R, ActionError> {
        let store = self.store.clone();
        ctx.blocking(move |_| work(&*store))
            .await
            .map_err(error::action)
    }

    /// Says that `owner`'s settings are now `stored`.
    fn said(&self, owner: OwnerId, stored: Option<Stored>) {
        self.changed.emit(Changed { owner, stored });
    }
}

/// `owner`, if its settings may be written here: [`ErrorKind::InvalidArgument`] if not.
///
/// [`ErrorKind::InvalidArgument`]: tetera_core::ErrorKind
fn writable(owner: &OwnerId) -> Result<()> {
    if is_apps(owner) {
        return Ok(());
    }
    Err(Error::invalid_argument(format!(
        "`{owner}`'s settings are written by its own Thing, which checks them: here, only the \
         app's are, `{APP}` and `{APP}.…`"
    )))
}

impl Thing for SettingsThing {
    fn definition() -> ThingDefinition<Self> {
        let owners = FunctionalProperty::<SettingsThing, Vec<OwnerId>>::blocking_getter(|t| {
            t.store.owners().map_err(|e| error::property(e, None))
        })
        .read_only()
        .doc("The owners with settings kept.\n\nEach owner's ID, in order.");
        let read = Action::new(
            |t: Arc<SettingsThing>, ctx: ActionCtx, whose: Whose| async move {
                t.run(&ctx, move |store| store.load(&whose.owner)).await
            },
        )
        .global_lock(false)
        .doc(
            "Reads an owner's settings.\n\nAs they are kept: their version and their values, \
             or null if none are.",
        );
        let write = Action::new(
            |t: Arc<SettingsThing>, ctx: ActionCtx, write: Write| async move {
                let owner = write.owner.clone();
                let stored = t
                    .run(&ctx, move |store| {
                        writable(&write.owner)?;
                        let stored = Stored::new(write.version, Value::Object(write.values))?;
                        store.save(&write.owner, stored.clone())?;
                        Ok(stored)
                    })
                    .await?;
                t.said(owner, Some(stored.clone()));
                Ok(stored)
            },
        )
        .global_lock(false)
        .doc(
            "Keeps the app's settings.\n\nIn place of what is kept for `owner`, `app` or \
             `app.…`: `values`, in `version`, 1 if not given. Gives them as kept. Other \
             owners' are written by their own Things.",
        );
        let set = Action::new(
            |t: Arc<SettingsThing>, ctx: ActionCtx, set: Set| async move {
                let owner = set.owner.clone();
                let stored = t
                    .run(&ctx, move |store| {
                        writable(&set.owner)?;
                        let mut value = Some(set.value);
                        let kept = store.update(&set.owner, &mut |kept| {
                            let mut stored = match kept {
                                Some(stored) => stored,
                                None => Stored::new(1, Value::Object(Map::new()))?,
                            };
                            let value = value.take().unwrap_or(Value::Null);
                            stored.values.insert(set.name.clone(), value);
                            Ok(Some(stored))
                        })?;
                        kept.ok_or_else(|| Error::internal("the store kept nothing it was given"))
                    })
                    .await?;
                t.said(owner, Some(stored.clone()));
                Ok(stored)
            },
        )
        .global_lock(false)
        .doc(
            "Sets one of the app's settings.\n\nThe value `name` of `owner`, `app` or `app.…`, \
             keeping the others and their version, 1 if none were kept. Gives them as kept.",
        );
        let reset = Action::new(
            |t: Arc<SettingsThing>, ctx: ActionCtx, whose: Whose| async move {
                let owner = whose.owner.clone();
                let was = t
                    .run(&ctx, move |store| {
                        writable(&whose.owner)?;
                        store.remove(&whose.owner)
                    })
                    .await?;
                if was {
                    t.said(owner, None);
                }
                Ok(was)
            },
        )
        .global_lock(false)
        .doc(
            "Resets the app's settings.\n\nForgets what is kept for `owner`, `app` or `app.…`, \
             so that the app's defaults are taken. Gives whether anything was kept.",
        );
        let changed = EventSpec::new(|t: &SettingsThing| &t.changed).doc(
            "An owner's settings changed.\n\nWhose, and the settings as they are kept now, or \
             null once reset.",
        );
        ThingDefinition::new("Settings")
            .description(
                "The settings the server keeps, by owner: any owner's to read, and the app's \
                 preferences to write.",
            )
            .property("owners", owners)
            .action("read", read)
            .action("write", write)
            .action("set", set)
            .action("reset", reset)
            .event("changed", changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_apps_owners_are_app_and_those_inside_it() {
        let owner = |id: &str| OwnerId::new(id).unwrap();
        assert!(is_apps(&owner("app")));
        assert!(is_apps(&owner("app.display")));
        assert!(is_apps(&owner("app.stage.keys")));
        assert!(!is_apps(&owner("apps")));
        assert!(!is_apps(&owner("application.display")));
        assert!(!is_apps(&owner("device.sim-camera")));
        let err = writable(&owner("workflow.smart_scan")).unwrap_err();
        assert_eq!(err.kind(), tetera_core::ErrorKind::InvalidArgument);
        assert!(err.to_string().contains("workflow.smart_scan"), "{err}");
    }
}
