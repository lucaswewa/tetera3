//! The registry of card types, by name: how the Gallery shows each kind of dataset, and the
//! datasets of one workflow apart.
//!
//! Each kind has a standard card type, named after it ([`CardType::standard`]), which shows
//! its datasets that no registered type shows. So no registered type may have a standard
//! type's name, `capture`, `burst`, `stack`, `scan`, `sequence` or `result`: [`check`] and
//! [`check_name`] refuse one, as the registrar and a manifest's `provides` do.
//!
//! ```
//! use tetera_ext_api::prelude::*;
//!
//! let mut spiral = CardType::standard(DatasetKind::Scan);
//! spiral.name = "example.spiral".into();
//! spiral.title = "Spiral scan".into();
//! spiral.workflow = Some("spiral_scan".into());
//!
//! let mut registrar = Registrar::new();
//! let about = About::new("org.example.spiral", "Spiral", Version::new(0, 1, 0));
//! registrar.install(&extension::from_fn(about, move |r| r.card_type(spiral.clone())))?;
//! assert_eq!(registrar.card_types().get("example.spiral").unwrap().item.title, "Spiral scan");
//! # Ok::<(), tetera_core::Error>(())
//! ```

use crate::registrar::Registry;
use tetera_core::{Error, Result};
use tetera_data_api::{Card, CardType, Dataset, DatasetKind, card_for};

/// The card types, by name.
pub type CardTypeRegistry = Registry<CardType>;

impl Registry<CardType> {
    /// The card `dataset` is shown with: as [`card_for`] picks among these types, the
    /// standard card of its kind if none shows it.
    pub fn card_for(&self, dataset: &Dataset) -> Card {
        let types: Vec<CardType> = self.iter().map(|(_, r)| r.item.clone()).collect();
        card_for(&types, dataset)
    }
}

/// The longest a card type's name may be.
pub const MAX_NAME: usize = 64;

/// Whether `card` may be registered: as [`CardType::check`] has it, and with no standard
/// type's name. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying why not, as
/// `card type "scan": ...`.
pub fn check(card: &CardType) -> Result<()> {
    card.check()?;
    match standard(&card.name) {
        None => Ok(()),
        Some(why) => Err(Error::invalid_argument(format!(
            "card type {:?}: {why}",
            card.name
        ))),
    }
}

/// Whether `name` may be a card type's, as [`check`] has it: a lower-case letter, then
/// lower-case letters, digits, `_`, `-` and `.`, at most [`MAX_NAME`] long, and no standard
/// type's name. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying why not.
pub fn check_name(name: &str) -> Result<()> {
    let good = name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.len() <= MAX_NAME
        && (name.chars())
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.".contains(c));
    if !good {
        return Err(Error::invalid_argument(format!(
            "`{name}` isn't a card type's name: a lower-case letter, then lower-case letters, \
             digits, `_`, `-` and `.`, at most {MAX_NAME} of them"
        )));
    }
    standard(name).map_or(Ok(()), |why| Err(Error::invalid_argument(why)))
}

/// Why `name` may not be registered, if it is a standard card type's.
fn standard(name: &str) -> Option<String> {
    DatasetKind::ALL
        .iter()
        .any(|kind| kind.name() == name)
        .then(|| {
            format!(
                "`{name}` is a standard card type's name, which no registered type may have: \
                 name it for its extension, as `example.{name}`"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::ErrorKind;

    #[test]
    fn a_name_that_passes_here_passes_the_card_types_own_check() {
        for name in [
            "example.spiral",
            "a",
            "tetera.burst-10",
            "x_1",
            "scans",
            "example.scan",
        ] {
            check_name(name).unwrap();
            let mut card = CardType::standard(DatasetKind::Burst);
            card.name = name.into();
            card.check().unwrap_or_else(|e| panic!("{name}: {e}"));
            check(&card).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        for name in ["", "Spiral", "9", "a b", " scan", &"a".repeat(MAX_NAME + 1)] {
            assert!(check_name(name).is_err(), "{name:?}");
            let mut card = CardType::standard(DatasetKind::Burst);
            card.name = name.into();
            assert!(card.check().is_err(), "{name:?}");
            assert!(check(&card).is_err(), "{name:?}");
        }
    }

    #[test]
    fn no_card_type_may_have_a_standard_types_name() {
        for kind in DatasetKind::ALL {
            let name = kind.name();
            let says = format!(
                "`{name}` is a standard card type's name, which no registered type may have: \
                 name it for its extension, as `example.{name}`"
            );
            let e = check_name(name).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert_eq!(e.message(), says);
            // The standard type is a sound card type, and one no registry takes.
            let standard = CardType::standard(kind);
            standard.check().unwrap();
            let e = check(&standard).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert_eq!(e.message(), format!("card type {name:?}: {says}"));
        }
    }
}
