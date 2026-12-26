//! A Python workflow (P2.12b, ADR-0030): as its module's worker described it, in the host's
//! registry beside the Rust workflows, and run on a worker of its own, started for the run and
//! ended with it. Ported from Tetera's `crates/tetera-ext/src/worker/work.rs`.
//!
//! - **A run's worker** is started as the module's is, from the same environment and SDK, in
//!   a job of its own, and greeted within `[python] start_s`. It must describe the workflow as
//!   the module's worker did as the module was loaded. The module's own worker stays free for
//!   the nodes, so that a run's frame can go through a recipe of the same extension's nodes.
//! - **It is asked to `work`,** with the run's settings, which the host has checked as it
//!   checks any workflow's, and the worker checks again. While it works, the host answers its
//!   calls to the instrument ([`Calls`]).
//! - **A cancel** reaches the workflow through those calls, each of which answers `cancelled`
//!   from then on. A run still going `[python] grace_s` after its job was cancelled is
//!   stopped, its worker ended. One cancelled while its worker starts is stopped at once: none
//!   of the workflow's own code has run.
//! - **A worker that dies** in the middle of a run fails its job, saying how it ended and the
//!   last lines of its log. The server goes on, and the next run has a worker of its own.
//!
//! A run has no time limit, as a time-lapse may take hours; nor is its worker pinged as it
//! runs, as Tetera's was. A run that hangs is stopped by cancelling it.

use crate::Settings;
use crate::calls::Calls;
use crate::supervised::{greeted, seconds, spawned};
use crate::worker::{Fault, Killer, Launch};
use serde::Deserialize;
use serde_json::Value as Json;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, ErrorKind, Result};
use tetera_ext_api::Permission;
use tetera_ext_api::job::JobResult;
use tetera_ext_api::ui::{self, Values};
use tetera_ext_api::workflow::{Context, Workflow, WorkflowDescriptor};

/// A Python workflow, in the host's registry.
pub(crate) struct PythonWorkflow {
    /// Its descriptor, as its module's worker described it.
    descriptor: WorkflowDescriptor,
    /// Its settings, as its descriptor gives them.
    settings: ui::Settings,
    /// What each run's worker is started for: its module's.
    launch: Launch,
    /// The times a run's worker has.
    python: Settings,
    /// The clock they are kept on.
    clock: Arc<dyn Clock>,
    /// What its module is permitted, as the host gives it: a run has the instrument only with
    /// `instrument`.
    permits: Permits,
}

impl fmt::Debug for PythonWorkflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (f.debug_struct("PythonWorkflow"))
            .field("id", &self.descriptor.id)
            .field("extension", &self.launch.id)
            .field("entry", &self.launch.entry)
            .field("lent", &self.permits.has(Permission::Instrument))
            .finish_non_exhaustive()
    }
}

impl PythonWorkflow {
    /// The workflow `descriptor` describes, of the module `launch` starts, its runs' workers
    /// given the times `python` gives on `clock`, and the instrument lent if `permits` has
    /// `instrument` as a run starts.
    pub(crate) fn new(
        descriptor: WorkflowDescriptor,
        launch: &Launch,
        python: &Settings,
        clock: &Arc<dyn Clock>,
        permits: &Permits,
    ) -> Self {
        Self {
            settings: ui::Settings::new(descriptor.settings.clone()),
            descriptor,
            launch: launch.clone(),
            python: python.clone(),
            clock: clock.clone(),
            permits: permits.clone(),
        }
    }

    /// Runs it with `ctx` and `settings` on a worker of its own, answering its calls with
    /// `calls`: what it did, or why it didn't.
    fn on_worker(&self, ctx: &Context, settings: &Values, calls: &mut Calls) -> Result<JobResult> {
        let (id, extension) = (&self.descriptor.id, &self.launch.id);
        ctx.check()?;
        let worker = spawned(&self.launch)?;
        let pid = worker.pid();
        let cancel = ctx.cancel().clone();
        let grace = Grace::start(
            self.clock.clone(),
            cancel,
            self.python.grace,
            worker.killer(),
        )?;
        let (mut worker, described) = match greeted(worker, &self.launch, &self.python, &self.clock)
        {
            Ok(started) => started,
            Err(e) => {
                return Err(match grace.finish() {
                    // Ended for the cancel: the job's error, saying why.
                    Some(_) => ctx.check().err().unwrap_or(e),
                    None => e.context(format!("`{id}`'s worker")),
                });
            }
        };
        if described.workflows.iter().find(|d| d.id == *id) != Some(&self.descriptor) {
            return Err(Error::internal(format!(
                "extension `{extension}`'s worker, started for `{id}`, describes it otherwise \
                 than its module did as it was loaded"
            )));
        }
        grace.working();
        // A cancel that came as it started: nothing of the workflow's own has run.
        ctx.check()?;
        tracing::info!(
            target: "tetera_ext_python",
            extension = %extension,
            pid,
            "`{id}` runs, on a worker of its own"
        );
        let worked = worker.work(id, settings, &mut |question| calls.answer(question));
        let stopped = grace.finish();
        // Its worker ends with the run, and whatever it started with it.
        drop(worker);
        match worked {
            Ok(answer) => ended(id, answer),
            // The job's error, saying why, if it was cancelled; if not, the run is judged a
            // workflow that says it was, when it wasn't.
            Err(Fault::Call(e)) if e.kind() == ErrorKind::Cancelled => {
                Err(ctx.check().err().unwrap_or(e))
            }
            Err(Fault::Call(e)) => Err(e),
            Err(Fault::Worker(_)) if stopped.is_some() => Err(Error::cancelled(format!(
                "`{id}` was cancelled, and was stopped: it still ran {} s later",
                seconds(self.python.grace)
            ))),
            Err(Fault::Worker(why)) => {
                let e = Error::internal(format!(
                    "extension `{extension}`'s worker failed during `{id}`: {why}"
                ));
                tracing::warn!(target: "tetera_ext_python", extension = %extension, "{e}");
                Err(e)
            }
        }
    }
}

impl Workflow for PythonWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &ui::Settings {
        &self.settings
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let lent = self.permits.has(Permission::Instrument);
        let mut calls = Calls::new(ctx, lent);
        let ran = self.on_worker(ctx, &settings, &mut calls);
        calls.end(ran)
    }
}

/// What a module's code is permitted, shared with its workflows: nothing until the host gives
/// it its manifest's permissions, by [`Module::permit`](crate::Module::permit). A run reads
/// them as it starts.
#[derive(Debug, Clone, Default)]
pub(crate) struct Permits(Arc<Mutex<Vec<Permission>>>);

impl Permits {
    /// Gives `permissions`, in place of any given before.
    pub(crate) fn give(&self, permissions: &[Permission]) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = permissions.to_vec();
    }

    /// What is given.
    pub(crate) fn given(&self) -> Vec<Permission> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Whether `permission` is given.
    pub(crate) fn has(&self, permission: Permission) -> bool {
        self.given().contains(&permission)
    }
}

/// What a worker answers to `work`: what the run did, in a sentence, and what it gives back.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Worked {
    summary: String,
    #[serde(default)]
    output: Json,
}

/// The result of the run of `id` whose worker answered `answer`.
fn ended(id: &str, answer: Json) -> Result<JobResult> {
    let Worked { summary, output } = serde_json::from_value(answer).map_err(|e| {
        Error::internal(format!(
            "`{id}`'s worker answered `work` in a way the host can't read: {e}"
        ))
    })?;
    Ok(JobResult::summary(summary).with_output(output))
}

/// How a run's watch stopped its worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stopped {
    /// At once, as the worker started.
    Starting,
    /// Its grace after the cancel having passed.
    Late,
}

/// A run's watch: once its job is cancelled, it ends the run's worker at once while the worker
/// starts, or once the grace has passed on the clock after the worker was asked to work;
/// unless the run ends first.
struct Grace {
    /// Cancelled when the run ends.
    done: Cancel,
    /// Whether the worker has been asked to work.
    working: Arc<AtomicBool>,
    /// The thread: how it stopped the worker, if it did.
    thread: Option<JoinHandle<Option<Stopped>>>,
}

impl Grace {
    /// Watches the run whose job's cancel is `cancel`, `killer` ending its worker once
    /// `grace` has passed on `clock` after a cancel.
    fn start(
        clock: Arc<dyn Clock>,
        cancel: Cancel,
        grace: Duration,
        killer: Killer,
    ) -> Result<Self> {
        let done = Cancel::new();
        let working = Arc::new(AtomicBool::new(false));
        let thread = thread::Builder::new()
            .name("tetera-python-grace".to_owned())
            .spawn({
                let (done, working) = (done.clone(), working.clone());
                move || watch(&*clock, &cancel, &done, &working, grace, &killer)
            })
            .map_err(|e| Error::internal(format!("a run's grace can't be kept: {e}")))?;
        Ok(Self {
            done,
            working,
            thread: Some(thread),
        })
    }

    /// The worker has been greeted, and is to work: a cancel from now gives it its grace.
    fn working(&self) {
        self.working.store(true, Ordering::SeqCst);
    }

    /// Ends the watch, the run having ended: how it stopped the worker, if it did.
    fn finish(mut self) -> Option<Stopped> {
        self.done.cancel();
        (self.thread.take()).and_then(|thread| thread.join().ok().flatten())
    }
}

impl Drop for Grace {
    fn drop(&mut self) {
        self.done.cancel();
    }
}

/// A run's watch, on its own thread: it waits until the job's `cancel` or the run's end,
/// `done`. Then, for a cancel, it ends the worker with `killer` at once if it isn't yet
/// `working`, or once `grace` has passed on `clock`, unless the run ends first.
fn watch(
    clock: &dyn Clock,
    cancel: &Cancel,
    done: &Cancel,
    working: &AtomicBool,
    grace: Duration,
    killer: &Killer,
) -> Option<Stopped> {
    // Woken by either, off the clock, so that no wait is on it until the cancel.
    let (wake, woken) = mpsc::channel::<()>();
    let by_cancel = cancel.on_cancel({
        let wake = wake.clone();
        move || {
            let _ = wake.send(());
        }
    });
    let by_end = done.on_cancel(move || {
        let _ = wake.send(());
    });
    let _ = woken.recv();
    drop((by_cancel, by_end));
    if done.is_cancelled() {
        return None;
    }
    if !working.load(Ordering::SeqCst) {
        killer.kill();
        return Some(Stopped::Starting);
    }
    let deadline = clock.now().saturating_add(grace);
    clock.wait_until(deadline, done).ok().map(|_| {
        killer.kill();
        Stopped::Late
    })
}
