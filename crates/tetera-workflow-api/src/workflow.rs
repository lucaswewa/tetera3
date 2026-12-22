//! The [`Workflow`] trait, the [`Workflows`] a run finds others in, and the [`check`] a
//! registry makes of each as it registers.

use crate::context::Context;
use crate::descriptor::WorkflowDescriptor;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::sync::Arc;
use tetera_core::{Error, Result};
use tetera_job_api::JobResult;
use tetera_ui_api::{Settings, Values};

/// A program that drives the instrument: a capture, a scan, a calibration, an autofocus.
///
/// Its host runs it as a job, through [`submit`](crate::submit), or within another's run,
/// through [`Context::run`]: either way with its settings checked first, by
/// [`Workflow::settings`] and then by [`Workflow::check`], and its outcome judged as
/// [`run`](crate::run) says.
///
/// A workflow written in Rust usually has its settings as a type, read with
/// [`Settings::typed`] and [`parse`]:
///
/// ```
/// use serde::{Deserialize, Serialize};
/// use tetera_core::Result;
/// use tetera_job_api::{JobResult, Progress};
/// use tetera_ui_api::{Number, Panel, Settings, Values};
/// use tetera_workflow_api::{Category, Context, Workflow, WorkflowDescriptor, parse};
///
/// #[derive(Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
/// struct Wait {
///     /// How long to wait, in s.
///     seconds: f64,
/// }
///
/// struct Pause {
///     descriptor: WorkflowDescriptor,
///     settings: Settings,
/// }
///
/// impl Pause {
///     fn new() -> Result<Self> {
///         let settings = Settings::typed::<Wait>(1)?;
///         let descriptor = WorkflowDescriptor::new(
///             "pause",
///             "Pause",
///             Category::Capture,
///             settings.schema().clone(),
///         )
///         .blurb("Waits, doing nothing.")
///         .panel(Panel::new(vec![Number::new("seconds", "Wait").unit("s").into()]));
///         Ok(Self { descriptor, settings })
///     }
/// }
///
/// impl Workflow for Pause {
///     fn descriptor(&self) -> &WorkflowDescriptor {
///         &self.descriptor
///     }
///
///     fn settings(&self) -> &Settings {
///         &self.settings
///     }
///
///     fn check(&self, settings: &Values) -> Result<()> {
///         let wait: Wait = parse(settings.clone())?;
///         if wait.seconds < 0.0 {
///             return Err(tetera_core::Error::invalid_argument("seconds: it is below 0"));
///         }
///         Ok(())
///     }
///
///     fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
///         let wait: Wait = parse(settings)?;
///         ctx.progress(Progress::new("Waiting"));
///         ctx.sleep(std::time::Duration::from_secs_f64(wait.seconds))?;
///         Ok(JobResult::summary("Waited"))
///     }
/// }
///
/// tetera_workflow_api::workflow::check(&Pause::new()?)?;
/// # Ok::<(), tetera_core::Error>(())
/// ```
pub trait Workflow: Send + Sync {
    /// What it is: the same each time it is asked.
    fn descriptor(&self) -> &WorkflowDescriptor;

    /// How its settings are read and written: the schema its descriptor shows, with a
    /// migration from each older version, and their check.
    fn settings(&self) -> &Settings;

    /// Its own check of settings that its schema allows, before any run: each problem as
    /// `<setting>: <why>`, joined by `; `, as
    /// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind). None, unless it has one.
    fn check(&self, settings: &Values) -> Result<()> {
        let _ = settings;
        Ok(())
    }

    /// Runs it with `settings`, which have passed both checks, until it is done, fails, or
    /// is cancelled: its devices, frames, datasets, progress, cancel and lock are `ctx`'s.
    ///
    /// It checks for its cancel between steps, with [`Context::check`], and gives back the
    /// error of a wait that was cancelled. A run told of its cancel that then says all is
    /// well counts as cancelled all the same; one that says it was cancelled when it wasn't
    /// has failed.
    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult>;
}

/// The workflows a host has, by ID: where a run finds another to run within it. The
/// registry of `tetera-ext-api` is one.
pub trait Workflows: Send + Sync {
    /// The workflow `id`, if there is one.
    fn find(&self, id: &str) -> Option<Arc<dyn Workflow>>;
}

impl Workflows for [Arc<dyn Workflow>] {
    fn find(&self, id: &str) -> Option<Arc<dyn Workflow>> {
        self.iter().find(|w| w.descriptor().id == id).cloned()
    }
}

impl Workflows for Vec<Arc<dyn Workflow>> {
    fn find(&self, id: &str) -> Option<Arc<dyn Workflow>> {
        self.as_slice().find(id)
    }
}

impl Workflows for BTreeMap<String, Arc<dyn Workflow>> {
    fn find(&self, id: &str) -> Option<Arc<dyn Workflow>> {
        self.get(id).cloned()
    }
}

/// Whether `workflow` may be registered: its descriptor passes
/// [`WorkflowDescriptor::check`], [`Workflow::settings`] reads by the schema its
/// descriptor shows, there is a migration from each of their older versions, as
/// [`Settings::check_migrations`] says, and their values can be checked, as
/// [`Settings::check_schema`] says. The descriptor's refusal is
/// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind); a mismatch, a gap in the
/// migrations, or a schema that can't be checked,
/// [`ErrorKind::Internal`](tetera_core::ErrorKind), as its author's mistake.
pub fn check(workflow: &dyn Workflow) -> Result<()> {
    let descriptor = workflow.descriptor();
    descriptor.check()?;
    let settings = workflow.settings();
    if settings.schema() != &descriptor.settings {
        return Err(Error::internal(format!(
            "workflow `{}`: its settings aren't read by the schema its descriptor shows",
            descriptor.id
        )));
    }
    settings
        .check_migrations()
        .and_then(|()| settings.check_schema())
        .map_err(|e| e.context(format!("workflow `{}`", descriptor.id)))
}

/// `settings` read as a `T`, as a workflow with typed settings reads them:
/// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind), saying what doesn't fit, if
/// they aren't one.
pub fn parse<T: DeserializeOwned>(settings: Values) -> Result<T> {
    serde_json::from_value(serde_json::Value::Object(settings))
        .map_err(|e| Error::invalid_argument(format!("the settings don't parse: {e}")))
}
