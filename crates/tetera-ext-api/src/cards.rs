//! The registry of card types, by name: how the Gallery shows each kind of dataset, and the
//! datasets of one workflow apart.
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
use tetera_data_api::{Card, CardType, Dataset, card_for};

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

/// Whether `name` may be a card type's, as [`CardType::check`] has it: a lower-case
/// letter, then lower-case letters, digits, `_`, `-` and `.`, at most [`MAX_NAME`] long.
/// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying why not.
pub fn check_name(name: &str) -> Result<()> {
    let good = name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.len() <= MAX_NAME
        && (name.chars())
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.".contains(c));
    if good {
        return Ok(());
    }
    Err(Error::invalid_argument(format!(
        "`{name}` isn't a card type's name: a lower-case letter, then lower-case letters, \
         digits, `_`, `-` and `.`, at most {MAX_NAME} of them"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_data_api::DatasetKind;

    #[test]
    fn a_name_that_passes_here_passes_the_card_types_own_check() {
        for name in ["example.spiral", "a", "tetera.burst-10", "x_1"] {
            check_name(name).unwrap();
            let mut card = CardType::standard(DatasetKind::Burst);
            card.name = name.into();
            card.check().unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        for name in ["", "Spiral", "9", "a b", &"a".repeat(MAX_NAME + 1)] {
            assert!(check_name(name).is_err(), "{name:?}");
            let mut card = CardType::standard(DatasetKind::Burst);
            card.name = name.into();
            assert!(card.check().is_err(), "{name:?}");
        }
    }
}
