//! Python extensions, L2 (P2.11b, ADR-0030): each in an environment uv makes from its
//! `uv.lock`, run by a worker process of its own that speaks P2.11's protocol on its standard
//! input and output, its frames in `tetera-shm`'s mappings; supervised, so that a worker that
//! dies fails its steps and not the server; its nodes, and later its workflows (P2.12b), in
//! the host's registries.
//!
//! A skeleton until P2.11b (docs/phases/m2.md): [`Python::load`] refuses every module, so
//! that `tetera-ext-host` (P2.09) can call it before then.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tetera_ext_api::core::{Clock, Error, Result};
use tetera_ext_api::{About, Extension, Registrar};

/// The server's configuration's `[python]` table: empty until P2.11b, which says there
/// where uv is and which Python it asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {}

/// Python, for the extensions of one start: their environments, and their workers, which
/// stop with it. The server makes one, and keeps it among the host's services.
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
    /// installs, which registers what its worker provides.
    /// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind) for every module
    /// until P2.11b, naming the extension and the module.
    pub fn load(&self, about: About, package: &Path, entry: &str) -> Result<Module> {
        Err(Error::invalid_argument(format!(
            "{}'s module `{entry}` in {} isn't started: Python extensions run from P2.11b",
            about.id,
            package.display()
        )))
    }
}

/// A Python extension's module, its worker started: an extension the registrar installs.
#[derive(Debug)]
pub struct Module {
    /// Who it is, as its package's manifest says.
    about: About,
}

impl Extension for Module {
    fn about(&self) -> About {
        self.about.clone()
    }

    fn register(&self, _r: &mut Registrar) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::ManualClock;
    use tetera_ext_api::semver::Version;

    #[test]
    fn its_table_is_empty_and_refuses_what_it_doesnt_know() {
        let settings: Settings = toml::from_str("").unwrap();
        assert_eq!(settings, Settings::default());
        assert!(toml::from_str::<Settings>("uv = 'uv.exe'\n").is_err());
    }

    #[test]
    fn until_p2_11b_every_module_is_refused_naming_it() {
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let python = Python::new(
            &Settings::default(),
            Path::new(r"D:\data\cache\python"),
            clock,
        );
        assert_eq!(python.environments(), Path::new(r"D:\data\cache\python"));
        let about = About::new("org.example.threshold", "Threshold", Version::new(1, 0, 0));
        let e = (python.load(
            about,
            Path::new(r"D:\data\extensions\threshold"),
            "threshold",
        ))
        .unwrap_err();
        assert!(e.message().contains("org.example.threshold"), "{e}");
        assert!(e.message().contains("`threshold`"), "{e}");
    }
}
