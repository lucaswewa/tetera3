//! The registry of workflows, by ID: the [`Workflows`] a run finds others in, and the
//! workflows a host makes Things of.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_ext_api::prelude::*;
//!
//! struct Home {
//!     descriptor: WorkflowDescriptor,
//!     settings: Settings,
//! }
//!
//! impl Workflow for Home {
//!     fn descriptor(&self) -> &WorkflowDescriptor {
//!         &self.descriptor
//!     }
//!
//!     fn settings(&self) -> &Settings {
//!         &self.settings
//!     }
//!
//!     fn run(&self, ctx: &Context, _: Values) -> Result<JobResult> {
//!         ctx.stage()?.home()?;
//!         Ok(JobResult::summary("Homed"))
//!     }
//! }
//!
//! let schema = SettingsSchema::new(1, serde_json::json!({"type": "object"}), serde_json::json!({}))?;
//! let descriptor = WorkflowDescriptor::new("home", "Home", Category::Calibration, schema.clone())
//!     .blurb("Homes the stage.");
//! let home: Arc<dyn Workflow> = Arc::new(Home { descriptor, settings: Settings::new(schema) });
//!
//! let mut registrar = Registrar::new();
//! let about = About::new("org.example.home", "Home", Version::new(0, 1, 0));
//! registrar.install(&extension::from_fn(about, move |r| r.workflow(home.clone())))?;
//!
//! // The registry is where one run finds another.
//! let workflows: Arc<dyn Workflows> = Arc::new(registrar.workflows().clone());
//! assert_eq!(workflows.find("home").unwrap().descriptor().name, "Home");
//! assert!(workflows.find("away").is_none());
//! # Ok::<(), tetera_core::Error>(())
//! ```

use crate::registrar::Registry;
use std::sync::Arc;
use tetera_workflow_api::{Workflow, Workflows};

/// The workflows, by ID.
pub type WorkflowRegistry = Registry<Arc<dyn Workflow>>;

impl Workflows for Registry<Arc<dyn Workflow>> {
    fn find(&self, id: &str) -> Option<Arc<dyn Workflow>> {
        self.get(id).map(|r| r.item.clone())
    }
}
