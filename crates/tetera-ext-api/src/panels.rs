//! Panels, and their registry: a panel an extension adds to the app, beyond its devices'
//! and workflows' own, with where the app shows it and the Thing it binds.
//!
//! ```
//! use tetera_ext_api::prelude::*;
//! use tetera_ext_api::panels::{PanelEntry, PanelPlace};
//! use tetera_ext_api::ui::{Number, Toggle};
//!
//! let panel = Panel::new(vec![
//!     Toggle::new("enabled", "Simulate").into(),
//!     Number::new("noise", "Noise").range(0.0, 1.0).into(),
//! ]);
//! let entry = PanelEntry::new("sim.settings", "Simulation", PanelPlace::Settings, "simulation", panel);
//!
//! let mut registrar = Registrar::new();
//! let about = About::new("tetera.sim", "Simulation", Version::new(1, 0, 0));
//! registrar.install(&extension::from_fn(about, move |r| r.panel(entry.clone())))?;
//! let shown = registrar.panels().at(PanelPlace::Settings);
//! assert_eq!(shown[0].item.thing, "simulation");
//! # Ok::<(), tetera_core::Error>(())
//! ```

use crate::registrar::{Registered, Registry};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::{Error, Result};
use tetera_ui_api::Panel;

/// The longest a panel's ID may be.
pub const MAX_ID: usize = 64;

/// Where the app shows a panel: a 1.x may add a place.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PanelPlace {
    /// A tab of its own, after the app's.
    Tab,
    /// A section of the Settings tab.
    Settings,
    /// Beside the live image, in the View tab.
    View,
}

/// A panel an extension adds to the app: its ID, its title, where it is shown, the Thing
/// its elements bind, and the panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct PanelEntry {
    /// Its ID, which no other panel has: a lower-case letter, then lower-case letters,
    /// digits, `_`, `-` and `.`, as `sim.settings`.
    pub id: String,
    /// What the app calls it.
    pub title: String,
    /// Where the app shows it.
    pub place: PanelPlace,
    /// The Thing whose properties and actions its elements bind, unless they name another.
    pub thing: String,
    /// The panel.
    pub panel: Panel,
}

impl PanelEntry {
    /// The panel `id`, titled `title`, shown at `place`, binding `thing`.
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        place: PanelPlace,
        thing: impl Into<String>,
        panel: Panel,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            place,
            thing: thing.into(),
            panel,
        }
    }

    /// Everything wrong with it, each as `<field>: <why>`: an ID that isn't one, an empty
    /// title or Thing, and the panel's problems.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Err(e) = check_id(&self.id) {
            out.push(format!("id: {}", e.message()));
        }
        if self.title.trim().is_empty() {
            out.push("title: it is empty".to_owned());
        }
        if self.thing.trim().is_empty() {
            out.push("thing: it is empty: name the Thing it binds".to_owned());
        }
        for problem in self.panel.problems() {
            out.push(format!("panel: {problem}"));
        }
        out
    }

    /// Refuses it, as [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind), if it has any
    /// problem: the error names every one, joined by `; `.
    pub fn check(&self) -> Result<()> {
        let problems = self.problems();
        if problems.is_empty() {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "panel `{}`: {}",
            self.id,
            problems.join("; ")
        )))
    }
}

/// Whether `id` may be a panel's: a lower-case ASCII letter, then lower-case letters,
/// digits, `_`, `-` and `.`, at most [`MAX_ID`] long.
/// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying why not.
pub fn check_id(id: &str) -> Result<()> {
    let good = id.starts_with(|c: char| c.is_ascii_lowercase())
        && id.len() <= MAX_ID
        && (id.chars()).all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.".contains(c));
    if good {
        return Ok(());
    }
    Err(Error::invalid_argument(format!(
        "`{id}` isn't a panel's ID: a lower-case letter, then lower-case letters, digits, \
         `_`, `-` and `.`, at most {MAX_ID} of them"
    )))
}

/// The panels, by ID.
pub type PanelRegistry = Registry<PanelEntry>;

impl Registry<PanelEntry> {
    /// Every panel shown at `place`, by ID.
    pub fn at(&self, place: PanelPlace) -> Vec<&Registered<PanelEntry>> {
        (self.iter())
            .map(|(_, r)| r)
            .filter(|r| r.item.place == place)
            .collect()
    }
}
