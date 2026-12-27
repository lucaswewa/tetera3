//! Workflows: programs that drive the instrument, through a context of its devices, frames,
//! datasets, progress, cancellation, the lock, settings, the clock and the log (ADR-0014).
//!
//! **Frozen** at the extension API's `1.0.0-alpha.1`, by P0.14 on 2026-12-22, and at its
//! `1.0.0`, for every 1.x, by P2.23 on 2026-12-27 (ADR-0035): a 1.x may add to what this
//! crate makes public, as a role with its kind of device, or a workflow's category, and
//! keeps what it has. Each change is a phase of its own, run while no phase that uses it
//! is in progress: it bumps that version, and updates every implementation and caller with
//! it (plan §7.5).
//!
//! - [`descriptor`]: what a workflow is: its ID, name, blurb and category, whether it holds
//!   the lock, and its settings' schema and panel;
//! - [`workflow`]: the [`Workflow`] trait, the [`Workflows`] a run finds others in, and the
//!   [`check`](workflow::check) a registry makes of each;
//! - [`instrument`]: what a workflow runs on, as its host gives it: the devices by role as
//!   HAL traits, the preview's [`FrameSource`], the store, the settings, the [`Log`];
//! - [`context`]: the [`Context`] a run has, whose blocking calls keep ADR-0008's rules, and
//!   through which one workflow runs another, as part of the same job;
//! - [`run`]: a run's settings, checked before it is queued, and its outcome, judged when
//!   it ends;
//! - [`record`]: a frame's [`FrameRecord`](tetera_data_api::FrameRecord), from the devices
//!   as they are;
//! - [`fake`]: [`FakeFrames`](fake::FakeFrames), [`MemoryLog`](fake::MemoryLog), and
//!   [`FakeInstrument`](fake::FakeInstrument), an instrument of fakes for testing workflows;
//! - [`contract`]: the suite every [`FrameSource`] must pass, each check with a source
//!   flawed on purpose that fails it.
//!
//! A workflow that says where the stage is, run as a job on an instrument of fakes:
//!
//! ```
//! use std::sync::Arc;
//! use tetera_core::Result;
//! use tetera_job_api::{JobResult, JobState};
//! use tetera_ui_api::{Settings, SettingsSchema, Values};
//! use tetera_workflow_api::fake::FakeInstrument;
//! use tetera_workflow_api::{Category, Context, Workflow, WorkflowDescriptor};
//!
//! struct Where {
//!     descriptor: WorkflowDescriptor,
//!     settings: Settings,
//! }
//!
//! impl Workflow for Where {
//!     fn descriptor(&self) -> &WorkflowDescriptor {
//!         &self.descriptor
//!     }
//!
//!     fn settings(&self) -> &Settings {
//!         &self.settings
//!     }
//!
//!     fn run(&self, ctx: &Context, _settings: Values) -> Result<JobResult> {
//!         let at = ctx.stage()?.reading()?.position;
//!         ctx.info(format!("the stage is at {at:?}"));
//!         let output = serde_json::to_value(at).unwrap();
//!         Ok(JobResult::summary("Found the stage").with_output(output))
//!     }
//! }
//!
//! let schema = SettingsSchema::new(1, serde_json::json!({"type": "object"}), serde_json::json!({}))?;
//! let descriptor = WorkflowDescriptor::new("where", "Where", Category::Calibration, schema.clone())
//!     .blurb("Says where the stage is.");
//! let workflow = Where { descriptor, settings: Settings::new(schema) };
//! tetera_workflow_api::workflow::check(&workflow)?;
//!
//! let bench = FakeInstrument::new();
//! bench.add(Arc::new(workflow));
//! let job = bench.run(bench.request("where"))?;
//! assert_eq!(job.state, JobState::Succeeded);
//! assert_eq!(bench.log.messages().len(), 1);
//! # Ok::<(), tetera_core::Error>(())
//! ```

pub mod context;
pub mod contract;
pub mod descriptor;
pub mod fake;
pub mod instrument;
pub mod record;
pub mod run;
pub mod workflow;

pub use context::Context;
pub use descriptor::{Category, MAX_ID, WorkflowDescriptor};
pub use instrument::{Device, Devices, FrameSource, Instrument, Level, Log, LogEntry, Role};
pub use run::{Request, job, prepare, submit};
pub use workflow::{Workflow, Workflows, parse};
