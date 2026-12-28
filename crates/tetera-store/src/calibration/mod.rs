//! The calibration sets (ADR-0039, P3.06): for each camera setup, its masters, darks and a
//! flat, and the colour the ISP applies (P3.07), in versions, the current one and those
//! before it. The masters are files in the data root's `calibration` folder,
//! `calibration\<set>\<version>\`; their index is the record `calibration.sets` in the
//! settings store, written after the files.
//!
//! [`open`] is the assembly's entry point (ADR-0015): the server opens the sets once, at start,
//! and keeps them among the host's services, where the ISP reads them (`tetera-nodes-isp`).
//! Until P3.06, the sets hold nothing, and [`open`] touches no file.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_core::ManualClock;
//! use tetera_ui_api::MemorySettings;
//!
//! let folder = std::env::temp_dir().join("tetera-calibration-doc");
//! let sets = tetera_store::calibration::open(
//!     &folder,
//!     Arc::new(MemorySettings::new()),
//!     Arc::new(ManualClock::default()),
//! )?;
//! assert_eq!(sets.folder(), folder);
//! # Ok::<(), tetera_core::Error>(())
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use tetera_core::{Clock, Result};
use tetera_ui_api::SettingsStore;

/// The instrument's calibration sets: their masters in a folder, their index in the settings
/// store, their times from a clock.
pub struct Calibrations {
    folder: PathBuf,
    settings: Arc<dyn SettingsStore>,
    clock: Arc<dyn Clock>,
}

impl Calibrations {
    /// The folder the masters are kept in: the data root's `calibration`.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The settings store the sets' index is kept in.
    pub fn settings(&self) -> &Arc<dyn SettingsStore> {
        &self.settings
    }

    /// The clock the sets take their times from.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }
}

impl std::fmt::Debug for Calibrations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Calibrations")
            .field("folder", &self.folder)
            .finish_non_exhaustive()
    }
}

/// The calibration sets, their masters in `folder`, their index in `settings`, their times
/// from `clock`: the assembly's entry point, called once, at start.
pub fn open(
    folder: &Path,
    settings: Arc<dyn SettingsStore>,
    clock: Arc<dyn Clock>,
) -> Result<Arc<Calibrations>> {
    Ok(Arc::new(Calibrations {
        folder: folder.to_owned(),
        settings,
        clock,
    }))
}
