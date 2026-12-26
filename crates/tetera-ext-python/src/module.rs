//! A Python extension's module, its worker started: the extension the registrar installs.

use crate::nodes::Proxy;
use crate::supervised::Supervised;
use crate::worker::Described;
use crate::workflows::{Permits, PythonWorkflow};
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Error, Result};
use tetera_ext_api::data::CardType;
use tetera_ext_api::panels::PanelEntry;
use tetera_ext_api::workflow::{Workflow, WorkflowDescriptor};
use tetera_ext_api::{About, Extension, Permission, Provides, Registrar};
use tetera_node_api::Descriptor;

/// A Python extension's module, its worker started: an extension the registrar installs,
/// which registers what its worker described. Each node is a proxy that runs in the worker;
/// each workflow runs on a worker of its own, started for the run (P2.12b); its panels and
/// card types are data. Its worker stops when it drops, and with it whatever the worker
/// started.
pub struct Module {
    /// Who it is, as its package's manifest says.
    about: About,
    /// Its module's dotted name.
    entry: String,
    /// Its worker.
    worker: Arc<Supervised>,
    /// Its nodes.
    nodes: Vec<Arc<Proxy>>,
    /// Its workflows.
    workflows: Vec<Arc<PythonWorkflow>>,
    /// Its panels.
    panels: Vec<PanelEntry>,
    /// Its card types.
    card_types: Vec<CardType>,
    /// What its code is permitted, shared with its workflows.
    permits: Permits,
}

impl fmt::Debug for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let nodes = Vec::from_iter(self.nodes.iter().map(|n| n.descriptor.id.as_ref()));
        let workflows = Vec::from_iter(self.workflows().map(|w| w.id.as_str()));
        let panels = Vec::from_iter(self.panels.iter().map(|p| p.id.as_str()));
        let card_types = Vec::from_iter(self.card_types.iter().map(|c| c.name.as_str()));
        (f.debug_struct("Module"))
            .field("about", &self.about)
            .field("entry", &self.entry)
            .field("nodes", &nodes)
            .field("workflows", &workflows)
            .field("panels", &panels)
            .field("card_types", &card_types)
            .field("permitted", &self.permits.given())
            .field("worker", &self.worker.pid())
            .finish()
    }
}

/// What a module registers, each by its ID, or its name for a card type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Registers<'a> {
    /// Its nodes.
    pub nodes: BTreeSet<&'a str>,
    /// Its workflows.
    pub workflows: BTreeSet<&'a str>,
    /// Its panels.
    pub panels: BTreeSet<&'a str>,
    /// Its card types.
    pub card_types: BTreeSet<&'a str>,
}

impl Module {
    /// The module `entry` of `about`, whose worker is `worker`, which described `nodes`, each
    /// run within its own limit or else `run`.
    pub(crate) fn new(
        about: About,
        entry: &str,
        worker: Arc<Supervised>,
        nodes: Vec<Described>,
        run: Duration,
    ) -> Self {
        let nodes = nodes
            .into_iter()
            .map(|node| {
                Arc::new(Proxy {
                    descriptor: node.descriptor,
                    limit: node.timeout.unwrap_or(run),
                    worker: worker.clone(),
                })
            })
            .collect();
        Self {
            about,
            entry: entry.to_owned(),
            worker,
            nodes,
            workflows: Vec::new(),
            panels: Vec::new(),
            card_types: Vec::new(),
            permits: Permits::default(),
        }
    }

    /// What its code is permitted, to share with its workflows: nothing until
    /// [`Module::permit`].
    pub(crate) fn permits(&self) -> &Permits {
        &self.permits
    }

    /// Gives its code `permissions`, its manifest's, as the host does beside [`Module::check`]
    /// (P2.12b, ADR-0030 rule 40): a run of one of its workflows has the instrument only with
    /// `instrument`. A module not given a permission doesn't have it. A run reads them as it
    /// starts.
    pub fn permit(&self, permissions: &[Permission]) {
        self.permits.give(permissions);
    }

    /// The same, registering `workflows`, `panels` and `card_types` too.
    pub(crate) fn registering(
        mut self,
        workflows: Vec<Arc<PythonWorkflow>>,
        panels: Vec<PanelEntry>,
        card_types: Vec<CardType>,
    ) -> Self {
        self.workflows = workflows;
        self.panels = panels;
        self.card_types = card_types;
        self
    }

    /// Its module's dotted name.
    pub fn entry(&self) -> &str {
        &self.entry
    }

    /// The nodes it registers, as its worker described them.
    pub fn nodes(&self) -> impl Iterator<Item = &Descriptor> {
        self.nodes.iter().map(|node| &node.descriptor)
    }

    /// The workflows it registers, as its worker described them.
    pub fn workflows(&self) -> impl Iterator<Item = &WorkflowDescriptor> {
        self.workflows.iter().map(|workflow| workflow.descriptor())
    }

    /// The panels it registers, as its worker described them.
    pub fn panels(&self) -> &[PanelEntry] {
        &self.panels
    }

    /// The card types it registers, as its worker described them.
    pub fn card_types(&self) -> &[CardType] {
        &self.card_types
    }

    /// The ID of its worker's process, while one runs: none while it waits to be started
    /// again, or once it has stopped. It waits for a run in progress.
    pub fn worker(&self) -> Option<u32> {
        self.worker.pid()
    }

    /// Asks its worker whether it answers, starting it again first if it failed and its pause
    /// is over.
    pub fn ping(&self) -> Result<()> {
        self.worker.ping()
    }

    /// Whether it registers what its manifest provides, `provides`: every node, workflow,
    /// panel and card type it names, whatever the versions, and no other; and no device, as a
    /// module registers none. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying
    /// what differs, in the words of `tetera-ext-abi`'s `Library::check` (ADR-0029, rule 9).
    pub fn check(&self, provides: &Provides) -> Result<()> {
        let registered = Registers {
            nodes: self.nodes().map(|d| d.id.as_ref()).collect(),
            workflows: self.workflows().map(|d| d.id.as_str()).collect(),
            panels: self.panels.iter().map(|p| p.id.as_str()).collect(),
            card_types: self.card_types.iter().map(|c| c.name.as_str()).collect(),
        };
        checked(&self.about.id, &self.entry, &registered, provides)
    }
}

/// Whether the module `entry` of the extension `id`, which registers what `registered` says,
/// registers what its manifest provides, `provides`, as [`Module::check`] says.
pub(crate) fn checked(
    id: &str,
    entry: &str,
    registered: &Registers<'_>,
    provides: &Provides,
) -> Result<()> {
    let none = BTreeSet::new();
    let lists = [
        ("devices", &none, &provides.devices),
        ("nodes", &registered.nodes, &provides.nodes),
        ("workflows", &registered.workflows, &provides.workflows),
        ("panels", &registered.panels, &provides.panels),
        ("card types", &registered.card_types, &provides.card_types),
    ];
    let mut problems = Vec::new();
    for (what, registered, provided) in lists {
        let provided: BTreeSet<&str> = provided.iter().map(String::as_str).collect();
        if *registered != provided {
            problems.push(format!(
                "it registers {what} {:?}, and its manifest provides {:?}",
                Vec::from_iter(registered),
                Vec::from_iter(provided)
            ));
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(Error::invalid_argument(format!(
        "extension `{id}`'s module `{entry}` doesn't register what its manifest provides: {}",
        problems.join("; ")
    )))
}

impl Extension for Module {
    fn about(&self) -> About {
        self.about.clone()
    }

    fn register(&self, r: &mut Registrar) -> Result<()> {
        for node in &self.nodes {
            r.node(node.clone())?;
        }
        for workflow in &self.workflows {
            r.workflow(workflow.clone())?;
        }
        for panel in &self.panels {
            r.panel(panel.clone())?;
        }
        for card in &self.card_types {
            r.card_type(card.clone())?;
        }
        Ok(())
    }
}
