//! A package loaded at a start (ADR-0028): its code through its loader, a library through
//! `tetera_ext_abi::load` and a module through `Python::load`, each given its `About` and its
//! `provides` from its manifest, to check the code against, and its permissions, to give the
//! code, and then installed by the registrar.

use crate::installed::Outcome;
use crate::manifest::{Code, Manifest};
use crate::names;
use crate::refusal::Refusal;
use std::any::Any;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use tetera_ext_api::core::{Error, ErrorKind, Result};
use tetera_ext_api::{About, Extension, Permission, Provides, Registrar};
use tetera_ext_python::Python;

/// What loads a package's code: the loaders of `tetera-ext-abi` and `tetera-ext-python`, or a
/// test's. Each is given what the manifest says the extension provides, to check its code
/// against before the registrar installs it, and the permissions its manifest names, to give
/// its code: code not given a permission doesn't have it.
pub(crate) trait Loader {
    /// The library at `library`, a DLL, as the extension `about`, which provides `provides`
    /// and is permitted `permissions`.
    fn library(
        &self,
        about: About,
        provides: &Provides,
        permissions: &[Permission],
        library: &Path,
    ) -> Result<Box<dyn Extension>>;

    /// The module `entry` of the package unpacked in `package`, as the extension `about`,
    /// which provides `provides` and is permitted `permissions`.
    fn module(
        &self,
        about: About,
        provides: &Provides,
        permissions: &[Permission],
        package: &Path,
        entry: &str,
    ) -> Result<Box<dyn Extension>>;
}

/// The loaders of `tetera-ext-abi` and `tetera-ext-python`.
pub(crate) struct Loaders<'a> {
    /// How Python's modules are loaded.
    pub(crate) python: &'a Python,
}

impl Loader for Loaders<'_> {
    fn library(
        &self,
        about: About,
        provides: &Provides,
        permissions: &[Permission],
        library: &Path,
    ) -> Result<Box<dyn Extension>> {
        let mut library = tetera_ext_abi::load(about, library)?;
        // What it registers, against what its manifest provides, before the registrar
        // installs it (ADR-0029, rule 9): a library that describes other than its manifest
        // provides is refused, saying what differs.
        library.check(provides)?;
        // And what its manifest lends it, which its workflows' runs are lent (rule 12): the
        // instrument only with the `instrument` permission.
        library.permit(permissions);
        Ok(Box::new(library))
    }

    fn module(
        &self,
        about: About,
        provides: &Provides,
        permissions: &[Permission],
        package: &Path,
        entry: &str,
    ) -> Result<Box<dyn Extension>> {
        let module = self.python.load(about, package, entry)?;
        // As a library's (ADR-0029, rule 9): a module whose worker describes other nodes than
        // its manifest provides is refused, saying what differs, and its worker stops.
        module.check(provides)?;
        // Its manifest's permissions (ADR-0030, rule 40): its workflows have the instrument
        // only with `instrument`.
        module.permit(permissions);
        Ok(Box::new(module))
    }
}

/// Loads the package of `manifest`, unpacked in `folder`, through `loader`, and installs the
/// extension it gives into `registrar`: the extension, to keep, or what came of it instead.
pub(crate) fn load(
    manifest: &Manifest,
    folder: &Path,
    registrar: &mut Registrar,
    loader: &dyn Loader,
) -> std::result::Result<Box<dyn Extension>, Outcome> {
    let about = manifest.about();
    let provides = &manifest.extension.provides;
    let permissions = &manifest.extension.permissions;
    let loaded = panic::catch_unwind(AssertUnwindSafe(|| match &manifest.code {
        Code::Rust { library } => loader.library(
            about.clone(),
            provides,
            permissions,
            &names::local(folder, library),
        ),
        Code::Python { entry, .. } => {
            loader.module(about.clone(), provides, permissions, folder, entry)
        }
    }));
    let extension = match loaded {
        Ok(Ok(extension)) => extension,
        Ok(Err(e)) => return Err(outcome(&e)),
        Err(panic) => {
            return Err(Outcome::Failed(format!(
                "its loader panicked: {}",
                panicked(panic.as_ref())
            )));
        }
    };
    let said = extension.about();
    if said.id != about.id || said.version != about.version {
        return Err(Outcome::Refused {
            by: None,
            why: format!("its code says it is {said}, and its manifest {about}"),
        });
    }
    registrar
        .install(extension.as_ref())
        .map_err(|e| outcome(&e))?;
    Ok(extension)
}

/// What an error makes of a package: refused, if it is of kind `InvalidArgument`, naming the
/// guard if a package's refusal is its source; otherwise failed.
fn outcome(e: &Error) -> Outcome {
    if e.kind() == ErrorKind::InvalidArgument {
        Outcome::Refused {
            by: Refusal::of(e).map(|r| r.guard),
            why: e.to_string(),
        }
    } else {
        Outcome::Failed(e.to_string())
    }
}

/// What a panic said.
fn panicked(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "something other than text".to_owned()
    }
}
