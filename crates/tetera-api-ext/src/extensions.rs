//! The `extensions` Thing: the extensions installed, who each is and the versions of the
//! extension API it works with; and what each registry holds, the devices, nodes,
//! workflows, panels and card types, each with the extension that registered it.
//!
//! P1.18 wrote it in `tetera-api-system`, when every extension was built into the server;
//! M2's kickoff moved it here, as it is (plan §4.4). P2.14 adds the packages installed, what
//! came of each at this start, and installing, replacing and removing one.

use std::sync::Arc;
use teta_wot::prelude::{FunctionalProperty, Thing, ThingDefinition};
use tetera_api_core::Host;
use tetera_ext_api::registrar::Listed;
use tetera_ext_api::{About, Registrar};

/// The `extensions` Thing.
pub(crate) struct ExtensionsThing {
    /// The registries, and the extensions that filled them.
    registrar: Arc<Registrar>,
}

impl ExtensionsThing {
    /// The Thing for `host`'s registries.
    pub(crate) fn new(host: &Host) -> Self {
        Self {
            registrar: host.registrar().clone(),
        }
    }
}

impl Thing for ExtensionsThing {
    fn definition() -> ThingDefinition<Self> {
        let extensions = FunctionalProperty::<ExtensionsThing, Vec<About>>::blocking_getter(|t| {
            Ok(t.registrar.extensions().to_vec())
        })
        .read_only()
        .doc(
            "The extensions installed.\n\nIn the order they were: each one's ID, its name, its \
             version, and the versions of the extension API it works with.",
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
        ThingDefinition::new("Extensions")
            .description(
                "The extensions installed, and what each registry holds, with the extension \
                 that registered it.",
            )
            .property("extensions", extensions)
            .property("registered", registered)
    }
}
