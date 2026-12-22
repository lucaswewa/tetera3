//! The job service (ADR-0012): [`JobService`] and the instrument lock, as `tetera-job-api`
//! defines them, each job on a thread of its own, with its history in SQLite under the data
//! root.
//!
//! P1.00 made this skeleton, with its entry point, [`open`]; P1.06 fills it.

use std::path::Path;
use std::sync::Arc;
use tetera_core::{Clock, Result};
use tetera_job_api::{FakeJobService, JobService};

/// The instrument's job service, its history kept in the folder `root`, its time from
/// `clock`: the assembly's entry point (ADR-0015), called once, at start. Until P1.06 fills
/// it, `tetera-job-api`'s [`FakeJobService`], which keeps its history in memory.
pub fn open(root: &Path, clock: Arc<dyn Clock>) -> Result<Arc<dyn JobService>> {
    let _ = root;
    Ok(Arc::new(FakeJobService::new(clock)))
}
