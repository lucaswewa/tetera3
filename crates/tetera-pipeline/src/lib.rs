//! The pipeline engine (P1.08, ADR-0020): recipes checked against the nodes registered,
//! planned onto the CPU and the GPU, and run, once, in batches, or live.
//!
//! - [`Engine`]: the nodes the extensions registered and the compute backend, as the server
//!   assembles them (ADR-0015); what it lists, checks and plans.
//! - [`catalogue`]: every node, who registered it, and why it can't run here, if it can't.
//! - [`plan`](mod@plan): a recipe checked and placed, each node on the GPU when there is
//!   one and the node runs there, on the CPU otherwise; and the inputs it holds.
//! - [`run`](mod@run): a plan run. Each value stays where its readers need it: on the GPU
//!   between nodes that run there, copied across once, and freed after its last reader.
//!   Each node is timed.
//! - [`live`]: a plan run on a thread of its own, on the newest input: an older one that
//!   waits is dropped, and counted.
//! - [`glue`]: two nodes any recipe may use, `tetera.crop` and `tetera.statistics`.
//!
//! A recipe that crops a colour image and measures the crop, planned and run on the CPU:
//!
//! ```
//! use std::collections::BTreeMap;
//! use std::sync::Arc;
//! use tetera_compute::Compute;
//! use tetera_ext_api::core::ManualClock;
//! use tetera_ext_api::{About, Registrar, extension};
//! use tetera_node_api::{Channels, Image, Recipe, Value, Version};
//! use tetera_pipeline::{Engine, Options};
//!
//! let mut registrar = Registrar::new();
//! let about = About::new("tetera.pipeline", "The pipeline's glue", Version::new(0, 1, 0));
//! registrar.install(&extension::from_fn(about, tetera_pipeline::register))?;
//! let engine = Engine::new(registrar.nodes().clone(), Arc::new(Compute::cpu_only()?));
//!
//! let recipe = Recipe::from_json(include_str!(
//!     "../../tetera-node-api/schema/examples/crop-and-measure.json"
//! ))?;
//! let mut plan = engine.plan(&recipe, Options::batch(Arc::new(ManualClock::default())))?;
//! assert_eq!(plan.order(), ["crop", "stats"]);
//!
//! let frame = Image::filled(100, 80, Channels::Three, 1000u16)?;
//! let run = plan.run(BTreeMap::from([("frame".to_owned(), Value::from(frame))]))?;
//! let Value::Table(statistics) = &run.outputs["statistics"] else { unreachable!() };
//! assert_eq!(statistics["pixels"], 64 * 64);
//! assert_eq!(statistics["mean"], serde_json::json!([1000.0, 1000.0, 1000.0]));
//! # Ok::<(), tetera_ext_api::core::Error>(())
//! ```

pub mod catalogue;
pub mod glue;
pub mod live;
pub mod plan;
pub mod run;

pub use catalogue::Entry;
pub use glue::register;
pub use live::{Delivery, Live, LiveStats};
pub use plan::{Plan, Where};
pub use run::{Copies, NodeTime, Report, Run};

use std::fmt;
use std::sync::Arc;
use tetera_compute::{Budget, Compute};
use tetera_ext_api::core::Clock;
use tetera_ext_api::nodes::NodeRegistry;
use tetera_node_api::{Checked, Gpu, Problems, Recipe, Target, check};

/// The pipeline engine: the nodes registered, and the compute backend they run on. The
/// server makes one at start, and shares it (ADR-0015).
pub struct Engine {
    nodes: NodeRegistry,
    compute: Arc<Compute>,
    gpu: Option<Arc<dyn Gpu>>,
}

impl Engine {
    /// The engine over `nodes`, on `compute`: the assembly's entry point (ADR-0015). Its
    /// plans run on `compute`'s CUDA device when it chose one, and on the CPU otherwise.
    pub fn new(nodes: NodeRegistry, compute: Arc<Compute>) -> Engine {
        let gpu = (compute.cuda()).map(|cuda| Arc::new(cuda.clone()) as Arc<dyn Gpu>);
        Engine {
            nodes,
            compute,
            gpu,
        }
    }

    /// The same, its plans run on `gpu` in place of the compute backend's: a stand-in GPU,
    /// for tests; or none, to run everything on the CPU.
    pub fn with_gpu(self, gpu: Option<Arc<dyn Gpu>>) -> Engine {
        Engine { gpu, ..self }
    }

    /// The nodes it plans with.
    pub fn nodes(&self) -> &NodeRegistry {
        &self.nodes
    }

    /// The compute backend it was made with.
    pub fn compute(&self) -> &Arc<Compute> {
        &self.compute
    }

    /// The GPU its plans run on, if it has one.
    pub fn gpu(&self) -> Option<&dyn Gpu> {
        self.gpu.as_deref()
    }

    /// Every problem `recipe` has, to run in `mode` on this engine's backends: none, if
    /// it would plan.
    pub fn check(&self, recipe: &Recipe, mode: Mode) -> Result<(), Problems> {
        self.checked(recipe, mode, self.gpu.is_some()).map(drop)
    }

    /// `recipe` checked and planned with `options`: its nodes prepared, put in order and
    /// placed; or every problem it has, each with its JSON path.
    pub fn plan(&self, recipe: &Recipe, options: Options) -> Result<Plan, Problems> {
        let gpu = self.gpu.clone().filter(|_| !options.cpu);
        let checked = self.checked(recipe, options.mode, gpu.is_some())?;
        Ok(Plan::new(checked, options, gpu))
    }

    fn checked(&self, recipe: &Recipe, mode: Mode, gpu: bool) -> Result<Checked, Problems> {
        let target = match mode {
            Mode::Batch => Target::batch(),
            Mode::Live => Target::live(),
        };
        let target = if gpu { target.with_gpu() } else { target };
        check(recipe, &self.nodes, target)
    }
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine")
            .field("nodes", &self.nodes.len())
            .field("gpu", &self.gpu.as_ref().map(|g| g.name().to_owned()))
            .finish_non_exhaustive()
    }
}

/// How a recipe runs: live, on every frame of a stream, or in batches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Once at a time, on inputs the caller gives: any node may be in it.
    #[default]
    Batch,
    /// On every frame of a stream, the newest first: only nodes that may run live may be in
    /// it.
    Live,
}

/// How a recipe is planned: its [`Mode`], where its nodes may run, the clock that times
/// them, and the GPU memory its values may take.
#[derive(Clone)]
pub struct Options {
    mode: Mode,
    cpu: bool,
    clock: Arc<dyn Clock>,
    budget: Option<Arc<Budget>>,
}

impl Options {
    /// For batch runs, timed by `clock`.
    pub fn batch(clock: Arc<dyn Clock>) -> Options {
        Options {
            mode: Mode::Batch,
            cpu: false,
            clock,
            budget: None,
        }
    }

    /// For live runs, timed by `clock`.
    pub fn live(clock: Arc<dyn Clock>) -> Options {
        Options {
            mode: Mode::Live,
            ..Options::batch(clock)
        }
    }

    /// The same, on the CPU alone, whatever GPU the engine has: a node that runs on a GPU
    /// alone is then refused.
    pub fn on_cpu(self) -> Options {
        Options { cpu: true, ..self }
    }

    /// The same, every value the plan keeps on the GPU granted from `budget`: a run that
    /// would pass it fails as busy. A budget comes from the device's
    /// [`budgets`](tetera_compute::CudaBackend::budgets) (ADR-0017).
    pub fn within(self, budget: Arc<Budget>) -> Options {
        Options {
            budget: Some(budget),
            ..self
        }
    }

    /// Its mode.
    pub fn mode(&self) -> Mode {
        self.mode
    }
}

impl fmt::Debug for Options {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("mode", &self.mode)
            .field("cpu", &self.cpu)
            .field("budget", &self.budget.as_ref().map(|b| b.user().to_owned()))
            .finish_non_exhaustive()
    }
}
