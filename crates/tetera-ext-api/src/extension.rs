//! The [`Extension`] trait, and [`About`]: who an extension is.

use crate::registrar::Registrar;
use crate::version;
use schemars::JsonSchema;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::fmt;
use tetera_core::{Error, Result};

/// The longest an extension's ID may be.
pub const MAX_ID: usize = 100;

/// Something that plugs into Tetera: a first-party crate, or an extension of anyone's. It
/// registers what it provides, each with its [`Registrar`], and is installed whole or not
/// at all.
///
/// ```
/// use std::sync::Arc;
/// use tetera_ext_api::prelude::*;
///
/// struct Cards;
///
/// impl Extension for Cards {
///     fn about(&self) -> About {
///         About::new("org.example.cards", "Example cards", Version::new(0, 1, 0))
///     }
///
///     fn register(&self, r: &mut Registrar) -> Result<()> {
///         let mut card = CardType::standard(DatasetKind::Scan);
///         card.name = "example.scan".into();
///         r.card_type(card)
///     }
/// }
///
/// let mut registrar = Registrar::new();
/// registrar.install(&Cards)?;
/// assert_eq!(registrar.card_types().get("example.scan").unwrap().by, "org.example.cards");
/// # Ok::<(), tetera_core::Error>(())
/// ```
pub trait Extension: Send + Sync {
    /// Who it is, and the versions of the extension API it works with.
    fn about(&self) -> About;

    /// Registers each thing it provides with `r`: its devices, nodes, workflows, panels and
    /// card types. An error, from it or from any registration, refuses the whole extension,
    /// and nothing of it is kept.
    fn register(&self, r: &mut Registrar) -> Result<()>;
}

/// Who an extension is: its ID, its name for people, its version, and the versions of the
/// extension API it works with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct About {
    /// Its ID, which no other extension has: reverse DNS in lower case, as
    /// `org.example.invert`. First-party crates are `tetera.<name>`.
    pub id: String,
    /// Its name, for people.
    pub name: String,
    /// Its version.
    #[schemars(with = "String")]
    pub version: Version,
    /// The versions of the extension API it works with.
    #[schemars(with = "String")]
    pub extension_api: VersionReq,
}

impl About {
    /// The extension `id`, named `name`, at `version`, built against this API: it asks for
    /// [`version::compatible`].
    pub fn new(id: impl Into<String>, name: impl Into<String>, version: Version) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version,
            extension_api: version::compatible(),
        }
    }

    /// The same, asking for the extension API `range`.
    pub fn needs(mut self, range: VersionReq) -> Self {
        self.extension_api = range;
        self
    }

    /// Whether it may be installed: its ID one, its name not empty, and this API in its
    /// range. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying why not.
    pub fn check(&self) -> Result<()> {
        check_id(&self.id)?;
        if self.name.trim().is_empty() {
            return Err(Error::invalid_argument(format!(
                "extension `{}` has no name",
                self.id
            )));
        }
        version::check(&self.extension_api).map_err(|e| {
            Error::invalid_argument(format!("extension `{}`: {}", self.id, e.message()))
        })
    }
}

impl fmt::Display for About {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}` {}", self.id, self.version)
    }
}

/// Whether `id` may be an extension's: reverse DNS in lower case, two labels or more, each
/// of letters, digits and hyphens, neither starting nor ending with a hyphen, at most
/// [`MAX_ID`] long. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying why not.
pub fn check_id(id: &str) -> Result<()> {
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    if id.len() > MAX_ID {
        return Err(Error::invalid_argument(format!(
            "an extension's ID is at most {MAX_ID} characters, and `{id}` has {}",
            id.len()
        )));
    }
    if !id.contains('.') || !id.split('.').all(label) {
        return Err(Error::invalid_argument(format!(
            "`{id}` isn't an extension's ID: reverse DNS in lower case, such as \
             `org.example.invert`"
        )));
    }
    Ok(())
}

/// An extension made of `register`, a function, with `about`: as a first-party crate's
/// `register(r)` is installed.
pub fn from_fn<F>(about: About, register: F) -> impl Extension
where
    F: Fn(&mut Registrar) -> Result<()> + Send + Sync,
{
    FromFn { about, register }
}

struct FromFn<F> {
    about: About,
    register: F,
}

impl<F> Extension for FromFn<F>
where
    F: Fn(&mut Registrar) -> Result<()> + Send + Sync,
{
    fn about(&self) -> About {
        self.about.clone()
    }

    fn register(&self, r: &mut Registrar) -> Result<()> {
        (self.register)(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_reverse_dns_in_lower_case() {
        for good in [
            "org.example.invert",
            "tetera.capture",
            "tetera.sim-camera",
            "a.b",
        ] {
            check_id(good).unwrap_or_else(|e| panic!("{good}: {e}"));
        }
        let long = format!("org.{}", "a".repeat(MAX_ID));
        for bad in [
            "invert",
            "Org.example",
            "org..example",
            "org.-example",
            "org.example-",
            "org.ex_ample",
            "",
            &long,
        ] {
            assert!(check_id(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn about_refuses_a_range_without_this_api_naming_both_versions() {
        let about = About::new("org.example.old", "Old", Version::new(0, 3, 0))
            .needs(VersionReq::parse("^0.9").unwrap());
        let e = about.check().unwrap_err();
        assert_eq!(
            e.message(),
            "extension `org.example.old`: it needs the extension API ^0.9, and this Tetera \
             offers 1.0.0-alpha.2"
        );
        About::new("org.example.new", "New", Version::new(0, 1, 0))
            .check()
            .unwrap();
        let unnamed = About::new("org.example.new", " ", Version::new(0, 1, 0));
        assert!(
            unnamed
                .check()
                .unwrap_err()
                .message()
                .contains("has no name")
        );
    }
}
