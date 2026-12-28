//! The calibrations' records (ADR-0039): what each of M3's calibrations found, kept in the
//! settings store under an owner of its own, with what it was measured with. Later
//! milestones' workflows read them here, without depending on the workflows that write them.
//!
//! | Module | Its record's owner | Whose |
//! |---|---|---|
//! | [`mapping`] | `calibration.camera_stage_mapping` | P3.02 |
//! | [`stage`] | `calibration.stage` | P3.05 |
//! | [`camera`] | `calibration.camera` | P3.04 |
//! | [`background`] | `calibration.background` | P3.04 |
//!
//! The calibration sets' index, `calibration.sets`, is `tetera-store`'s (P3.06), kept through
//! the same [`Record`].
//!
//! - **A record is written whole,** by its workflow once a run succeeds, with [`save`]; and
//!   nothing else writes it.
//! - **[`load`] takes a record kept in a version it doesn't know as missing,** and one that
//!   doesn't read, and says so in the log: a calibration is quick to run again, so records
//!   aren't migrated. A record whose shape changes takes the next version.
//! - **The app reads a record through the `settings` Thing,** as any owner's settings: its
//!   values are the record's JSON, and each record's rustdoc is its schema there.
//! - **A record says what it was measured with,** its [`Setup`]: one measured with another is
//!   stale, and its readers take it as missing.
//!
//! ```
//! use serde::{Deserialize, Serialize};
//! use tetera_calibration::Record;
//! use tetera_ui_api::MemorySettings;
//!
//! /// What a calibration found.
//! #[derive(Debug, PartialEq, Serialize, Deserialize)]
//! struct Found {
//!     steps_per_um: f64,
//! }
//!
//! impl Record for Found {
//!     const OWNER: &'static str = "calibration.example";
//!     const VERSION: u32 = 1;
//! }
//!
//! let store = MemorySettings::new();
//! assert_eq!(tetera_calibration::load::<Found>(&store)?, None);
//! tetera_calibration::save(&store, &Found { steps_per_um: 0.25 })?;
//! assert_eq!(tetera_calibration::load::<Found>(&store)?, Some(Found { steps_per_um: 0.25 }));
//! assert!(tetera_calibration::forget::<Found>(&store)?);
//! # Ok::<(), tetera_core::Error>(())
//! ```

// Each calibration's record, declared here empty by M3's kickoff, so that each phase owns
// only its own folder (plan §7.3).
pub mod background;
pub mod camera;
pub mod mapping;
pub mod stage;

mod record;
mod setup;

pub use record::{PREFIX, Record, forget, load, owner, save};
pub use setup::Setup;
