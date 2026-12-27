//! P2.11b's and P2.12b's tests with Python: the fixture's modules, in `tests/fixtures/nodes`,
//! loaded as the server loads them, each run by a worker of its own.
//!
//! **Their environment is made offline,** from what uv's cache holds: the gates fill the cache
//! from the fixture's lock before the tests (`xtask/src/gate/python.rs`), so that no test
//! reaches the network. It is made once, in the target folder, and used as it is by every
//! test and every later run.
//!
//! - [`nodes`]: values of every kind through a worker and back, and nodes in a pipeline;
//! - [`supervision`]: workers that die, hang, take too long, or won't start;
//! - [`environments`]: where a worker runs, and environments made once;
//! - [`ends`]: no worker outlives the module that holds it, nor the server;
//! - [`workflows`]: workflows run as jobs on an instrument, each on a worker of its own, their
//!   calls answered by the host (P2.12b);
//! - [`server`]: the fixture installed in the workspace's own server, its workflows run from
//!   their Things (P2.12b).
//!
//! Ported from Tetera's `crates/tetera-ext/src/tests/{worker,process,supervised,environment}.rs`
//! and `python_workflows.rs`.

mod ends;
mod environments;
mod nodes;
mod server;
mod supervision;
mod workflows;

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tetera_core::{Clock, ManualClock};
use tetera_ext_api::{About, Provides, Registrar, semver::Version};
use tetera_ext_python::{Module, Python, Settings};
use tetera_node_api::{Context, Node, Value};

/// The fixture's extension ID, which its environment is made for.
pub const ID: &str = "fixture.nodes";

/// A safety net for waits on other threads, in the host's time: a broken test fails rather
/// than hangs. Never an assertion of how long something takes.
pub const NET: Duration = Duration::from_secs(120);

/// The fixture's package: its project, its lock, and its modules.
pub fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("nodes")
}

/// Where the tests' environments are made: in the target folder, kept from run to run.
pub fn environments() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("python")
}

/// The settings the tests load with: the defaults, with uv kept off the network.
pub fn settings() -> Settings {
    Settings {
        offline: true,
        ..Settings::default()
    }
}

/// Who the fixture is.
pub fn about() -> About {
    About::new(ID, "P2.11b's fixture", Version::new(0, 1, 0))
}

/// Python as `settings` say, on `clock`, with the tests' environments, the fixture's made.
pub fn python_with(settings: &Settings, clock: &Arc<ManualClock>) -> Python {
    let clock: Arc<dyn Clock> = clock.clone();
    python_on(settings, clock)
}

/// Python as `settings` say, on any `clock`, with the tests' environments, the fixture's made.
pub fn python_on(settings: &Settings, clock: Arc<dyn Clock>) -> Python {
    ready();
    Python::new(settings, &environments(), clock)
}

/// The fixture's environment, made if it isn't, once in each test's process: before any
/// test's clock is moved, so that no test takes the wait for uv for one of its own.
fn ready() {
    static READY: OnceLock<()> = OnceLock::new();
    READY.get_or_init(|| {
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let python = Python::new(&settings(), &environments(), clock);
        if let Err(e) = python.load(about(), &fixture(), "kinds") {
            panic!(
                "the fixture's environment can't be made: {e}{}",
                hint(&e.to_string())
            );
        }
    });
}

/// The fixture's module `entry`, loaded on a clock of its own with the tests' settings.
pub fn load(entry: &str) -> (Arc<ManualClock>, Module) {
    load_with(&settings(), entry)
}

/// The fixture's module `entry`, loaded on a clock of its own with `settings`.
pub fn load_with(settings: &Settings, entry: &str) -> (Arc<ManualClock>, Module) {
    let clock = Arc::new(ManualClock::default());
    let module = (python_with(settings, &clock).load(about(), &fixture(), entry))
        .unwrap_or_else(|e| panic!("module `{entry}` doesn't load: {e}{}", hint(&e.to_string())));
    (clock, module)
}

/// What to do about a failure to load that a missing environment explains.
pub fn hint(why: &str) -> &'static str {
    if why.contains("uv") {
        "\n\nThe gates fill uv's cache for the fixture before the tests: run \
         `cargo xtask gate quick`, or `uv sync --frozen` in tests/fixtures/nodes once."
    } else {
        ""
    }
}

/// What a manifest provides: these nodes.
pub fn provides(nodes: &[&str]) -> Provides {
    let mut provides = Provides::default();
    provides.nodes = nodes.iter().map(|&n| n.to_owned()).collect();
    provides
}

/// A registrar with `module` installed, checked against what it provides first, as the
/// server installs it.
pub fn installed(module: &Module) -> Registrar {
    let ids: Vec<&str> = module.nodes().map(|d| d.id.as_ref()).collect();
    module.check(&provides(&ids)).unwrap();
    let mut registrar = Registrar::new();
    registrar.install(module).unwrap();
    registrar
}

/// The node `id` of `registrar`, prepared with `parameters` and run once on `inputs`.
pub fn run(
    registrar: &Registrar,
    id: &str,
    parameters: serde_json::Value,
    inputs: &[Value],
) -> tetera_core::Result<Vec<Value>> {
    let node: &Arc<dyn Node> = registrar.nodes().find(id, None)?;
    let inputs: Vec<&Value> = inputs.iter().collect();
    tetera_node_api::node::run_once(&**node, &parameters, &Context::cpu(), &inputs)
}
