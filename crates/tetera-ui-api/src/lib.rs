//! How a device, a workflow or an extension describes its own panel for the app, and how
//! settings are kept, at layer 1 on `tetera-core` alone (plan §4.2). The decisions are
//! ADR-0011.
//!
//! **Frozen** at the extension API's `1.0.0-alpha.1`, by P0.14 on 2026-12-22, and at its
//! `1.0.0`, for every 1.x, by P2.23 on 2026-12-27 (ADR-0035): a 1.x may add to what this
//! crate makes public, and keeps what it has. Each change is a phase of its own, run while
//! no phase that uses it is in progress: it bumps that version, and updates every
//! implementation and caller with it (plan §7.5).
//!
//! - [`panel`]: panels of groups and elements, as plain data the app draws with no change
//!   for a new device or workflow: numbers with units, limits and steps; whole numbers;
//!   text; toggles; selects; sliders; buttons that invoke an action by name, with its
//!   input; progress; read-only values; help; a camera's small live stream. Their JSON
//!   Schema, [`Panel::schema`], is checked in as `schema/panel.schema.json`, with an example
//!   of every kind of element in `schema/examples/`.
//! - [`condition`]: elements bound to properties by name, and conditions for showing them.
//! - [`text`]: text with emphasis and links, never markup.
//! - [`check`]: what is wrong with a panel, and marking what its Thing lacks.
//! - [`settings`]: owners, their settings' schema, values and versions, and migrations.
//! - [`store`]: the [`SettingsStore`] trait, and [`MemorySettings`] for tests;
//!   [`contract`]: the rules every store keeps.
//!
//! A panel for a camera, with its exposure shown while it isn't automatic:
//!
//! ```
//! use tetera_ui_api::{Button, Condition, Element, Fold, Group, Number, Panel, Toggle};
//!
//! let panel = Panel::new(vec![
//!     Group::section(
//!         "Exposure",
//!         vec![
//!             Toggle::new("auto_exposure", "Automatic").into(),
//!             Element::from(Number::new("exposure_ms", "Exposure").unit("ms").range(0.01, 10_000.0))
//!                 .when(Condition::equals("auto_exposure", false)),
//!             Button::new("auto_expose", "Expose once").secondary().into(),
//!         ],
//!     )
//!     .fold(Fold::Open)
//!     .into(),
//! ]);
//! panel.check()?;
//!
//! let json = serde_json::to_value(&panel).unwrap();
//! assert_eq!(json["elements"][0]["elements"][1]["kind"], "number");
//! assert_eq!(serde_json::from_value::<Panel>(json).unwrap(), panel);
//! # Ok::<(), tetera_core::Error>(())
//! ```

pub mod check;
pub mod condition;
pub mod contract;
pub mod panel;
pub mod settings;
pub mod store;
pub mod text;

#[cfg(test)]
mod roundtrip;

pub use check::{Affordance, AffordanceKind, MAX_DEPTH, MAX_NAME, Problem};
pub use condition::{Binding, Condition};
pub use panel::{
    Button, Choice, Element, Field, Fold, Group, Help, Input, InputStyle, Integer, Kind, Layout,
    Number, Panel, ProgressBar, ProgressPlace, ReadOnly, Select, Slider, Stream, Success,
    TextField, Toggle,
};
pub use settings::{OwnerId, Settings, SettingsSchema, Stored, Values};
pub use store::{MemorySettings, SettingsStore};
pub use text::{RichText, Span};

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn is_false(value: &bool) -> bool {
    !*value
}
