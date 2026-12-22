//! Live runs: a plan run on a thread of its own, one input at a time, as a camera streams
//! frames. An input offered while another runs waits; one offered while another waits takes
//! its place, and the one it replaces is dropped, and counted. So no more than one input
//! ever waits, the next to run is always the newest, and a recipe slower than its stream
//! falls behind by one input at most. Each run is delivered with its outputs, the time each
//! node took, and the inputs dropped before it.

use crate::run::Run;
use crate::{Mode, Plan};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use tetera_ext_api::core::{Cancel, Error, Result};
use tetera_node_api::{PortType, Value};

/// What a live run has done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LiveStats {
    /// Inputs offered.
    pub offered: u64,
    /// Inputs run, whether their runs succeeded or failed.
    pub ran: u64,
    /// Runs that failed, a run cancelled by the stop among them.
    pub failed: u64,
    /// Inputs dropped: each waited, and gave its place to a newer one.
    pub dropped: u64,
    /// Inputs still waiting when the run stopped, so never run: none or one.
    pub left: u64,
}

/// One run of a live recipe, as it is delivered.
#[derive(Debug)]
pub struct Delivery {
    /// The input it ran on: its number among those offered, from 1.
    pub input: u64,
    /// The inputs dropped since the run before it took its input, each for a newer one.
    pub dropped: u64,
    /// What the run gave, or why it failed.
    pub result: Result<Run>,
}

#[derive(Debug, Default)]
struct State {
    /// The input waiting, and its number.
    waiting: Option<(u64, Value)>,
    /// The inputs dropped since one was last taken.
    dropped: u64,
    stop: bool,
    stats: LiveStats,
}

type Shared = Arc<(Mutex<State>, Condvar)>;

fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared.0.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A plan running live, on a thread of its own, until it is stopped or dropped.
pub struct Live {
    recipe: String,
    input: String,
    ty: PortType,
    gpu: Option<String>,
    shared: Shared,
    cancel: Cancel,
    thread: Option<JoinHandle<Plan>>,
}

impl Live {
    /// `plan`, planned for live runs, run on each input offered as its input `input`: every
    /// other input must be held. Each run goes to `deliver`, on the live thread: while it
    /// delivers, inputs wait and are dropped as they would while it runs.
    pub fn start(
        plan: Plan,
        input: &str,
        mut deliver: impl FnMut(Delivery) + Send + 'static,
    ) -> Result<Live> {
        let recipe = plan.name().to_owned();
        if plan.mode() != Mode::Live {
            return Err(Error::invalid_argument(format!(
                "recipe `{recipe}` was planned for batch runs: plan it live to run it live"
            )));
        }
        let Some(k) = plan.inputs().iter().position(|(n, _)| n == input) else {
            return Err(Error::invalid_argument(format!(
                "recipe `{recipe}` has no input `{input}` to run live"
            )));
        };
        if plan.held[k].is_some() {
            return Err(Error::invalid_argument(format!(
                "recipe `{recipe}` holds input `{input}`; let it go to run it live"
            )));
        }
        let unheld = (plan.inputs().iter().zip(&plan.held))
            .find(|((name, _), held)| name != input && held.is_none());
        if let Some(((name, _), _)) = unheld {
            return Err(Error::invalid_argument(format!(
                "recipe `{recipe}` takes input `{name}`, which a live run must hold: it gives \
                 `{input}` alone"
            )));
        }
        let ty = plan.inputs()[k].1;
        let gpu = plan.gpu().map(|gpu| gpu.name().to_owned());
        let shared = Shared::default();
        let cancel = Cancel::new();
        let thread = {
            let (shared, cancel, input) = (shared.clone(), cancel.clone(), input.to_owned());
            let mut plan = plan;
            std::thread::Builder::new()
                .name(format!("live {recipe}"))
                .spawn(move || {
                    while let Some((number, value, dropped)) = next(&shared) {
                        let inputs = BTreeMap::from([(input.clone(), value)]);
                        let result = plan.run_cancellable(inputs, &cancel);
                        {
                            let mut state = lock(&shared);
                            state.stats.ran += 1;
                            state.stats.failed += u64::from(result.is_err());
                        }
                        deliver(Delivery {
                            input: number,
                            dropped,
                            result,
                        });
                    }
                    plan
                })
                .map_err(|e| Error::internal(format!("couldn't start a live run: {e}")))?
        };
        Ok(Live {
            recipe,
            input: input.to_owned(),
            ty,
            gpu,
            shared,
            cancel,
            thread: Some(thread),
        })
    }

    /// `value` to run next, in place of any input waiting: whether one was waiting, and
    /// so was dropped. It must be of the input's type, on the host or on the plan's GPU.
    pub fn offer(&self, value: Value) -> Result<bool> {
        let given = value.port_type();
        if given != self.ty {
            return Err(Error::invalid_argument(format!(
                "a live run of recipe `{}` takes {} as `{}`, not {given}",
                self.recipe, self.ty, self.input
            )));
        }
        if let Value::Device(on) = &value {
            let device = on.buffer().device();
            if self.gpu.as_deref() != Some(device) {
                let runs =
                    (self.gpu.as_ref()).map_or("the CPU alone".to_owned(), |g| format!("`{g}`"));
                return Err(Error::invalid_argument(format!(
                    "a live run of recipe `{}` was given `{}` on `{device}`, and runs on {runs}",
                    self.recipe, self.input
                )));
            }
        }
        let mut state = lock(&self.shared);
        state.stats.offered += 1;
        let number = state.stats.offered;
        let dropped = state.waiting.replace((number, value)).is_some();
        if dropped {
            state.stats.dropped += 1;
            state.dropped += 1;
        }
        self.shared.1.notify_all();
        Ok(dropped)
    }

    /// What it has done so far.
    pub fn stats(&self) -> LiveStats {
        lock(&self.shared).stats
    }

    /// Whether every input offered has run or been dropped: none runs or waits.
    pub fn is_idle(&self) -> bool {
        let stats = lock(&self.shared).stats;
        stats.ran + stats.dropped == stats.offered
    }

    /// Stops it: the run under way is cancelled, so a step that looks stops early, and
    /// is delivered; an input waiting is left. It gives back the plan, and what it did.
    pub fn stop(mut self) -> Result<(Plan, LiveStats)> {
        let plan = self.halt()?;
        Ok((plan, self.stats()))
    }

    fn halt(&mut self) -> Result<Plan> {
        {
            let mut state = lock(&self.shared);
            state.stop = true;
            if state.waiting.take().is_some() {
                state.stats.left += 1;
            }
        }
        self.cancel.cancel();
        self.shared.1.notify_all();
        let thread = self.thread.take().expect("running until stopped");
        thread.join().map_err(|_| {
            Error::internal(format!("the live run of recipe `{}` panicked", self.recipe))
        })
    }
}

/// The next input to run, its number, and the inputs dropped since the last was taken:
/// none once the run stops.
fn next(shared: &Shared) -> Option<(u64, Value, u64)> {
    let mut state = lock(shared);
    while state.waiting.is_none() && !state.stop {
        state = (shared.1.wait(state)).unwrap_or_else(PoisonError::into_inner);
    }
    if state.stop {
        return None;
    }
    let (number, value) = state.waiting.take().expect("an input waits");
    Some((number, value, std::mem::take(&mut state.dropped)))
}

impl Drop for Live {
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.halt();
        }
    }
}

impl fmt::Debug for Live {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Live")
            .field("recipe", &self.recipe)
            .field("input", &self.input)
            .field("stats", &self.stats())
            .finish_non_exhaustive()
    }
}
