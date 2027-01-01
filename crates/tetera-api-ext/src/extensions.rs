//! The `extensions` Thing: the extensions installed, who each is and the versions of the
//! extension API it works with; what each registry holds, the devices, nodes, workflows,
//! panels and card types, each with the extension that registered it; the workflows, each
//! with what it is for; and the packages installed in the data root (P2.09), what came of
//! each at this start, and the changes that wait for the next.
//!
//! - **M1's two properties,** `extensions` and `registered`, which P1.18 wrote in
//!   `tetera-api-system` when every extension was built into the server; M2's kickoff moved
//!   them here, as they were.
//! - **`workflows`** (P4.07): each workflow registered, by its ID, with its name, its blurb,
//!   its category and the extension that registered it, from its descriptor. A workflow's
//!   Thing has its name and blurb but not its category (ADR-0014), and `registered`'s items
//!   are the extension API's `Listed`, which is frozen: so the app learns here which
//!   workflows are scans, as the Slide Scan tab lists those in `scan`.
//! - **The packages, from Tetera's Thing** (P2.14): `installed`, each package as the next
//!   start will find it, its state, its manifest and what the next start will do with it;
//!   `plan`, what came of each at this start, loaded, disabled, removed, refused or failed,
//!   and why; `pending`, each whose next start differs from this one's; and
//!   `restart_needed`, why a restart is needed, in words. `upload` says where a package is
//!   uploaded ([`upload`](crate::upload)).
//! - **Its actions** enable, disable and remove a package, each for the next start, as an
//!   install or a replacement is: a library loaded is never unloaded, and Windows can't
//!   remove a DLL a process has loaded, so a package changes only between starts (ADR-0028).
//!   A restart of the service is the next start.
//!
//! Ported from Tetera's `crates/tetera-api/src/extensions.rs`; its panels and their buttons
//! are P2.12's, and its status's subsystem is the status Thing's.

use crate::packages::{self, InPlan, Installed, Restart, StateView, Waiting};
use crate::upload::PACKAGES;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use teta_wot::prelude::{
    Action, ActionCtx, ActionError, FunctionalProperty, Thing, ThingDefinition,
};
use tetera_api_core::{API_PREFIX, Host, error};
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::registrar::Listed;
use tetera_ext_api::workflow::Category;
use tetera_ext_api::{About, Registrar};
use tetera_ext_host::{Extensions, State};

/// A workflow registered, as the `extensions` Thing's `workflows` lists it: what the app
/// chooses among by category, and reaches by its Thing, which its ID names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RegisteredWorkflow {
    /// Its ID, which names its Thing: `snake_workflow`.
    pub id: String,
    /// Its name, for people: "Snake scan".
    pub name: String,
    /// What it does, in a sentence or two.
    pub blurb: String,
    /// What it is for: a 1.x of the extension API may add a category (ADR-0035).
    pub category: Category,
    /// The ID of the extension that registered it.
    pub by: String,
}

/// Each workflow `registrar` holds, in the order of their IDs, as `workflows` lists them.
fn workflows(registrar: &Registrar) -> Vec<RegisteredWorkflow> {
    (registrar.workflows().iter())
        .map(|(id, registered)| {
            let descriptor = registered.item.descriptor();
            RegisteredWorkflow {
                id: id.to_owned(),
                name: descriptor.name.clone(),
                blurb: descriptor.blurb.clone(),
                category: descriptor.category,
                by: registered.by.clone(),
            }
        })
        .collect()
}

/// Where a package is uploaded, and the most bytes it may hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Upload {
    /// The route's path on the server: `POST` a package's bytes to it, as the body.
    pub href: String,
    /// The most bytes a package uploaded may hold.
    pub limit: u64,
}

/// Which package an action is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Which {
    /// Its extension's ID, as `org.example.invert`.
    pub id: String,
}

/// The `extensions` Thing.
pub(crate) struct ExtensionsThing {
    /// The registries, and the extensions that filled them.
    registrar: Arc<Registrar>,
    /// The packages installed, if the host has them.
    packages: Option<Arc<Extensions>>,
    /// The most bytes an upload may hold.
    limit: u64,
}

impl ExtensionsThing {
    /// The Thing for `host`'s registries, and for its packages, if it has them, uploaded
    /// `limit` bytes at most.
    pub(crate) fn new(host: &Host, packages: Option<Arc<Extensions>>, limit: u64) -> Self {
        Self {
            registrar: host.registrar().clone(),
            packages,
            limit,
        }
    }

    /// What `read` gives of the packages, or `none` if there are none to read.
    fn read<V>(
        &self,
        none: V,
        read: impl FnOnce(&Extensions) -> Result<V>,
    ) -> std::result::Result<V, teta_wot::prelude::PropertyError> {
        match &self.packages {
            Some(packages) => read(packages).map_err(|e| error::property(e, None)),
            None => Ok(none),
        }
    }

    /// Changes the package `which` names, as `how` does, off the async threads, in `ctx`'s
    /// invocation: its state, as the next start will find it.
    async fn change(
        self: &Arc<Self>,
        ctx: &ActionCtx,
        which: Which,
        how: fn(&Extensions, &str) -> Result<State>,
    ) -> std::result::Result<StateView, ActionError> {
        let packages = self.packages.clone();
        let changed = ctx
            .blocking(move |_| match packages {
                Some(packages) => how(&packages, &which.id),
                // As P2.09 says of an ID no package has.
                None => Err(Error::not_found(format!(
                    "no extension `{}` is installed",
                    which.id
                ))),
            })
            .await;
        changed.map(StateView::from).map_err(error::action)
    }
}

impl Thing for ExtensionsThing {
    fn definition() -> ThingDefinition<Self> {
        let extensions = FunctionalProperty::<ExtensionsThing, Vec<About>>::blocking_getter(|t| {
            Ok(t.registrar.extensions().to_vec())
        })
        .read_only()
        .doc(
            "The extensions installed, the packages this start loaded among them.\n\nIn the \
             order they were: each one's ID, its name, its version, and the versions of the \
             extension API it works with.",
        );
        let registered = FunctionalProperty::<ExtensionsThing, Vec<Listed>>::blocking_getter(|t| {
            Ok(t.registrar.list())
        })
        .read_only()
        .doc(
            "What each registry holds.\n\nThe devices, nodes, workflows, panels and card \
             types, in that order, each kind in the order of its IDs: what each is, its ID, its \
             version if it is a node, and `by`, the ID of the extension that registered it.",
        );
        let workflows =
            FunctionalProperty::<ExtensionsThing, Vec<RegisteredWorkflow>>::blocking_getter(|t| {
                Ok(workflows(&t.registrar))
            })
            .read_only()
            .doc(
                "The workflows registered, with what each is for.\n\nIn the order of their \
                 IDs: each one's ID, which names its Thing; its name and its blurb, for \
                 people; its category, `capture`, `scan`, `calibration`, `focus` or `process`, \
                 to which the extension API may add; and `by`, the ID of the extension that \
                 registered it. The app chooses among them by category: the Slide Scan tab \
                 lists those in `scan`.",
            );
        let installed =
            FunctionalProperty::<ExtensionsThing, Vec<Installed>>::blocking_getter(|t| {
                t.read(Vec::new(), packages::installed)
            })
            .read_only()
            .doc(
                "The packages installed.\n\nEach as the next start will find it, by its ID: \
                 its state, the version installed, its package's SHA-256, whether it is \
                 enabled and whether its removal is asked, or null if it can't be read; what \
                 its manifest says, if a start reads it; and what the next start will do with \
                 it.",
            );
        let plan = FunctionalProperty::<ExtensionsThing, Vec<InPlan>>::blocking_getter(|t| {
            t.read(Vec::new(), |packages| Ok(packages::plan(packages)))
        })
        .read_only()
        .doc(
            "What came of each package at this start.\n\nBy its ID: its version, and whether \
             this start loaded it, found it disabled, removed it, or refused it or failed to \
             load it, with the guard that refused it, if one did, and why.",
        );
        let pending = FunctionalProperty::<ExtensionsThing, Vec<Waiting>>::blocking_getter(|t| {
            t.read(Vec::new(), packages::pending)
        })
        .read_only()
        .doc(
            "The packages whose next start differs from this one's.\n\nEach by its ID, with \
             what this start did with it, or null if it wasn't installed, and what the next \
             start will do, or null if it will be gone. A restart is needed for each: a restart \
             of the service is the next start.",
        );
        let restart_needed =
            FunctionalProperty::<ExtensionsThing, Vec<Restart>>::blocking_getter(|t| {
                t.read(Vec::new(), packages::restart_needed)
            })
            .read_only()
            .doc(
                "Why a restart is needed.\n\nFor each package whose next start differs from \
                 this one's, its ID and what the next start will do, in words. Empty when no \
                 restart is needed.",
            );
        let upload = FunctionalProperty::<ExtensionsThing, Option<Upload>>::blocking_getter(|t| {
            Ok(t.packages.as_ref().map(|_| Upload {
                href: format!("{API_PREFIX}{PACKAGES}"),
                limit: t.limit,
            }))
        })
        .read_only()
        .doc(
            "Where a package is uploaded.\n\nA `.tetx`'s bytes, POSTed to `href` as the body, \
             of `limit` bytes at most, are checked under every guard and installed for the \
             next start: the answer is what was installed, or a problem saying why not, and \
             which guard refused it. Null if the server takes no packages.",
        );
        let enable = Action::new(
            |t: Arc<ExtensionsThing>, ctx: ActionCtx, which: Which| async move {
                t.change(&ctx, which, Extensions::enable).await
            },
        )
        .global_lock(false)
        .doc(
            "Enables a package from the next start.\n\nThe package of the extension `id`, \
             which the next start loads, its removal withdrawn if it was asked: its state.",
        );
        let disable = Action::new(
            |t: Arc<ExtensionsThing>, ctx: ActionCtx, which: Which| async move {
                t.change(&ctx, which, Extensions::disable).await
            },
        )
        .global_lock(false)
        .doc(
            "Disables a package from the next start.\n\nThe package of the extension `id`, \
             which no start loads until it is enabled: its state.",
        );
        let remove = Action::new(
            |t: Arc<ExtensionsThing>, ctx: ActionCtx, which: Which| async move {
                t.change(&ctx, which, Extensions::remove).await
            },
        )
        .global_lock(false)
        .doc(
            "Removes a package at the next start.\n\nThe package of the extension `id`, \
             whose files the next start removes: its state. `enable` withdraws it.",
        );
        ThingDefinition::new("Extensions")
            .description(
                "The extensions installed, what each registry holds, with the extension that \
                 registered it, the workflows with what each is for, and the packages \
                 installed: what came of each at this start, and what the next start will do.",
            )
            .property("extensions", extensions)
            .property("registered", registered)
            .property("workflows", workflows)
            .property("installed", installed)
            .property("plan", plan)
            .property("pending", pending)
            .property("restart_needed", restart_needed)
            .property("upload", upload)
            .action("enable", enable)
            .action("disable", disable)
            .action("remove", remove)
    }
}
