//! What every device's Thing shares (ADR-0021): the provider that made its device, whose
//! panel it serves as `settings_ui`; its own affordances, by which a panel's bindings are
//! known to be served or not; and its actions' waits on the device, off the async threads,
//! ended when their invocations are cancelled.

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use teta_wot::PropValue;
use teta_wot::prelude::{ActionCtx, FunctionalProperty, Server};
use tetera_api_core::Host;
use tetera_api_core::panels::{self, ServedPanel};
use tetera_core::Cancel;
use tetera_ext_api::ui::{Affordance, AffordanceKind, Panel};
use tetera_ext_api::workflow::Role;

/// The provider that made a Thing's device, as the Thing shows it: its kind, its name and
/// blurb, and its devices' panel.
#[derive(Debug, Clone)]
pub(crate) struct Provider {
    /// Its kind, as the configuration names it: `sim-stage`.
    pub(crate) kind: String,
    /// Its name, for people: "Simulated stage".
    pub(crate) name: String,
    /// The panel its devices' settings are shown in.
    pub(crate) panel: Panel,
}

impl Provider {
    /// The provider of the device `host` has in `role`, as the host's slot for it names it:
    /// none for a device that no provider the registrar holds made, as a test's are.
    pub(crate) fn of(host: &Host, role: Role) -> Option<Self> {
        let slot = host.slot(role)?;
        let registered = host.registrar().devices().get(&slot.kind)?;
        let descriptor = registered.item.descriptor();
        (descriptor.role == role).then(|| Self {
            kind: descriptor.kind.clone(),
            name: descriptor.name.clone(),
            panel: descriptor.panel.clone(),
        })
    }
}

/// A Thing's own affordances, which its panels' elements may bind, and the server it is
/// served by once that has started, which says what other Things there are.
#[derive(Debug)]
pub(crate) struct Affordances {
    /// The Thing's name.
    thing: &'static str,
    /// Its properties.
    properties: Vec<String>,
    /// Its actions.
    actions: Vec<String>,
    /// The server, once it has started.
    server: OnceLock<Server>,
}

impl Affordances {
    /// The affordances of the Thing `thing`: its `properties` and its `actions`.
    pub(crate) fn new(thing: &'static str, properties: &[&str], actions: &[&str]) -> Self {
        let owned = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
        Self {
            thing,
            properties: owned(properties),
            actions: owned(actions),
            server: OnceLock::new(),
        }
    }

    /// Whether `affordance` is served: one of the Thing's own, if it names no other Thing,
    /// or any of a Thing the server serves, if it does (ADR-0021).
    pub(crate) fn has(&self, affordance: &Affordance) -> bool {
        match affordance.thing.as_deref() {
            Some(thing) if thing != self.thing => panels::served(self.server.get(), thing),
            _ => match affordance.kind {
                AffordanceKind::Property => self.properties.contains(&affordance.name),
                AffordanceKind::Action => self.actions.contains(&affordance.name),
            },
        }
    }

    /// `panel`, as the Thing serves it: each element bound to what isn't served marked
    /// broken.
    pub(crate) fn serve(&self, panel: &Panel) -> ServedPanel {
        panels::serve(panel, |affordance| self.has(affordance)).0
    }

    /// Keeps `server`, which has started, and logs, once, each affordance one of `panels`
    /// binds that isn't served, by the panel's name: it is drawn broken.
    pub(crate) fn started(&self, server: &Server, panels: &[(&str, &Panel)]) {
        let _ = self.server.set(server.clone());
        for (name, panel) in panels {
            let (_, missing) = panels::serve(panel, |affordance| self.has(affordance));
            for affordance in missing {
                tracing::warn!(
                    thing = self.thing,
                    "`{}`'s {name} binds {affordance}, which isn't served: it is drawn broken",
                    self.thing
                );
            }
        }
    }
}

/// A read-only property whose value `value` gives: what a device can do, and the like.
pub(crate) fn read_only<T, V>(
    value: impl Fn(&T) -> V + Send + Sync + 'static,
) -> FunctionalProperty<T, V>
where
    T: Send + Sync + 'static,
    V: PropValue,
{
    FunctionalProperty::<T, V>::blocking_getter(move |thing| Ok(value(thing))).read_only()
}

/// The device panel's property, `settings_ui`: the panel `panel` gives, as the Thing whose
/// affordances `affordances` gives serves it.
pub(crate) fn settings_ui<T: Send + Sync + 'static>(
    affordances: fn(&T) -> &Affordances,
    panel: fn(&T) -> Panel,
) -> FunctionalProperty<T, ServedPanel> {
    read_only(move |thing: &T| affordances(thing).serve(&panel(thing))).doc(
        "The device's panel.\n\nIts settings, as its provider describes them, and as the app \
         draws them: `tetera-ui-api`'s `schema/panel.schema.json`, each element bound to what \
         isn't served marked broken. A device's settings are read when the server starts.",
    )
}

/// Runs `work` off the async threads, in the invocation's context, so that its log keeps
/// what `work` logs; `work` is given a cancel that is cancelled when the invocation is.
/// What `work` gives.
pub(crate) async fn blocking<R, F>(ctx: &ActionCtx, work: F) -> R
where
    F: FnOnce(&Cancel) -> R + Send + 'static,
    R: Send + 'static,
{
    let cancel = Cancel::new();
    let given = cancel.clone();
    let working = ctx.blocking(move |_| work(&given));
    tokio::pin!(working);
    let mut asked = false;
    loop {
        tokio::select! {
            done = &mut working => return done,
            _ = ctx.cancelled(), if !asked => {
                asked = true;
                cancel.cancel();
            }
        }
    }
}

/// Who an action's claim on the instrument lock is for: the principal of the request that
/// started it, or the app, as a workflow's run is when none is named.
pub(crate) fn owner(ctx: &ActionCtx) -> String {
    ctx.principal().id().unwrap_or("app").to_owned()
}

/// `mutex`, locked, whether or not a thread panicked while it held it.
pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
