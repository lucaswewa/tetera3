//! The one door through which everything plugs in (plan §4.2, ADR-0013): the [`Registrar`]
//! and its registries for devices, nodes, workflows, panels and card types; the
//! [`Extension`] trait; the API's version and the check of an extension's range against
//! it; and a package's manifest.
//!
//! **Frozen** at the extension API's `1.0.0-alpha.1`, by P0.14 on 2026-12-22, and at its
//! `1.0.0`, for every 1.x, by P2.23 on 2026-12-27 (ADR-0035): what an extension builds
//! against 1.0.0 keeps working through 1.x, which may add to what this crate makes public
//! and keeps what it has. Each change is a phase of its own, run while no phase that uses it
//! is in progress: it bumps that version, and updates every implementation and caller with
//! it (plan §7.5). P4.11 made it `1.1.0` on 2026-12-31, by additions alone (ADR-0047):
//! artifacts in parts, in [`data`], and a category for processing, in [`workflow`].
//!
//! First-party crates register exactly as extensions do. An extension depends on this
//! crate alone: it re-exports the other contracts, as [`core`], [`hal`], [`node`],
//! [`data`], [`ui`], [`job`] and [`workflow`], with `serde`, `serde_json`, `schemars` and
//! `semver`, and gathers what an extension uses most in its [`prelude`].
//!
//! - [`extension`]: the [`Extension`] trait, and [`About`]: who an extension is;
//! - [`registrar`]: the [`Registrar`], which installs an extension whole or not at all;
//! - [`devices`], [`nodes`], [`workflows`], [`panels`] and [`cards`]: what each kind of
//!   thing is, and its registry, each with an example;
//! - [`version`]: the API's version, `1.1.0`, and its range check;
//! - [`manifest`]: a package's manifest, read in two steps.
//!
//! An extension of one workflow, installed, and a second refused for registering it again:
//!
//! ```
//! use std::sync::Arc;
//! use tetera_ext_api::prelude::*;
//!
//! struct Hello {
//!     descriptor: WorkflowDescriptor,
//!     settings: Settings,
//! }
//!
//! impl Hello {
//!     fn new() -> Result<Self> {
//!         let schema = SettingsSchema::new(1, serde_json::json!({"type": "object"}), serde_json::json!({}))?;
//!         let descriptor = WorkflowDescriptor::new("hello", "Hello", Category::Capture, schema.clone())
//!             .blurb("Says hello to the log.");
//!         Ok(Self { descriptor, settings: Settings::new(schema) })
//!     }
//! }
//!
//! impl Workflow for Hello {
//!     fn descriptor(&self) -> &WorkflowDescriptor {
//!         &self.descriptor
//!     }
//!
//!     fn settings(&self) -> &Settings {
//!         &self.settings
//!     }
//!
//!     fn run(&self, ctx: &Context, _: Values) -> Result<JobResult> {
//!         ctx.info("hello");
//!         Ok(JobResult::summary("Said hello"))
//!     }
//! }
//!
//! struct Greetings;
//!
//! impl Extension for Greetings {
//!     fn about(&self) -> About {
//!         About::new("org.example.greetings", "Greetings", Version::new(0, 1, 0))
//!     }
//!
//!     fn register(&self, r: &mut Registrar) -> Result<()> {
//!         r.workflow(Arc::new(Hello::new()?))
//!     }
//! }
//!
//! let mut registrar = Registrar::new();
//! registrar.install(&Greetings)?;
//! let listed = registrar.list();
//! assert_eq!((listed[0].id.as_str(), listed[0].by.as_str()), ("hello", "org.example.greetings"));
//!
//! let again = extension::from_fn(
//!     About::new("org.example.echo", "Echo", Version::new(0, 1, 0)),
//!     |r| r.workflow(Arc::new(Hello::new()?)),
//! );
//! let e = registrar.install(&again).unwrap_err();
//! assert_eq!(
//!     e.message(),
//!     "extension `org.example.echo` is refused: workflow `hello` is \
//!      `org.example.greetings`'s already"
//! );
//! # Ok::<(), tetera_core::Error>(())
//! ```

pub mod cards;
pub mod devices;
pub mod extension;
pub mod manifest;
pub mod nodes;
pub mod panels;
pub mod registrar;
pub mod version;
pub mod workflows;

pub use extension::{About, Extension};
pub use manifest::{Manifest, Permission, Provides};
pub use registrar::{Registered, Registrar, Registry};

/// The core types: times and the clock, cancellation, errors, frames, IDs, geometry and
/// units (`tetera-core`).
pub use tetera_core as core;
/// Datasets, their records, artifacts and card types (`tetera-data-api`).
pub use tetera_data_api as data;
/// The hardware abstraction layer: the camera, stage, illumination and objective traits,
/// and their fakes (`tetera-hal`).
pub use tetera_hal as hal;
/// Jobs, cancellation and the instrument lock (`tetera-job-api`).
pub use tetera_job_api as job;
/// Processing nodes, their ports and values, and recipes (`tetera-node-api`).
pub use tetera_node_api as node;
/// Panels and settings (`tetera-ui-api`).
pub use tetera_ui_api as ui;
/// Workflows, and the context they run with (`tetera-workflow-api`).
pub use tetera_workflow_api as workflow;

/// JSON Schemas, of settings and parameters.
pub use schemars;
/// Versions and ranges.
pub use semver;
/// Serialisation, for an extension's settings and parameters.
pub use serde;
/// JSON values, which settings and parameters are.
pub use serde_json;

/// What an extension uses most, to `use tetera_ext_api::prelude::*`.
pub mod prelude {
    pub use crate::devices::{DeviceDescriptor, DeviceProvider, Setup};
    pub use crate::extension::{self, About, Extension};
    pub use crate::panels::{PanelEntry, PanelPlace};
    pub use crate::registrar::Registrar;
    pub use semver::{Version, VersionReq};
    pub use tetera_core::{
        Cancel, Clock, Error, ErrorKind, Frame, Id, ManualClock, MonoTime, Result, StagePos, Um,
    };
    pub use tetera_data_api::{CardType, DatasetKind, DatasetSpec, FrameRecord, Place};
    pub use tetera_hal::camera::Camera;
    pub use tetera_hal::illumination::Illumination;
    pub use tetera_hal::objective::ObjectiveTurret;
    pub use tetera_hal::stage::Stage;
    pub use tetera_job_api::{JobResult, LockUse, Progress};
    pub use tetera_node_api::{Descriptor as NodeDescriptor, Node, Step};
    pub use tetera_ui_api::{Panel, Settings, SettingsSchema, Values};
    pub use tetera_workflow_api::{
        Category, Context, Device, Devices, Role, Workflow, WorkflowDescriptor, Workflows, parse,
    };
}
