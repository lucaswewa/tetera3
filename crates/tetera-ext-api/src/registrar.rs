//! The [`Registrar`]: the registries, and how an extension is installed into them, whole
//! or not at all.
//!
//! An extension registers each thing it provides with the registrar its
//! [`register`](crate::Extension::register) is given. Each registration is checked as it
//! is made: the thing's own check, then its ID against every other's of its kind, in the
//! registries and among what the extension has registered so far. Nothing is kept until
//! `register` returns; then, if any registration was refused, or `register` failed or
//! panicked, the whole extension is refused, with every problem it had, and nothing of it
//! is kept.

use crate::cards::CardTypeRegistry;
use crate::devices::{self, DeviceProvider, DeviceRegistry};
use crate::extension::{About, Extension};
use crate::nodes::NodeRegistry;
use crate::panels::{PanelEntry, PanelRegistry};
use crate::workflows::WorkflowRegistry;
use schemars::JsonSchema;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use tetera_core::{Error, ErrorKind, Result};
use tetera_data_api::CardType;
use tetera_node_api::Node;
use tetera_workflow_api::Workflow;

/// A thing in a registry, with the extension that registered it, by ID.
#[derive(Clone)]
pub struct Registered<T> {
    /// The thing.
    pub item: T,
    /// The ID of the extension that registered it.
    pub by: String,
}

impl<T> fmt::Debug for Registered<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registered")
            .field("by", &self.by)
            .finish_non_exhaustive()
    }
}

/// One kind of thing, by ID, each with the extension that registered it: devices by kind,
/// workflows and panels by ID, card types by name. Nodes, which have versions, have
/// [`NodeRegistry`].
#[derive(Clone)]
pub struct Registry<T> {
    entries: BTreeMap<String, Registered<T>>,
}

impl<T> Default for Registry<T> {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }
}

impl<T> Registry<T> {
    /// The thing `id`, if one is registered.
    pub fn get(&self, id: &str) -> Option<&Registered<T>> {
        self.entries.get(id)
    }

    /// Every thing, by ID, in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Registered<T>)> {
        self.entries.iter().map(|(id, r)| (id.as_str(), r))
    }

    /// Every ID, in order.
    pub fn ids(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }

    /// How many there are.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn insert(&mut self, id: String, item: T, by: &str) {
        let by = by.to_owned();
        self.entries.insert(id, Registered { item, by });
    }
}

impl<T> fmt::Debug for Registry<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entries = self.entries.iter().map(|(id, r)| (id, &r.by));
        f.debug_map().entries(entries).finish()
    }
}

/// What kind of thing an entry of a listing is: a 1.x may add a kind.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum What {
    /// A device provider, by kind.
    Device,
    /// A node, by ID and version.
    Node,
    /// A workflow, by ID.
    Workflow,
    /// A panel, by ID.
    Panel,
    /// A card type, by name.
    CardType,
}

impl What {
    /// Its name, as an error names it: `card type`.
    pub fn name(self) -> &'static str {
        match self {
            What::Device => "device",
            What::Node => "node",
            What::Workflow => "workflow",
            What::Panel => "panel",
            What::CardType => "card type",
        }
    }
}

/// A thing a registry holds, as a listing names it: what it is, its ID, its version if it
/// is a node, and the extension that registered it. The registrar makes it, and a 1.x may
/// tell more of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Listed {
    /// What it is.
    pub what: What,
    /// Its ID: a device's kind, a card type's name.
    pub id: String,
    /// Its version, if it is a node.
    #[schemars(with = "Option<String>")]
    pub version: Option<Version>,
    /// The ID of the extension that registered it.
    pub by: String,
}

/// What an extension registers as it is installed, kept apart until it has all passed.
struct Staged {
    about: About,
    devices: Vec<Arc<dyn DeviceProvider>>,
    nodes: Vec<Arc<dyn Node>>,
    workflows: Vec<Arc<dyn Workflow>>,
    panels: Vec<PanelEntry>,
    card_types: Vec<CardType>,
    problems: Vec<(ErrorKind, String)>,
}

impl Staged {
    fn new(about: About) -> Self {
        Self {
            about,
            devices: Vec::new(),
            nodes: Vec::new(),
            workflows: Vec::new(),
            panels: Vec::new(),
            card_types: Vec::new(),
            problems: Vec::new(),
        }
    }

    /// `checked`, noted as a problem if it is one: given back either way, for the
    /// extension's own `?`.
    fn note(&mut self, checked: Result<()>) -> Result<()> {
        if let Err(e) = &checked {
            self.problems.push((e.kind(), e.to_string()));
        }
        checked
    }
}

/// The registries, and the extensions installed into them: the one door through which
/// every device, node, workflow, panel and card type comes in, first-party or not
/// (plan §4.2).
///
/// A host makes one, installs every extension, then reads the registries: devices to make
/// the instrument's, nodes for the pipeline, workflows for their Things, panels and card
/// types for the app.
///
/// ```
/// use std::sync::Arc;
/// use tetera_ext_api::prelude::*;
///
/// let mut registrar = Registrar::new();
/// let first = extension::from_fn(
///     About::new("tetera.cards", "Cards", Version::new(1, 0, 0)),
///     |r| {
///         let mut card = CardType::standard(DatasetKind::Burst);
///         card.name = "tetera.burst".into();
///         r.card_type(card)
///     },
/// );
/// registrar.install(&first)?;
///
/// // A second extension with the same card type is refused whole, naming both.
/// let second = extension::from_fn(
///     About::new("org.example.cards", "More cards", Version::new(0, 1, 0)),
///     |r| {
///         let mut card = CardType::standard(DatasetKind::Burst);
///         card.name = "tetera.burst".into();
///         r.card_type(card)
///     },
/// );
/// let e = registrar.install(&second).unwrap_err();
/// assert_eq!(
///     e.message(),
///     "extension `org.example.cards` is refused: card type `tetera.burst` is \
///      `tetera.cards`'s already"
/// );
/// assert_eq!(registrar.extensions().len(), 1);
/// # Ok::<(), tetera_core::Error>(())
/// ```
#[derive(Default)]
pub struct Registrar {
    extensions: Vec<About>,
    devices: DeviceRegistry,
    nodes: NodeRegistry,
    workflows: WorkflowRegistry,
    panels: PanelRegistry,
    card_types: CardTypeRegistry,
    staged: Option<Staged>,
}

impl Registrar {
    /// No extensions, and empty registries.
    pub fn new() -> Self {
        Self::default()
    }

    /// Installs `extension`: checks who it is, then has it register what it provides, and
    /// keeps all of it, or none.
    ///
    /// Refused, as [`ErrorKind::InvalidArgument`], if its ID isn't one, it has no name, or
    /// this API isn't in its range, naming both versions; if an extension of its ID is
    /// installed already; and, naming every problem, if any of its registrations is
    /// refused, or its `register` fails or panics. The error is of the first problem's
    /// kind: an ID another has, or a panel with a problem, is `InvalidArgument`; a gap in
    /// a thing's settings' migrations, `Internal`.
    pub fn install(&mut self, extension: &dyn Extension) -> Result<()> {
        let about = extension.about();
        about.check()?;
        if self.staged.is_some() {
            return Err(Error::internal(format!(
                "extension `{}` can't be installed while another registers",
                about.id
            )));
        }
        if let Some(there) = self.extensions.iter().find(|a| a.id == about.id) {
            return Err(Error::invalid_argument(format!(
                "extension `{}` is installed already, at version {}",
                about.id, there.version
            )));
        }
        self.staged = Some(Staged::new(about));
        let registered = catch_unwind(AssertUnwindSafe(|| extension.register(self)));
        let mut staged = self.staged.take().expect("staged until here");
        let id = staged.about.id.clone();
        match registered {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let said = e.to_string();
                if !staged.problems.iter().any(|(_, p)| *p == said) {
                    staged.problems.push((e.kind(), said));
                }
            }
            Err(panic) => {
                let said = (panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_default();
                let said = format!("it panicked as it registered: {said}");
                staged.problems.push((ErrorKind::Internal, said));
            }
        }
        if let Some((kind, _)) = staged.problems.first() {
            let all: Vec<&str> = staged.problems.iter().map(|(_, p)| p.as_str()).collect();
            return Err(Error::new(
                *kind,
                format!("extension `{id}` is refused: {}", all.join("; ")),
            ));
        }
        self.commit(staged);
        Ok(())
    }

    fn commit(&mut self, staged: Staged) {
        let by = staged.about.id.as_str();
        for provider in staged.devices {
            let kind = provider.descriptor().kind.clone();
            self.devices.insert(kind, provider, by);
        }
        for node in staged.nodes {
            self.nodes.insert(node, by);
        }
        for workflow in staged.workflows {
            let id = workflow.descriptor().id.clone();
            self.workflows.insert(id, workflow, by);
        }
        for panel in staged.panels {
            self.panels.insert(panel.id.clone(), panel, by);
        }
        for card in staged.card_types {
            self.card_types.insert(card.name.clone(), card, by);
        }
        self.extensions.push(staged.about);
    }

    /// What is being installed: [`ErrorKind::Internal`] if nothing is, as a registration
    /// comes only through an extension's `register`.
    fn staged<'s>(staged: &'s mut Option<Staged>, what: What, id: &str) -> Result<&'s mut Staged> {
        staged.as_mut().ok_or_else(|| {
            Error::internal(format!(
                "the {} `{id}` is registered by no extension: install the extension that \
                 registers it",
                what.name()
            ))
        })
    }

    /// Registers a device provider, as [`devices::check`] checks it, by its kind.
    pub fn device(&mut self, provider: Arc<dyn DeviceProvider>) -> Result<()> {
        let kind = provider.descriptor().kind.clone();
        let staged = Self::staged(&mut self.staged, What::Device, &kind)?;
        let checked = devices::check(&*provider).and_then(|()| {
            let staging = (staged.devices.iter()).any(|p| p.descriptor().kind == kind);
            clash(What::Device, &kind, self.devices.get(&kind), staging)
        });
        let checked = staged.note(checked);
        if checked.is_ok() {
            staged.devices.push(provider);
        }
        checked
    }

    /// Registers a node, as its descriptor's [`check`](tetera_node_api::Descriptor::check)
    /// checks it, by its ID and version: one ID may have several versions.
    pub fn node(&mut self, node: Arc<dyn Node>) -> Result<()> {
        let descriptor = node.descriptor();
        let (id, version) = (descriptor.id.to_string(), descriptor.version.clone());
        let staged = Self::staged(&mut self.staged, What::Node, &id)?;
        let checked = descriptor.check().and_then(|()| {
            let same = |n: &Arc<dyn Node>| {
                let d = n.descriptor();
                d.id == id && d.version == version
            };
            let staging = staged.nodes.iter().any(same);
            let id = format!("{id}` version `{version}");
            clash(
                What::Node,
                &id,
                self.nodes.get(&descriptor.id, &version),
                staging,
            )
        });
        let checked = staged.note(checked);
        if checked.is_ok() {
            staged.nodes.push(node);
        }
        checked
    }

    /// Registers a workflow, as [`check`](tetera_workflow_api::workflow::check) checks it,
    /// by its ID.
    pub fn workflow(&mut self, workflow: Arc<dyn Workflow>) -> Result<()> {
        let id = workflow.descriptor().id.clone();
        let staged = Self::staged(&mut self.staged, What::Workflow, &id)?;
        let checked = tetera_workflow_api::workflow::check(&*workflow).and_then(|()| {
            let staging = (staged.workflows.iter()).any(|w| w.descriptor().id == id);
            clash(What::Workflow, &id, self.workflows.get(&id), staging)
        });
        let checked = staged.note(checked);
        if checked.is_ok() {
            staged.workflows.push(workflow);
        }
        checked
    }

    /// Registers a panel, as [`PanelEntry::check`] checks it, by its ID.
    pub fn panel(&mut self, panel: PanelEntry) -> Result<()> {
        let id = panel.id.clone();
        let staged = Self::staged(&mut self.staged, What::Panel, &id)?;
        let checked = panel.check().and_then(|()| {
            let staging = staged.panels.iter().any(|p| p.id == id);
            clash(What::Panel, &id, self.panels.get(&id), staging)
        });
        let checked = staged.note(checked);
        if checked.is_ok() {
            staged.panels.push(panel);
        }
        checked
    }

    /// Registers a card type, as [`cards::check`](crate::cards::check) checks it, by its
    /// name: never with a standard type's name.
    pub fn card_type(&mut self, card: CardType) -> Result<()> {
        let name = card.name.clone();
        let staged = Self::staged(&mut self.staged, What::CardType, &name)?;
        let checked = crate::cards::check(&card).and_then(|()| {
            let staging = staged.card_types.iter().any(|c| c.name == name);
            clash(What::CardType, &name, self.card_types.get(&name), staging)
        });
        let checked = staged.note(checked);
        if checked.is_ok() {
            staged.card_types.push(card);
        }
        checked
    }

    /// Every extension installed, in the order they were.
    pub fn extensions(&self) -> &[About] {
        &self.extensions
    }

    /// The device providers, by kind.
    pub fn devices(&self) -> &DeviceRegistry {
        &self.devices
    }

    /// The nodes, by ID and version.
    pub fn nodes(&self) -> &NodeRegistry {
        &self.nodes
    }

    /// The workflows, by ID.
    pub fn workflows(&self) -> &WorkflowRegistry {
        &self.workflows
    }

    /// The panels, by ID.
    pub fn panels(&self) -> &PanelRegistry {
        &self.panels
    }

    /// The card types, by name.
    pub fn card_types(&self) -> &CardTypeRegistry {
        &self.card_types
    }

    /// Everything the registries hold, each with the extension that registered it: devices,
    /// nodes, workflows, panels, then card types, each kind in order of its IDs.
    pub fn list(&self) -> Vec<Listed> {
        let listed = |what, id: &str, by: &str| Listed {
            what,
            id: id.to_owned(),
            version: None,
            by: by.to_owned(),
        };
        let mut out = Vec::new();
        out.extend((self.devices.iter()).map(|(id, r)| listed(What::Device, id, &r.by)));
        out.extend(self.nodes.iter().map(|(id, version, r)| Listed {
            version: Some(version.clone()),
            ..listed(What::Node, id, &r.by)
        }));
        out.extend((self.workflows.iter()).map(|(id, r)| listed(What::Workflow, id, &r.by)));
        out.extend((self.panels.iter()).map(|(id, r)| listed(What::Panel, id, &r.by)));
        out.extend((self.card_types.iter()).map(|(id, r)| listed(What::CardType, id, &r.by)));
        out
    }
}

impl fmt::Debug for Registrar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registrar")
            .field("extensions", &self.extensions)
            .field("devices", &self.devices)
            .field("nodes", &self.nodes)
            .field("workflows", &self.workflows)
            .field("panels", &self.panels)
            .field("card_types", &self.card_types)
            .finish()
    }
}

/// Whether `id` is free: [`ErrorKind::InvalidArgument`] naming whose it is if another
/// extension registered it, or saying it is registered twice if this one did.
fn clash<T>(what: What, id: &str, there: Option<&Registered<T>>, staging: bool) -> Result<()> {
    let what = what.name();
    match there {
        Some(r) => Err(Error::invalid_argument(format!(
            "{what} `{id}` is `{}`'s already",
            r.by
        ))),
        None if staging => Err(Error::invalid_argument(format!(
            "{what} `{id}` is registered twice"
        ))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::from_fn;
    use proptest::prelude::*;
    use std::collections::BTreeSet;
    use tetera_data_api::DatasetKind;

    fn card(name: &str) -> CardType {
        let mut card = CardType::standard(DatasetKind::Burst);
        card.name = name.into();
        card
    }

    proptest! {
        /// Whatever extensions come, in whatever order, each is kept whole or not at all: an
        /// extension is refused exactly when one of its names is another's or given twice,
        /// and the registry holds each name by the first extension that registered it.
        #[test]
        fn every_extension_is_kept_whole_or_not_at_all(
            extensions in prop::collection::vec(prop::collection::vec(0u8..6, 0..4), 1..8),
        ) {
            let mut registrar = Registrar::new();
            let mut model: BTreeMap<String, String> = BTreeMap::new();
            for (i, names) in extensions.iter().enumerate() {
                let id = format!("org.example.e{i}");
                let names: Vec<String> = names.iter().map(|n| format!("card.n{n}")).collect();
                let given = names.clone();
                let extension = from_fn(About::new(id.clone(), "E", Version::new(1, 0, 0)), move |r| {
                    for name in &given {
                        let _ = r.card_type(card(name));
                    }
                    Ok(())
                });
                let distinct = names.iter().collect::<BTreeSet<_>>().len() == names.len();
                let free = names.iter().all(|n| !model.contains_key(n));
                let installed = registrar.install(&extension);
                prop_assert_eq!(installed.is_ok(), distinct && free, "{:?}", installed);
                if installed.is_ok() {
                    model.extend(names.into_iter().map(|n| (n, id.clone())));
                }
                let held: BTreeMap<String, String> = (registrar.card_types().iter())
                    .map(|(name, r)| (name.to_owned(), r.by.clone()))
                    .collect();
                prop_assert_eq!(&held, &model);
            }
        }
    }
}
