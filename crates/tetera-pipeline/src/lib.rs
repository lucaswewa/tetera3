//! The pipeline engine (ADR-0009): its registry filled from the nodes the extensions
//! registered; recipes checked against it, each problem with its JSON path, and their nodes
//! put in order; values kept on the GPU between the nodes that can run there; live runs on
//! the newest input, and batch runs.
//!
//! P1.00 made this skeleton, with [`Engine::new`], the assembly's entry point (ADR-0015);
//! P1.08 fills it.

use std::sync::Arc;
use tetera_compute::Compute;
use tetera_ext_api::nodes::NodeRegistry;

/// The engine that runs recipes: one for the instrument, made once, at start, and shared.
pub struct Engine {
    nodes: NodeRegistry,
    compute: Arc<Compute>,
}

impl Engine {
    /// An engine over `nodes`, every node the extensions registered, run on `compute`: the
    /// assembly's entry point (ADR-0015).
    pub fn new(nodes: NodeRegistry, compute: Arc<Compute>) -> Engine {
        Engine { nodes, compute }
    }

    /// The nodes it may run.
    pub fn nodes(&self) -> &NodeRegistry {
        &self.nodes
    }

    /// What it runs them on.
    pub fn compute(&self) -> &Arc<Compute> {
        &self.compute
    }
}
