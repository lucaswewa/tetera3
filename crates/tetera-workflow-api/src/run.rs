//! How a workflow is run: its settings checked before it is queued, and its outcome judged
//! when it ends, as a job of its own ([`submit`]) or within another's run
//! ([`Context::run`]).
//!
//! **Its settings** are those kept for it, overlaid with any it is given, checked as
//! writing them would check them, then by the workflow's own [`Workflow::check`]. Settings
//! that don't pass are refused before any job is queued or run started.
//!
//! **Its outcome**, beside what a job's record makes of it (ADR-0012):
//!
//! - a run told of its cancel that then says all is well counts as **cancelled**: it
//!   stopped, whatever it says;
//! - a run that says it was cancelled, when it wasn't, has **failed**, as
//!   [`ErrorKind::Internal`]: it passed on a cancel that wasn't its own;
//! - a run that panics has **failed**, as [`ErrorKind::Internal`], saying what it said: so a
//!   run within another gives its panic back as an error, and the outer run goes on.

use crate::context::Context;
use crate::instrument::Instrument;
use crate::workflow::Workflow;
use std::any::Any;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, MutexGuard, PoisonError};
use tetera_core::{Error, ErrorKind, Id, Result};
use tetera_data_api::Project;
use tetera_job_api::{Job, JobResult, JobService, JobSpec, Work};
use tetera_ui_api::{OwnerId, SettingsStore, Stored, Values};

/// A run of a workflow as a job of its own: which workflow, with which settings, into which
/// project, for whom.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Request {
    /// The workflow, by ID.
    pub workflow: String,
    /// Settings in place of those kept for it, by name: none, to run it as it is set.
    pub settings: Values,
    /// The project its datasets are written into.
    pub project: Id<Project>,
    /// Who it runs for, as the job's owner: `app`, or a script's name.
    pub owner: String,
    /// What the job is called, for people: the workflow's name, unless this says otherwise.
    pub title: Option<String>,
}

impl Request {
    /// A run of the workflow `id`, as it is set, into `project`, for `owner`.
    pub fn new(id: impl Into<String>, project: Id<Project>, owner: impl Into<String>) -> Self {
        Self {
            workflow: id.into(),
            settings: Values::new(),
            project,
            owner: owner.into(),
            title: None,
        }
    }

    /// The same, with `settings` in place of those kept.
    pub fn with_settings(mut self, settings: Values) -> Self {
        self.settings = settings;
        self
    }

    /// The same, its job called `title`.
    pub fn titled(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }
}

/// The job that runs `request` on `instrument`: its spec, with the workflow's ID as its
/// kind and the lock as its descriptor says, and its work. Refused, before anything is
/// queued, as [`ErrorKind::NotFound`] if there is no such workflow, and as
/// [`ErrorKind::InvalidArgument`] if its settings don't pass its checks.
pub fn job(instrument: &Instrument, request: Request) -> Result<(JobSpec, Work)> {
    let Request {
        workflow: id,
        settings,
        project,
        owner,
        title,
    } = request;
    let workflow = (instrument.workflows.find(&id))
        .ok_or_else(|| Error::not_found(format!("no workflow `{id}` is registered")))?;
    let settings = prepare(&*workflow, &*instrument.settings, settings)?;
    let descriptor = workflow.descriptor();
    let title = title.unwrap_or_else(|| descriptor.name.clone());
    let spec = JobSpec::new(id.clone(), title, owner, descriptor.lock);
    spec.check()?;
    let instrument = instrument.clone();
    let work: Work = Box::new(move |job| {
        let ctx = Context::new(job, &instrument, project, vec![id]);
        outcome(&*workflow, &ctx, settings)
    });
    Ok((spec, work))
}

/// Submits `request` as a job to `jobs`, as [`job`] makes it.
pub fn submit(jobs: &dyn JobService, instrument: &Instrument, request: Request) -> Result<Job> {
    let (spec, work) = job(instrument, request)?;
    jobs.submit(spec, work)
}

/// The settings `workflow` runs with: those kept for it in `store`, migrated, overlaid
/// with `given`, then checked as writing them would check them, and by the workflow's own
/// check. [`ErrorKind::InvalidArgument`] naming the workflow, and what is wrong, if they
/// don't pass.
pub fn prepare(
    workflow: &dyn Workflow,
    store: &dyn SettingsStore,
    given: Values,
) -> Result<Values> {
    let descriptor = workflow.descriptor();
    let id = &descriptor.id;
    let owner = descriptor.owner()?;
    let settings = workflow.settings();
    let mut values = settings.read(store, &owner)?;
    values.extend(given);
    let refused = |e: Error| match e.kind() {
        ErrorKind::InvalidArgument => {
            Error::invalid_argument(format!("`{id}`'s settings: {}", e.message()))
        }
        _ => e.context(format!("checking `{id}`'s settings")),
    };
    // Written where nothing is kept, they are checked as they would be if they were kept.
    settings
        .write(&Scratch::default(), &owner, values.clone())
        .map_err(refused)?;
    workflow.check(&values).map_err(refused)?;
    Ok(values)
}

/// Runs `workflow` with `ctx` and `settings`, and judges how it ended, as this module
/// says.
pub(crate) fn outcome(
    workflow: &dyn Workflow,
    ctx: &Context,
    settings: Values,
) -> Result<JobResult> {
    let id = &workflow.descriptor().id;
    let ran = catch_unwind(AssertUnwindSafe(|| workflow.run(ctx, settings)));
    let cancelled = ctx.cancel().is_cancelled();
    match ran {
        Err(panic) => Err(Error::internal(format!(
            "`{id}` panicked: {}",
            said(panic.as_ref())
        ))),
        Ok(Ok(_)) if cancelled && ctx.was_told() => Err(ctx.cancelled()),
        Ok(Ok(result)) => Ok(result),
        Ok(Err(e)) if e.kind() == ErrorKind::Cancelled && !cancelled => Err(Error::internal(
            format!("`{id}` says it was cancelled, and it wasn't: {e}"),
        )),
        Ok(Err(e)) => Err(e),
    }
}

/// What a panic said, if it said it in words.
fn said(panic: &(dyn Any + Send)) -> String {
    (panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "something that isn't words".to_owned())
}

/// A store that keeps what a check writes, and then is dropped: so settings are checked
/// exactly as writing them would check them, and kept nowhere.
#[derive(Default)]
struct Scratch {
    kept: Mutex<BTreeMap<OwnerId, Stored>>,
}

impl Scratch {
    fn kept(&self) -> MutexGuard<'_, BTreeMap<OwnerId, Stored>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl SettingsStore for Scratch {
    fn load(&self, owner: &OwnerId) -> Result<Option<Stored>> {
        Ok(self.kept().get(owner).cloned())
    }

    fn update(
        &self,
        owner: &OwnerId,
        change: &mut dyn FnMut(Option<Stored>) -> Result<Option<Stored>>,
    ) -> Result<Option<Stored>> {
        let mut kept = self.kept();
        let after = change(kept.get(owner).cloned())?;
        match &after {
            Some(stored) => kept.insert(owner.clone(), stored.clone()),
            None => kept.remove(owner),
        };
        Ok(after)
    }

    fn owners(&self) -> Result<Vec<OwnerId>> {
        Ok(self.kept().keys().cloned().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ui_api::contract;

    #[test]
    fn the_scratch_store_keeps_every_rule_of_a_store() {
        contract::all(&|| Box::new(Scratch::default()) as Box<dyn SettingsStore>);
    }
}
