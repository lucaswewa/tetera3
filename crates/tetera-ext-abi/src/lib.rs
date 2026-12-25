//! The Rust ABI, L2 (P2.10, ADR-0029): an extension's library loaded, and the C boundary
//! both sides of it share. One symbol, `tetera_extension`, gives a table of a version both
//! sides check; the host owns every buffer; a panic is caught at the boundary; a library is
//! never unloaded. All the unsafe code on either side of the boundary is in this crate, so
//! that an extension's crate, through `tetera-ext-sdk`, has none of its own.
//!
//! A skeleton until P2.10 (docs/phases/m2.md): [`load`] refuses every library, so that
//! `tetera-ext-host` (P2.09) can call it in the same wave.

use std::path::Path;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::{About, Extension, Registrar};

/// An extension's library, loaded and checked: an extension the registrar installs, which
/// registers what the library provides.
#[derive(Debug)]
pub struct Library {
    /// Who it is, as its package's manifest says.
    about: About,
}

impl Extension for Library {
    fn about(&self) -> About {
        self.about.clone()
    }

    fn register(&self, _r: &mut Registrar) -> Result<()> {
        Ok(())
    }
}

/// The library at `library`, the code of the extension `about` (its package's manifest),
/// loaded and checked against the ABI, as an extension the registrar installs.
/// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind) for every library until
/// P2.10, naming the extension and the library.
pub fn load(about: About, library: &Path) -> Result<Library> {
    Err(Error::invalid_argument(format!(
        "{}'s library {} isn't loaded: Rust extensions are loaded from P2.10",
        about.id,
        library.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::semver::Version;

    #[test]
    fn until_p2_10_every_library_is_refused_naming_it() {
        let about = About::new("org.example.invert", "Invert", Version::new(1, 0, 0));
        let e = load(
            about,
            Path::new(r"C:\ProgramData\Tetera\extensions\invert.dll"),
        )
        .unwrap_err();
        assert!(e.message().contains("org.example.invert"), "{e}");
        assert!(e.message().contains("invert.dll"), "{e}");
    }
}
