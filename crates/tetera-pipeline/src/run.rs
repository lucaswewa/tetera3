//! Running a plan. Each value is kept where its readers need it: a node on the GPU takes
//! its rasters there, a node on the CPU takes everything on the host, and a value is copied
//! across once, the first time a node on the other side needs it, and the copy counted. Each
//! value is freed after its last reader. Held inputs keep their values from one run to the
//! next, and the nodes that they alone feed run once and keep their outputs, unless a node
//! is stateful.
//!
//! Each node is timed by the plan's clock. A node on a CUDA device is waited for, after
//! its inputs are copied and after it runs, so its times are its work's. A node's outputs
//! are checked against its plan: one of each type planned, a raster from a node on the GPU
//! on that GPU, and everything else on the host. A node that panics fails the run, naming
//! itself.

use crate::plan::{Plan, Planned, Where};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;
use tetera_compute::{Budget, CudaBackend, Grant};
use tetera_ext_api::core::{Cancel, Error, Result};
use tetera_node_api::{AnyImage, Context, DeviceBuffer, Gpu, Sites, Source, Value};

/// The copies a run made between the host and the GPU.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Copies {
    /// Values copied to the GPU.
    pub uploads: u32,
    /// Values copied to the host.
    pub downloads: u32,
    /// The bytes copied, both ways.
    pub bytes: u64,
}

/// How long a node took, in a run that ran it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeTime {
    /// Its id in the recipe.
    pub id: String,
    /// Where it ran.
    pub on: Where,
    /// Copying its inputs to where it runs.
    pub copying: Duration,
    /// Running its step, to the end of its work on the GPU.
    pub running: Duration,
}

/// What a run did, and how long it took.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The nodes it ran, in order.
    pub ran: Vec<NodeTime>,
    /// The nodes it didn't run, as an earlier run kept their outputs, in order.
    pub kept: Vec<String>,
    /// Bringing the recipe's outputs to the host.
    pub outputs: Duration,
    /// The whole run.
    pub total: Duration,
    /// The copies it made between the host and the GPU.
    pub copies: Copies,
}

/// What a run gave: the recipe's outputs, by name, on the host; and what it did.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    /// The recipe's outputs, by name.
    pub outputs: BTreeMap<String, Value>,
    /// What it did, and how long it took.
    pub report: Report,
}

/// A value of a run: on the host, on the GPU, or both once it has been copied.
#[derive(Debug)]
pub(crate) struct Slot {
    host: Option<Value>,
    device: Option<Resident>,
}

/// A value on the GPU, and the part of the plan's budget it takes: shared with the other
/// values that are the same buffer.
#[derive(Debug)]
struct Resident {
    value: Value,
    grant: Option<Arc<Grant>>,
}

/// A raster's buffer on the GPU, and the grant for it, if there is one.
type Buffer = (Arc<dyn DeviceBuffer>, Option<Arc<Grant>>);

impl Slot {
    /// `value`, where it is: on the GPU, its memory granted by `grant`, or on the host.
    pub(crate) fn new(value: Value, grant: Option<Arc<Grant>>) -> Slot {
        match value.on_gpu() {
            true => Slot {
                host: None,
                device: Some(Resident { value, grant }),
            },
            false => Slot {
                host: Some(value),
                device: None,
            },
        }
    }

    /// Makes it ready where a node `on` needs it: on the GPU, for a node there, if it is a
    /// raster; on the host otherwise. It copies at most once each way, and counts the copy.
    fn prepare(
        &mut self,
        on: Where,
        gpu: Option<&dyn Gpu>,
        budget: Option<&Budget>,
        copies: &mut Copies,
    ) -> Result<()> {
        match (on, &self.host, &self.device) {
            (Where::Gpu, Some(host), None) if host.raster().is_some() => {
                let gpu =
                    gpu.ok_or_else(|| Error::internal("a node on a GPU, in a plan with none"))?;
                let grant = grant(budget, host_bytes(host))?;
                let value = gpu.upload(host)?;
                copies.uploads += 1;
                copies.bytes += value.buffer().bytes() as u64;
                self.device = Some(Resident {
                    value: Value::Device(value),
                    grant,
                });
            }
            (Where::Cpu, None, Some(resident)) => {
                let gpu =
                    gpu.ok_or_else(|| Error::internal("a value on a GPU, in a plan with none"))?;
                let Value::Device(on_gpu) = &resident.value else {
                    unreachable!("only a value on a GPU is resident")
                };
                let value = gpu.download(on_gpu)?;
                copies.downloads += 1;
                copies.bytes += on_gpu.buffer().bytes() as u64;
                self.host = Some(value);
            }
            _ => {}
        }
        Ok(())
    }

    /// It where [`Slot::prepare`] made it ready for a node `on`.
    fn get(&self, on: Where) -> &Value {
        match (&self.host, &self.device) {
            (_, Some(resident)) if on == Where::Gpu => &resident.value,
            (Some(host), _) => host,
            (None, Some(resident)) => &resident.value,
            (None, None) => unreachable!("a value is somewhere"),
        }
    }

    /// Its buffer on the GPU, if it has one, and the grant for it.
    fn resident(&self) -> Option<Buffer> {
        let resident = self.device.as_ref()?;
        let Value::Device(on_gpu) = &resident.value else {
            return None;
        };
        Some((on_gpu.buffer().clone(), resident.grant.clone()))
    }
}

/// `bytes` granted from `budget`, if there is one.
fn grant(budget: Option<&Budget>, bytes: u64) -> Result<Option<Arc<Grant>>> {
    budget.map(|b| b.allocate(bytes).map(Arc::new)).transpose()
}

/// The bytes of a raster on the host, as a copy to the GPU takes them: every sample, padding
/// included.
fn host_bytes(value: &Value) -> u64 {
    let bytes = match value {
        Value::Raw(mosaic) => match mosaic.sites() {
            Sites::U8(sites) => sites.samples().len(),
            Sites::U16(sites) => sites.samples().len() * 2,
        },
        Value::Image(AnyImage::U8(image)) => image.samples().len(),
        Value::Image(AnyImage::U16(image)) => image.samples().len() * 2,
        Value::Image(AnyImage::F32(image)) => image.samples().len() * 4,
        Value::Mask(mask) => mask.image().samples().len(),
        _ => 0,
    };
    bytes as u64
}

/// Every value of a run, by where it comes from.
struct Values<'a> {
    held: &'a mut [Option<Slot>],
    given: Vec<Option<Slot>>,
    kept: &'a mut [Option<Vec<Slot>>],
    made: Vec<Option<Vec<Slot>>>,
    /// Whether each node's outputs are kept from run to run.
    constant: Vec<bool>,
}

impl Values<'_> {
    fn slot_mut(&mut self, source: Source) -> &mut Slot {
        match source {
            Source::Input(k) => (self.held[k].as_mut())
                .or(self.given[k].as_mut())
                .expect("an input is there until its last reader"),
            Source::Output { node, port } => {
                let outputs = match self.constant[node] {
                    true => &mut self.kept[node],
                    false => &mut self.made[node],
                };
                &mut outputs
                    .as_mut()
                    .expect("an output is there until its last reader")[port]
            }
        }
    }

    fn slot(&self, source: Source) -> &Slot {
        match source {
            Source::Input(k) => (self.held[k].as_ref())
                .or(self.given[k].as_ref())
                .expect("an input is there until its last reader"),
            Source::Output { node, port } => {
                let outputs = match self.constant[node] {
                    true => &self.kept[node],
                    false => &self.made[node],
                };
                &outputs
                    .as_ref()
                    .expect("an output is there until its last reader")[port]
            }
        }
    }
}

/// Waits for the work queued on the plan's GPU, if it is a CUDA device.
fn finish(cuda: Option<&CudaBackend>) -> Result<()> {
    cuda.map_or(Ok(()), CudaBackend::synchronize)
}

/// What a panic said.
fn said(panic: &(dyn std::any::Any + Send)) -> &str {
    (panic.downcast_ref::<&str>().copied())
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("")
}

impl Plan {
    /// The recipe run once on `inputs`, one for each input it doesn't hold, by name: its
    /// outputs, on the host, and what it did.
    pub fn run(&mut self, inputs: BTreeMap<String, Value>) -> Result<Run> {
        self.run_with(inputs, None)
    }

    /// The same, stopped by `cancel`: before each node, and by the steps that look.
    pub fn run_cancellable(
        &mut self,
        inputs: BTreeMap<String, Value>,
        cancel: &Cancel,
    ) -> Result<Run> {
        self.run_with(inputs, Some(cancel))
    }

    /// The recipe run on each of `items` in turn, as [`Plan::run`] runs it, its steps
    /// keeping their state from one to the next: their runs, in order. The first that fails
    /// stops the batch, its error naming the item, from 1.
    pub fn run_batch<I>(&mut self, items: I, cancel: Option<&Cancel>) -> Result<Vec<Run>>
    where
        I: IntoIterator<Item = BTreeMap<String, Value>>,
    {
        let mut runs = Vec::new();
        for (i, inputs) in items.into_iter().enumerate() {
            let run = self.run_with(inputs, cancel);
            runs.push(run.map_err(|e| e.context(format!("item {} of the batch", i + 1)))?);
        }
        Ok(runs)
    }

    fn run_with(
        &mut self,
        mut inputs: BTreeMap<String, Value>,
        cancel: Option<&Cancel>,
    ) -> Result<Run> {
        let started = self.clock.now();
        let mut given = Vec::with_capacity(self.inputs.len());
        for (k, (name, _)) in self.inputs.iter().enumerate() {
            if self.held[k].is_some() {
                if inputs.contains_key(name) {
                    return Err(Error::invalid_argument(format!(
                        "recipe `{}` holds input `{name}`; let it go to give it each run",
                        self.name
                    )));
                }
                given.push(None);
                continue;
            }
            let value = inputs.remove(name).ok_or_else(|| {
                Error::invalid_argument(format!(
                    "recipe `{}` takes input `{name}`, which wasn't given",
                    self.name
                ))
            })?;
            given.push(Some(self.admit(k, value)?));
        }
        if let Some(name) = inputs.keys().next() {
            return Err(Error::invalid_argument(format!(
                "recipe `{}` has no input `{name}`",
                self.name
            )));
        }

        // Which nodes keep their outputs from run to run, and each value's last reader:
        // none for the recipe's outputs, which are kept to the end.
        let n = self.nodes.len();
        let mut constant = vec![false; n];
        let mut last = vec![None; n];
        let mut last_input = vec![None; self.inputs.len()];
        for (i, node) in self.nodes.iter().enumerate() {
            constant[i] = !node.descriptor.stateful
                && node.sources.iter().all(|s| match *s {
                    Source::Input(k) => self.held[k].is_some(),
                    Source::Output { node, .. } => constant[node],
                });
            for source in &node.sources {
                match *source {
                    Source::Input(k) => last_input[k] = Some(i),
                    Source::Output { node, .. } => last[node] = Some(i),
                }
            }
        }
        for output in &self.outputs {
            last[output.node] = None;
        }

        let Plan {
            name,
            nodes,
            outputs,
            gpu,
            clock,
            budget,
            held,
            kept,
            ..
        } = self;
        let (gpu, budget) = (gpu.as_deref(), budget.as_deref());
        let cuda = gpu.and_then(CudaBackend::from_gpu);
        let mut values = Values {
            held,
            given,
            kept,
            made: (0..n).map(|_| None).collect(),
            constant,
        };
        let mut report = Report::default();
        for (i, node) in nodes.iter_mut().enumerate() {
            if cancel.is_some_and(Cancel::is_cancelled) {
                return Err(Error::cancelled(format!(
                    "recipe `{name}` was cancelled before {}",
                    node.named()
                )));
            }
            if values.constant[i] && values.kept[i].is_some() {
                report.kept.push(node.id.clone());
                continue;
            }
            let at = clock.now();
            let before = report.copies;
            for (port, &source) in node.descriptor.inputs.iter().zip(&node.sources) {
                (values.slot_mut(source))
                    .prepare(node.on, gpu, budget, &mut report.copies)
                    .map_err(|e| e.context(format!("{}, input `{}`", node.named(), port.name)))?;
            }
            if node.on == Where::Gpu && report.copies != before {
                finish(cuda).map_err(|e| e.context(node.named()))?;
            }
            let copied = clock.now();
            let resident: Vec<_> = (node.sources.iter())
                .filter_map(|&s| values.slot(s).resident())
                .collect();
            let out = {
                let args: Vec<&Value> = (node.sources.iter())
                    .map(|&s| values.slot(s).get(node.on))
                    .collect();
                let context = match (node.on, gpu) {
                    (Where::Gpu, Some(gpu)) => Context::on_gpu(gpu),
                    _ => Context::cpu(),
                };
                let context = match cancel {
                    Some(cancel) => context.with_cancel(cancel),
                    None => context,
                };
                let ran = catch_unwind(AssertUnwindSafe(|| node.step.run(&context, &args)));
                ran.unwrap_or_else(|panic| {
                    Err(Error::internal(format!("it panicked: {}", said(&*panic))))
                })
                .map_err(|e| e.context(node.named()))?
            };
            if node.on == Where::Gpu {
                finish(cuda).map_err(|e| e.context(node.named()))?;
            }
            let ran = clock.now();
            let slots = settle(node, gpu, budget, out, &resident)?;
            report.ran.push(NodeTime {
                id: node.id.clone(),
                on: node.on,
                copying: copied.saturating_since(at),
                running: ran.saturating_since(copied),
            });
            match values.constant[i] {
                true => values.kept[i] = Some(slots),
                false => values.made[i] = Some(slots),
            }
            // Free what this node read last, unless it is held or kept from run to run.
            for &source in &node.sources {
                match source {
                    Source::Input(k) if last_input[k] == Some(i) => values.given[k] = None,
                    Source::Output { node, .. } if last[node] == Some(i) => {
                        values.made[node] = None;
                    }
                    _ => {}
                }
            }
        }

        let at = clock.now();
        let mut result = BTreeMap::new();
        for output in outputs.iter() {
            let source = Source::Output {
                node: output.node,
                port: output.port,
            };
            (values.slot_mut(source))
                .prepare(Where::Cpu, gpu, budget, &mut report.copies)
                .map_err(|e| e.context(format!("recipe `{name}`, output `{}`", output.name)))?;
            let value = values.slot(source).get(Where::Cpu).clone();
            result.insert(output.name.clone(), value);
        }
        let end = clock.now();
        report.outputs = end.saturating_since(at);
        report.total = end.saturating_since(started);
        Ok(Run {
            outputs: result,
            report,
        })
    }
}

/// `node`'s outputs, `out`, checked against its plan and made slots: one for each output,
/// of the type planned, and where its node's contract puts it. A raster on the GPU takes a
/// grant from `budget`, unless it is the buffer of one of the node's inputs, `inputs`,
/// whose grant it shares.
fn settle(
    node: &Planned,
    gpu: Option<&dyn Gpu>,
    budget: Option<&Budget>,
    out: Vec<Value>,
    inputs: &[Buffer],
) -> Result<Vec<Slot>> {
    if out.len() != node.outputs.len() {
        return Err(Error::internal(format!(
            "{} gave {} outputs, not {}",
            node.named(),
            out.len(),
            node.outputs.len()
        )));
    }
    let mut slots = Vec::with_capacity(out.len());
    for ((value, ty), port) in out
        .into_iter()
        .zip(&node.outputs)
        .zip(&node.descriptor.outputs)
    {
        let given = value.port_type();
        if given != *ty {
            return Err(Error::internal(format!(
                "{}: its output `{}` is {ty}, but it gave {given}",
                node.named(),
                port.name
            )));
        }
        let device = match &value {
            Value::Device(on_gpu) => Some(on_gpu.buffer().device()),
            _ => None,
        };
        let placed = match (node.on, device, gpu) {
            (Where::Gpu, Some(device), Some(gpu)) => device == gpu.name(),
            (Where::Gpu, None, _) => !ty.is_raster(),
            (Where::Cpu, None, _) => true,
            _ => false,
        };
        if !placed {
            let ran = match (node.on, gpu) {
                (Where::Gpu, Some(gpu)) => format!("`{}`", gpu.name()),
                _ => "the CPU".to_owned(),
            };
            let gave = device.map_or("the host".to_owned(), |d| format!("`{d}`"));
            return Err(Error::internal(format!(
                "{} ran on {ran}, and gave its output `{}` on {gave}",
                node.named(),
                port.name
            )));
        }
        let granted = match &value {
            Value::Device(on_gpu) => {
                let shared = inputs.iter().find(|(b, _)| Arc::ptr_eq(b, on_gpu.buffer()));
                match shared {
                    Some((_, grant)) => grant.clone(),
                    None => grant(budget, on_gpu.buffer().bytes() as u64).map_err(|e| {
                        e.context(format!("{}, output `{}`", node.named(), port.name))
                    })?,
                }
            }
            _ => None,
        };
        slots.push(Slot::new(value, granted));
    }
    Ok(slots)
}
