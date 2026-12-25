//! A Python extension's module, its worker started: the extension the registrar installs.

use crate::nodes::Proxy;
use crate::supervised::Supervised;
use crate::worker::Described;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Error, Result};
use tetera_ext_api::{About, Extension, Provides, Registrar};
use tetera_node_api::Descriptor;

/// A Python extension's module, its worker started: an extension the registrar installs,
/// which registers the nodes its worker described, each a proxy that runs in the worker.
/// Its worker stops when it drops, and with it whatever the worker started.
pub struct Module {
    /// Who it is, as its package's manifest says.
    about: About,
    /// Its module's dotted name.
    entry: String,
    /// Its worker.
    worker: Arc<Supervised>,
    /// Its nodes.
    nodes: Vec<Arc<Proxy>>,
}

impl fmt::Debug for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let nodes = Vec::from_iter(self.nodes.iter().map(|n| n.descriptor.id.as_ref()));
        (f.debug_struct("Module"))
            .field("about", &self.about)
            .field("entry", &self.entry)
            .field("nodes", &nodes)
            .field("worker", &self.worker.pid())
            .finish()
    }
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
        }
    }

    /// Its module's dotted name.
    pub fn entry(&self) -> &str {
        &self.entry
    }

    /// The nodes it registers, as its worker described them.
    pub fn nodes(&self) -> impl Iterator<Item = &Descriptor> {
        self.nodes.iter().map(|node| &node.descriptor)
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

    /// Whether it registers what its manifest provides, `provides`: every node it names,
    /// whatever the versions, and no other; and nothing else, as a module registers nodes
    /// alone. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying what differs, in
    /// the words of `tetera-ext-abi`'s `Library::check` (ADR-0029, rule 9).
    pub fn check(&self, provides: &Provides) -> Result<()> {
        let registered = self.nodes().map(|d| d.id.as_ref()).collect();
        checked(&self.about.id, &self.entry, &registered, provides)
    }
}

/// Whether the module `entry` of the extension `id`, which registers the nodes `registered`,
/// registers what its manifest provides, `provides`, as [`Module::check`] says.
pub(crate) fn checked(
    id: &str,
    entry: &str,
    registered: &BTreeSet<&str>,
    provides: &Provides,
) -> Result<()> {
    let none = BTreeSet::new();
    let lists = [
        ("devices", &none, &provides.devices),
        ("nodes", registered, &provides.nodes),
        ("workflows", &none, &provides.workflows),
        ("panels", &none, &provides.panels),
        ("card types", &none, &provides.card_types),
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
        Ok(())
    }
}
