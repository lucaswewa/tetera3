//! Packages, L3 (plan §4.2, P2.09, ADR-0028): a `.tetx`, a ZIP that a stranger made, read and
//! checked under guards before a byte of it is written; installed in the data root's
//! `extensions` folder, each change done at the next start; and at each start, every package
//! installed loaded into the registrar as an extension, after the extensions built into the
//! server: a Rust library through `tetera-ext-abi`, a Python module through
//! `tetera-ext-python`. One that is refused or fails is kept with why, and the server starts
//! all the same.
//!
//! The package's `manifest.toml` holds `tetera-ext-api`'s `Manifest` in its `[extension]`
//! table, unchanged, and the host's own tables for its code beside it: `[rust]` or
//! `[python]`.
//!
//! A skeleton until P2.09 (docs/phases/m2.md): [`load`] finds nothing installed.

use serde::Deserialize;
use std::path::Path;
use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_ext_python::Python;

/// The server's configuration's `[extensions]` table: empty until P2.09.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {}

/// What came of the packages installed, at this start: what the `extensions` Thing serves
/// (P2.14). The server keeps it among the host's services.
#[derive(Debug, Default)]
pub struct Extensions {}

impl Extensions {
    /// How many packages are installed: none until P2.09.
    pub fn installed(&self) -> usize {
        0
    }
}

/// Loads the packages installed in `folder`, the data root's `extensions`, as `settings`
/// say, into `registrar`, after the extensions built into the server and before the
/// pipeline's engine takes the nodes: a Rust library through `tetera_ext_abi::load`, a
/// Python module through `python`. What came of each, refused, failed or loaded, is what
/// it returns; a package that can't be loaded never stops the server.
pub fn load(
    _settings: &Settings,
    _folder: &Path,
    _python: &Python,
    _registrar: &mut Registrar,
) -> Result<Arc<Extensions>> {
    Ok(Arc::new(Extensions::default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::{Clock, ManualClock};

    #[test]
    fn its_table_is_empty_and_refuses_what_it_doesnt_know() {
        let settings: Settings = toml::from_str("").unwrap();
        assert_eq!(settings, Settings::default());
        assert!(toml::from_str::<Settings>("folder = 'x'\n").is_err());
    }

    #[test]
    fn until_p2_09_nothing_is_installed_and_nothing_is_registered() {
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let python = Python::new(
            &tetera_ext_python::Settings::default(),
            Path::new("py"),
            clock,
        );
        let mut registrar = Registrar::new();
        let folder = Path::new(r"D:\data\extensions");
        let extensions = load(&Settings::default(), folder, &python, &mut registrar).unwrap();
        assert_eq!(extensions.installed(), 0);
        assert!(registrar.extensions().is_empty());
    }
}
