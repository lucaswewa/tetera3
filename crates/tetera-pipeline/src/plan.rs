//! A plan: a recipe checked, its nodes prepared and put in order, each placed on the GPU
//! when the plan has one and the node runs there, on the CPU otherwise; and the inputs it
//! holds from one run to the next.

use crate::run::Slot;
use crate::{Mode, Options};
use std::fmt;
use std::sync::Arc;
use tetera_compute::Budget;
use tetera_ext_api::core::{Clock, Error, Result};
use tetera_node_api::{Checked, CheckedOutput, Descriptor, Gpu, PortType, Source, Step, Value};

/// Where a node runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Where {
    /// On the CPU, its values on the host.
    Cpu,
    /// On the plan's GPU, its rasters there.
    Gpu,
}

/// A recipe checked and placed, ready to run again and again: once, in batches, or live.
/// Its steps keep their state from one run to the next.
pub struct Plan {
    pub(crate) name: String,
    pub(crate) mode: Mode,
    pub(crate) inputs: Vec<(String, PortType)>,
    pub(crate) nodes: Vec<Planned>,
    pub(crate) outputs: Vec<CheckedOutput>,
    pub(crate) gpu: Option<Arc<dyn Gpu>>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) budget: Option<Arc<Budget>>,
    /// Each input's value, while it is held.
    pub(crate) held: Vec<Option<Slot>>,
    /// Each node's outputs, kept from an earlier run while they hang on held inputs alone.
    pub(crate) kept: Vec<Option<Vec<Slot>>>,
}

/// A node of a plan: its step, what feeds it, what it gives, and where it runs.
pub(crate) struct Planned {
    /// Its id in the recipe.
    pub(crate) id: String,
    pub(crate) descriptor: Descriptor,
    pub(crate) step: Box<dyn Step>,
    pub(crate) sources: Vec<Source>,
    /// The types of its outputs, with nothing left open.
    pub(crate) outputs: Vec<PortType>,
    pub(crate) on: Where,
}

impl Planned {
    /// It, as errors name it: ``node `crop` (tetera.crop)``.
    pub(crate) fn named(&self) -> String {
        format!("node `{}` ({})", self.id, self.descriptor.id)
    }
}

impl Plan {
    /// `checked` placed: each node on `gpu`, if there is one and the node runs there.
    pub(crate) fn new(checked: Checked, options: Options, gpu: Option<Arc<dyn Gpu>>) -> Plan {
        let nodes: Vec<Planned> = (checked.nodes.into_iter())
            .map(|node| Planned {
                on: match gpu.is_some() && node.descriptor.backends.gpu() {
                    true => Where::Gpu,
                    false => Where::Cpu,
                },
                id: node.id,
                descriptor: node.descriptor,
                step: node.step,
                sources: node.sources,
                outputs: node.outputs,
            })
            .collect();
        Plan {
            name: checked.name,
            mode: options.mode,
            held: checked.inputs.iter().map(|_| None).collect(),
            kept: nodes.iter().map(|_| None).collect(),
            inputs: checked.inputs,
            nodes,
            outputs: checked.outputs,
            gpu,
            clock: options.clock,
            budget: options.budget,
        }
    }

    /// The recipe's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How it was planned to run.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The recipe's inputs and their types, by name, in name order.
    pub fn inputs(&self) -> &[(String, PortType)] {
        &self.inputs
    }

    /// The recipe's outputs and their types, by name, in name order.
    pub fn outputs(&self) -> Vec<(&str, PortType)> {
        (self.outputs.iter())
            .map(|o| (o.name.as_str(), o.ty))
            .collect()
    }

    /// The nodes' ids, in the order they run.
    pub fn order(&self) -> Vec<&str> {
        self.nodes.iter().map(|n| n.id.as_str()).collect()
    }

    /// Each node's id and where it runs, in the order they run.
    pub fn placement(&self) -> Vec<(&str, Where)> {
        self.nodes.iter().map(|n| (n.id.as_str(), n.on)).collect()
    }

    /// The GPU it runs on, if any of its nodes do.
    pub fn gpu(&self) -> Option<&dyn Gpu> {
        self.gpu.as_deref()
    }

    /// The inputs it holds, by name, in name order.
    pub fn held(&self) -> Vec<&str> {
        (self.inputs.iter().zip(&self.held))
            .filter(|(_, held)| held.is_some())
            .map(|((name, _), _)| name.as_str())
            .collect()
    }

    /// Keeps `value` as input `name` for every run from now on, until it is held again or
    /// let go. The steps that held inputs alone feed then run once, and keep their outputs,
    /// unless a node is stateful. A value on a GPU must be on the plan's.
    pub fn hold(&mut self, name: &str, value: Value) -> Result<()> {
        let k = self.input(name)?;
        let slot = self.admit(k, value)?;
        self.held[k] = Some(slot);
        self.forget();
        Ok(())
    }

    /// Lets go of the held input `name`: each run must give it again.
    pub fn release(&mut self, name: &str) -> Result<()> {
        let k = self.input(name)?;
        if self.held[k].take().is_some() {
            self.forget();
        }
        Ok(())
    }

    /// The index of input `name`.
    pub(crate) fn input(&self, name: &str) -> Result<usize> {
        (self.inputs.iter().position(|(n, _)| n == name)).ok_or_else(|| {
            Error::invalid_argument(format!("recipe `{}` has no input `{name}`", self.name))
        })
    }

    /// `value` as input `k`, if it is of the input's type, and on the host or on the
    /// plan's GPU.
    pub(crate) fn admit(&self, k: usize, value: Value) -> Result<Slot> {
        let (name, ty) = &self.inputs[k];
        let given = value.port_type();
        if given != *ty {
            return Err(Error::invalid_argument(format!(
                "recipe `{}` takes {ty} as input `{name}`, not {given}",
                self.name
            )));
        }
        if let Value::Device(on) = &value {
            let device = on.buffer().device();
            let runs = match self.gpu.as_deref() {
                Some(gpu) if gpu.name() == device => return Ok(Slot::new(value, None)),
                Some(gpu) => format!("`{}`", gpu.name()),
                None => "the CPU alone".to_owned(),
            };
            return Err(Error::invalid_argument(format!(
                "recipe `{}` was given input `{name}` on `{device}`, and runs on {runs}",
                self.name
            )));
        }
        Ok(Slot::new(value, None))
    }

    /// Drops what earlier runs kept, as held inputs have changed.
    fn forget(&mut self) {
        self.kept.iter_mut().for_each(|kept| *kept = None);
    }
}

impl fmt::Debug for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plan")
            .field("name", &self.name)
            .field("mode", &self.mode)
            .field("placement", &self.placement())
            .field("held", &self.held())
            .finish_non_exhaustive()
    }
}
