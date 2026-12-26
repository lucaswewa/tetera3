//! Python extensions, L2 (P2.11b, ADR-0030): each in an environment uv makes from its
//! `uv.lock`, run by a worker process of its own that speaks P2.11's protocol on its standard
//! input and output, its frames in `tetera-shm`'s mappings; supervised, so that a worker that
//! dies fails its steps and not the server; its nodes, workflows, panels and card types in the
//! host's registries (P2.12b).
//!
//! - **An environment** for each extension, made by uv from its package's `uv.lock` under the
//!   data root's `cache\python`, once: a later start uses it as it is, with no network
//!   ([`environment`]).
//! - **The SDK** is the host's own, carried in this crate and written beside the environments,
//!   so that both ends of the protocol are always of the same version ([`sdk`]).
//! - **A worker** for each extension: the environment's interpreter itself, not its launcher,
//!   so that the process put in its job straight after the spawn is the one that runs Python;
//!   its standard error is the server's log ([`worker`]).
//! - **Supervised:** a call past its time limit ends the worker, a worker that ends fails the
//!   step it was running and is started again by a later step, after a pause that grows on the
//!   clock, and no worker outlives the server ([`supervised`]).
//! - **Its nodes** are proxies in the host's registry, their frames lent through a ring of the
//!   worker's own ([`nodes`], [`frames`]).
//! - **Its workflows** are in the host's registry too, each run on a worker of its own,
//!   started for the run and ended with it; the host answers the workflow's calls to the
//!   instrument as it runs, with the run's own context ([`workflows`], [`calls`]). The
//!   instrument is lent only to a module the host has given the `instrument` permission, its
//!   manifest's ([`Module::permit`]).
//! - **Its panels and card types** are data, which the host checks as it checks its own.
//!
//! [`Python::load`] gives a [`Module`], which [`Module::check`] checks against its manifest's
//! `provides` as `tetera-ext-abi`'s `Library::check` checks a library (ADR-0029, rule 9), and
//! [`Module::permit`] gives its manifest's permissions.

mod calls;
mod channel;
mod environment;
mod frames;
mod log;
mod module;
mod nodes;
mod sdk;
mod settings;
mod supervised;
mod worker;
mod workflows;

pub use module::Module;
pub use settings::Settings;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use supervised::Supervised;
use tetera_core::{Clock, Result, ResultExt};
use tetera_ext_api::About;
use worker::{Description, Launch};
use workflows::PythonWorkflow;

/// Python, for the extensions of one start: their environments, and their workers, which
/// stop with the modules that hold them. The server makes one, and keeps it among the host's
/// services.
pub struct Python {
    /// What the configuration says.
    settings: Settings,
    /// Where each extension's environment is made: the data root's `cache\python`.
    environments: PathBuf,
    /// The time the workers are supervised by.
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for Python {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("Python"))
            .field("settings", &self.settings)
            .field("environments", &self.environments)
            .finish_non_exhaustive()
    }
}

impl Python {
    /// Python as `settings` say, its environments made in `environments`, its workers
    /// supervised on `clock`. It starts nothing until a module is loaded.
    pub fn new(settings: &Settings, environments: &Path, clock: Arc<dyn Clock>) -> Self {
        Self {
            settings: settings.clone(),
            environments: environments.to_path_buf(),
            clock,
        }
    }

    /// Where the environments are made.
    pub fn environments(&self) -> &Path {
        &self.environments
    }

    /// The clock its workers are supervised on.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// The module `entry`, by its dotted name, of the extension `about`, installed in the
    /// folder `package` with its `pyproject.toml` and `uv.lock`: an extension the registrar
    /// installs, which registers the nodes, workflows, panels and card types its worker
    /// describes. Check them against its manifest with [`Module::check`] before installing
    /// it, and give it its manifest's permissions with [`Module::permit`].
    ///
    /// Its environment is made first if it hasn't been, which may take minutes and the
    /// network ([`Settings::environment`]); then its worker is started, and asked what it
    /// describes ([`Settings::start`]). Its workflows have the instrument only once it is given
    /// the `instrument` permission.
    ///
    /// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind), naming the extension and the
    /// module, if the module doesn't import, or describes something the host won't take; of
    /// another kind if its environment can't be made or its worker fails as it starts.
    pub fn load(&self, about: About, package: &Path, entry: &str) -> Result<Module> {
        let id = about.id.clone();
        let made = environment::prepared(
            &self.settings,
            &self.environments,
            &self.clock,
            &id,
            package,
        )
        .with_context(|| format!("extension `{id}`'s environment"))?;
        let sdk = sdk::written(&self.environments)
            .with_context(|| format!("extension `{id}`'s worker"))?;
        let launch = Launch {
            id,
            entry: entry.to_owned(),
            package: package.to_path_buf(),
            environment: made,
            sdk,
        };
        let start = Supervised::start(launch.clone(), &self.settings, self.clock.clone());
        let (supervised, described) = start?;
        let Description {
            nodes,
            workflows,
            panels,
            card_types,
        } = described;
        let module = Module::new(about, entry, Arc::new(supervised), nodes, self.settings.run);
        let permits = module.permits();
        let workflows = (workflows.into_iter())
            .map(|descriptor| {
                let made =
                    PythonWorkflow::new(descriptor, &launch, &self.settings, &self.clock, permits);
                Arc::new(made)
            })
            .collect();
        Ok(module.registering(workflows, panels, card_types))
    }
}

#[cfg(test)]
mod tests;
