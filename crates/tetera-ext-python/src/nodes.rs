//! A module's nodes in the host's registry (ADR-0030): each a proxy, a
//! [`tetera_node_api::Node`] beside the stock nodes, its descriptor the worker's, its runs
//! the worker's.
//!
//! - **Preparing** checks the parameters against the node's schema, as a recipe's check does,
//!   and asks the worker nothing: preparing does nothing slow. The worker checks them again at
//!   each run.
//! - **A run** checks its inputs against the descriptor, has the worker run the node within
//!   its time limit, and checks the outputs it gives. Its error keeps the worker's kind, its
//!   words, and where in the parameters it is, if the worker says; a worker that fails fails
//!   the run, and never the server.

use crate::supervised::Supervised;
use serde_json::Value as Json;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Error, Result};
use tetera_node_api::node::wrong_at;
use tetera_node_api::{Context, Descriptor, Node, Step, Value};

/// A module's node, as the host's registry holds it.
#[derive(Debug)]
pub(crate) struct Proxy {
    /// Its descriptor, the worker's, checked.
    pub descriptor: Descriptor,
    /// How long a run may take: its own limit, or the settings'.
    pub limit: Duration,
    /// Its worker.
    pub worker: Arc<Supervised>,
}

impl Node for Proxy {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    fn prepare(&self, parameters: &Json) -> Result<Box<dyn Step>> {
        let schema = &self.descriptor.parameters;
        if let Some(fault) = tetera_core::schema::validate(schema, parameters)
            .into_iter()
            .next()
        {
            return Err(wrong_at(fault.pointer, fault.message));
        }
        Ok(Box::new(Prepared {
            descriptor: self.descriptor.clone(),
            limit: self.limit,
            worker: self.worker.clone(),
            parameters: parameters.clone(),
        }))
    }
}

/// A module's node prepared with its parameters: what its runs need.
struct Prepared {
    /// Its node's descriptor.
    descriptor: Descriptor,
    /// How long a run may take.
    limit: Duration,
    /// Its worker.
    worker: Arc<Supervised>,
    /// Its parameters, as they were given.
    parameters: Json,
}

impl Step for Prepared {
    fn run(&mut self, context: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let id = &self.descriptor.id;
        if context.cancelled() {
            return Err(Error::cancelled(format!(
                "`{id}` was cancelled before it ran"
            )));
        }
        let types = self.descriptor.check_inputs(inputs)?;
        let expected = self.descriptor.output_types(&types);
        let outputs = (self.worker).run(
            &self.descriptor,
            self.limit,
            &self.parameters,
            inputs,
            &expected,
        )?;
        self.descriptor.check_outputs(&types, &outputs)?;
        Ok(outputs)
    }
}
