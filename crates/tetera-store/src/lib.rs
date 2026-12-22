//! The dataset store (ADR-0010): `tetera-data-api`'s [`Store`], its writer and its reader,
//! each dataset a folder of OME-Zarr v3 with its record and thumbnail, and an index in
//! SQLite.
//!
//! P1.00 made this skeleton, with its entry point, [`open`]; P1.07 fills it.

use std::path::Path;
use std::sync::Arc;
use tetera_core::{Clock, Result};
use tetera_data_api::{MemoryStore, Store};

/// The instrument's datasets, kept in the folder `root`, their times from `clock`: the
/// assembly's entry point (ADR-0015), called once, at start. Until P1.07 fills it,
/// `tetera-data-api`'s [`MemoryStore`], which forgets them when the server stops.
pub fn open(root: &Path, clock: Arc<dyn Clock>) -> Result<Arc<dyn Store>> {
    let _ = root;
    Ok(Arc::new(MemoryStore::new(clock)))
}
