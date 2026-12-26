//! A worker, supervised (ADR-0030): its calls one at a time, each within its time limit on
//! the clock; and a worker that fails started again, so that its steps fail meanwhile and the
//! server never does.
//!
//! - **A call's time limit** is kept by a thread that waits on the clock until the call's
//!   deadline, and ends the worker if the call hasn't ended by then: a node's own
//!   `timeout_s`, or the settings' `run_s`; and `start_s` for a worker to start.
//! - **A worker that fails,** as one that ends in the middle of a run, or is ended for its
//!   time, fails the call it was in. It is started again by the first call after a pause,
//!   which doubles with each failure in a row, from `restart_s` up to `restart_most_s`; a call
//!   before then fails at once, saying when. A call the worker answers, done or with its
//!   error, ends the row.
//! - **It stops when it drops,** once its module and its nodes have: its worker is ended,
//!   and waited for.

use crate::Settings;
use crate::worker::{Description, Fault, Killer, Launch, Worker};
use serde_json::Value as Json;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, MonoTime, Result};
use tetera_node_api::{Descriptor, PortType, Value};

/// A worker's state.
#[derive(Debug)]
enum State {
    /// Its worker runs, after `failures` failures in a row.
    Running {
        /// The worker.
        worker: Worker,
        /// The failures before it that no answered call has ended.
        failures: u32,
    },
    /// Its worker failed, at `at`, the `failures`th failure in a row, for `why`.
    Failed {
        /// When.
        at: MonoTime,
        /// How many in a row: 1 or more.
        failures: u32,
        /// Why, in words.
        why: String,
    },
}

/// An extension's worker, supervised.
#[derive(Debug)]
pub(crate) struct Supervised {
    /// What its workers are started for.
    launch: Launch,
    /// The nodes its first worker described, which each one started again must describe.
    nodes: Vec<Descriptor>,
    /// Their times.
    settings: Settings,
    /// The clock the times are kept on.
    clock: Arc<dyn Clock>,
    /// Its worker, or why it has none.
    state: Mutex<State>,
}

impl Supervised {
    /// A worker for `launch`, started and greeted within the settings' time, supervised on
    /// `clock`; and what it describes.
    pub(crate) fn start(
        launch: Launch,
        settings: &Settings,
        clock: Arc<dyn Clock>,
    ) -> Result<(Self, Description)> {
        let (worker, described) = started(&launch, settings, &clock)?;
        let supervised = Self {
            launch,
            nodes: (described.nodes.iter())
                .map(|node| node.descriptor.clone())
                .collect(),
            settings: settings.clone(),
            clock,
            state: Mutex::new(State::Running {
                worker,
                failures: 0,
            }),
        };
        Ok((supervised, described))
    }

    /// The ID of its worker's process, while one runs.
    pub(crate) fn pid(&self) -> Option<u32> {
        match &*lock(&self.state) {
            State::Running { worker, .. } => Some(worker.pid()),
            _ => None,
        }
    }

    /// Runs the node `descriptor`, within `limit`, with `parameters` on `inputs`, whose
    /// outputs are of the `expected` types: its outputs.
    pub(crate) fn run(
        &self,
        descriptor: &Descriptor,
        limit: Duration,
        parameters: &Json,
        inputs: &[&Value],
        expected: &[PortType],
    ) -> Result<Vec<Value>> {
        self.call(&descriptor.id, limit, |worker| {
            worker.run(descriptor, parameters, inputs, expected)
        })
    }

    /// Asks the worker whether it answers, within the settings' time to start.
    pub(crate) fn ping(&self) -> Result<()> {
        self.call("ping", self.settings.start, Worker::ping)
    }

    /// Calls `call` on the worker, for `what`, within `limit`: starting it again first if it
    /// failed and its pause is over.
    fn call<T>(
        &self,
        what: &str,
        limit: Duration,
        call: impl FnOnce(&mut Worker) -> Result<T, Fault>,
    ) -> Result<T> {
        let id = &self.launch.id;
        let mut state = lock(&self.state);
        if let State::Failed { at, failures, why } = &*state {
            let ready = at.saturating_add(self.settings.pause(*failures));
            let now = self.clock.now();
            if now < ready {
                return Err(Error::internal(format!(
                    "`{what}` can't run until extension `{id}`'s worker starts again, in {} s. \
                     It failed: {why}",
                    seconds(ready.saturating_since(now))
                )));
            }
            let failures = *failures;
            let again = started(&self.launch, &self.settings, &self.clock).and_then(|made| {
                let described = made.1.nodes.iter().map(|node| &node.descriptor);
                if described.ne(self.nodes.iter()) {
                    return Err(Error::internal(format!(
                        "extension `{id}`'s worker, started again, describes other nodes than \
                         it did as it was loaded"
                    )));
                }
                Ok(made)
            });
            match again {
                Ok((worker, _)) => *state = State::Running { worker, failures },
                Err(e) => {
                    *state = State::Failed {
                        at: self.clock.now(),
                        failures: failures.saturating_add(1),
                        why: e.to_string(),
                    };
                    return Err(e.context(format!("`{what}` can't run")));
                }
            }
        }
        let State::Running { worker, failures } = &mut *state else {
            unreachable!("a worker that failed was started again, or the call has returned");
        };
        let deadline = self.clock.now().saturating_add(limit);
        let watch = Watch::start(self.clock.clone(), deadline, worker.killer())?;
        let called = call(worker);
        let late = watch.finish();
        let failed = |e: Error, failures: u32, at: MonoTime| State::Failed {
            at,
            failures: failures.saturating_add(1),
            why: e.to_string(),
        };
        match called {
            Ok(value) => {
                *failures = 0;
                if late || worker.spent().is_some() {
                    let why = worker
                        .spent()
                        .unwrap_or("it was ended for its time")
                        .to_owned();
                    *state = failed(Error::internal(why), 0, self.clock.now());
                }
                Ok(value)
            }
            Err(Fault::Call(e)) => {
                *failures = 0;
                if late {
                    *state = failed(late_error(what, limit), 0, self.clock.now());
                }
                Err(e)
            }
            Err(Fault::Worker(why)) => {
                let at = self.clock.now();
                let error = if late {
                    late_error(what, limit)
                } else {
                    Error::internal(format!(
                        "extension `{id}`'s worker failed during `{what}`: {why}"
                    ))
                };
                let row = *failures;
                *state = failed(Error::internal(error.message().to_owned()), row, at);
                tracing::warn!(target: "tetera_ext_python", extension = %id, "{error}");
                Err(error)
            }
        }
    }
}

/// A worker for `launch`, spawned, greeted and asked what it describes within the settings'
/// time to start.
fn started(
    launch: &Launch,
    settings: &Settings,
    clock: &Arc<dyn Clock>,
) -> Result<(Worker, Description)> {
    greeted(spawned(launch)?, launch, settings, clock)
}

/// A worker for `launch`, spawned and in its job: not yet greeted.
pub(crate) fn spawned(launch: &Launch) -> Result<Worker> {
    Worker::spawn(launch).map_err(|e| e.context(format!("extension `{}`'s worker", launch.id)))
}

/// `worker`, spawned for `launch`, greeted and asked what it describes within the settings'
/// time to start.
pub(crate) fn greeted(
    mut worker: Worker,
    launch: &Launch,
    settings: &Settings,
    clock: &Arc<dyn Clock>,
) -> Result<(Worker, Description)> {
    let id = &launch.id;
    let deadline = clock.now().saturating_add(settings.start);
    let watch = Watch::start(clock.clone(), deadline, worker.killer())?;
    let greeted = worker.greet(&launch.entry);
    if watch.finish() {
        return Err(Error::timeout(format!(
            "extension `{id}`'s worker took longer than {} s to start, and was stopped",
            seconds(settings.start)
        )));
    }
    match greeted {
        Ok(described) => Ok((worker, described)),
        Err(Fault::Call(e)) => Err(e.context(format!("extension `{id}`"))),
        Err(Fault::Worker(why)) => Err(Error::internal(format!(
            "extension `{id}`'s worker failed as it started: {why}"
        ))),
    }
}

/// The error of a call stopped for its time.
fn late_error(what: &str, limit: Duration) -> Error {
    Error::timeout(format!(
        "`{what}` took longer than {} s, and its worker was stopped",
        seconds(limit)
    ))
}

/// `d` in seconds, as people read them: to the millisecond, without the zeros after.
pub(crate) fn seconds(d: Duration) -> String {
    let s = format!("{:.3}", d.as_secs_f64());
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// A call's time limit: a thread that ends the worker once the clock passes the deadline,
/// unless the call ends first.
struct Watch {
    /// Cancelled when the call ends.
    done: Cancel,
    /// The thread, which says whether the deadline came first.
    thread: Option<JoinHandle<bool>>,
}

impl Watch {
    /// Watches a call that must end by `deadline` on `clock`, `killer` ending its worker if
    /// it doesn't.
    fn start(clock: Arc<dyn Clock>, deadline: MonoTime, killer: Killer) -> Result<Self> {
        let done = Cancel::new();
        let ended = done.clone();
        let thread = thread::Builder::new()
            .name("tetera-python-watch".to_owned())
            .spawn(move || {
                let late = clock.wait_until(deadline, &ended).is_ok();
                if late {
                    killer.kill();
                }
                late
            })
            .map_err(|e| Error::internal(format!("a call's time limit can't be kept: {e}")))?;
        Ok(Self {
            done,
            thread: Some(thread),
        })
    }

    /// Ends the watch, the call having ended: whether its deadline came first, and the worker
    /// was ended for it.
    fn finish(mut self) -> bool {
        self.done.cancel();
        (self.thread.take()).is_some_and(|thread| thread.join().unwrap_or(false))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.done.cancel();
    }
}

/// The value behind `mutex`, even if a thread panicked holding it: each change to it is whole
/// before anything that could panic.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
