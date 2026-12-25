//! A library's nodes in the host's registry (ADR-0029): each a proxy, a
//! [`tetera_node_api::Node`] beside the stock nodes, its descriptor the library's, its steps
//! prepared and run across ABI 1.
//!
//! - **Preparing** gives the library the node's ID, version and parameters. An error keeps
//!   its kind, its message and its pointer to the parameter, so that a recipe's check places
//!   it as it places a stock node's. A step the library gives with a failure is released.
//! - **A run** lends the step its inputs, every value the pipeline has on the host, by their
//!   address and layout, read only; and takes its outputs, which must have no gap. A
//!   failure, or a panic, is the run's error, never the server's.
//! - **A call answered OK** in which the host refused something, as an output made twice, is
//!   failed all the same, with the host's reasons.
//! - **What the library keeps past its call,** an input lent or an output made that it
//!   hasn't given back, fails the run, however it answered; and so does an output it wrote
//!   past. The step runs no more, as its library may still use what it kept, or write past
//!   what it is lent next: and a buffer it kept is never freed, as it may still be read or
//!   written.
//! - **A step** is released once, when it drops.

use crate::abi::{ExtensionTable, Status, Str};
use crate::host::{Call, HOST, Loaned};
use crate::values::{self, Output};
use std::ffi::c_void;
use std::sync::Arc;
use tetera_core::{Error, Result};
use tetera_node_api::{Context, Descriptor, Node, Step, Value};

/// What a library's nodes share: its extension's ID, and its table, which lives as long as
/// the process, as the library is never unloaded.
#[derive(Debug)]
pub(crate) struct Shared {
    /// The extension's ID.
    pub id: String,
    /// The library's table.
    pub table: &'static ExtensionTable,
}

/// A library's node, as the host's registry holds it.
pub(crate) struct ProxyNode {
    /// Its library.
    pub shared: Arc<Shared>,
    /// Its descriptor, the library's, checked.
    pub descriptor: Descriptor,
}

impl Node for ProxyNode {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    #[allow(unsafe_code)]
    fn prepare(&self, parameters: &serde_json::Value) -> Result<Box<dyn Step>> {
        let table = self.shared.table;
        let (version, params) = (self.descriptor.version.to_string(), parameters.to_string());
        let mut call = Call::to(&self.shared.id);
        let mut handle: *mut c_void = std::ptr::null_mut();
        // SAFETY: the host's table is static; the call, the texts and the step's place
        // outlive the call to `prepare`.
        let status = unsafe {
            (table.prepare)(
                &HOST,
                call.ctx(),
                Str::of(&self.descriptor.id),
                Str::of(&version),
                Str::of(&params),
                &raw mut handle,
            )
        };
        let ok = status == Status::OK && call.failures.is_empty();
        if ok && !handle.is_null() {
            return Ok(Box::new(ProxyStep {
                shared: self.shared.clone(),
                handle,
                refused: None,
            }));
        }
        if !handle.is_null() {
            // A step given with a failure: released, as the host keeps none.
            release(&self.shared, handle);
        }
        Err(match status {
            _ if ok => Error::internal("its `prepare` gave no step"),
            Status::OK | Status::FAILED | Status::PANICKED => call.why().into_error(),
            Status(other) => Error::internal(format!(
                "its `prepare` answered {other}, which ABI 1 has no status for"
            )),
        })
    }
}

/// A library's step, prepared: its handle the library's, released when it drops.
struct ProxyStep {
    shared: Arc<Shared>,
    handle: *mut c_void,
    /// Why it runs no more: it kept a value past an earlier call, or wrote past an output.
    refused: Option<String>,
}

// SAFETY: the handle is the library's step, a `Box<dyn Step>`, which is `Send`: the host may
// run it from any thread, one at a time, as `run` takes it mutably, and only `drop` releases
// it.
#[allow(unsafe_code)]
unsafe impl Send for ProxyStep {}

impl Step for ProxyStep {
    #[allow(unsafe_code)]
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        if let Some(why) = &self.refused {
            return Err(Error::internal(why.clone()));
        }
        let mut texts = Vec::with_capacity(inputs.len());
        let mut lent = Vec::with_capacity(inputs.len());
        for (i, input) in inputs.iter().enumerate() {
            let value = values::lend(input, &mut texts)
                .map_err(|why| Error::invalid_argument(format!("input {i}: {why}")))?;
            lent.push(value);
        }
        let mut call = Call::to(&self.shared.id);
        for (i, value) in lent.iter().enumerate() {
            call.lend(Loaned::Input(i), value);
        }
        call.running = true;
        let run = self.shared.table.run;
        // SAFETY: the host's table is static; the call, the inputs lent, their samples and
        // their texts outlive the call to `run`; the handle is the step's, not released, and
        // taken mutably here.
        let status = unsafe { run(&HOST, call.ctx(), self.handle, lent.as_ptr(), lent.len()) };
        call.running = false;
        if let Some(why) = self.settle(&mut call, inputs) {
            return Err(Error::internal(why));
        }
        match status {
            Status::OK if call.failures.is_empty() => {}
            Status::OK | Status::FAILED | Status::PANICKED => return Err(call.why().into_error()),
            Status(other) => {
                return Err(Error::internal(format!(
                    "its `run` answered {other}, which ABI 1 has no status for"
                )));
            }
        }
        // The pipeline checks the outputs' number and types against the descriptor; a gap
        // before the last made is the library's alone to answer for.
        let last = call.outputs.len().saturating_sub(1);
        (std::mem::take(&mut call.outputs).into_iter().enumerate())
            .map(|(i, made)| match made {
                None => Err(Error::internal(format!(
                    "it made no output {i}, though it made output {last}"
                ))),
                Some(Output::Taken(value)) => Ok(value),
                Some(Output::Made(made)) => {
                    (made.finish()).map_err(|why| Error::internal(format!("output {i}: {why}")))
                }
            })
            .collect()
    }
}

impl ProxyStep {
    /// What the library kept past `call`, which has returned, and what it wrote past: why
    /// the run fails, if it does, and the step runs no more. A buffer kept is never freed:
    /// an input's samples are held for good, and an output's buffer let go of unfreed.
    fn settle(&mut self, call: &mut Call, inputs: &[&Value]) -> Option<String> {
        let kept = call.kept();
        if let Some(first) = kept.first() {
            for what in &kept {
                match *what {
                    Loaned::Input(i) => std::mem::forget(inputs[i].clone()),
                    Loaned::Output(i) => {
                        if let Some(made) = call.outputs.get_mut(i).and_then(Option::take) {
                            std::mem::forget(made);
                        }
                    }
                }
            }
            self.refused = Some(format!(
                "it kept {first} past an earlier call, and runs no more"
            ));
            return Some(format!("it kept {first} past its call"));
        }
        let past = (call.outputs.iter().enumerate())
            .find(|(_, made)| matches!(made, Some(Output::Made(made)) if made.wrote_past()));
        if let Some((i, _)) = past {
            self.refused = Some(format!(
                "it wrote past output {i} in an earlier call, and runs no more"
            ));
            return Some(format!("it wrote past output {i}"));
        }
        None
    }
}

impl Drop for ProxyStep {
    fn drop(&mut self) {
        release(&self.shared, self.handle);
    }
}

/// Releases `handle`, a step of `shared`'s library: once, as its caller promises.
#[allow(unsafe_code)]
fn release(shared: &Shared, handle: *mut c_void) {
    let mut call = Call::to(&shared.id);
    // SAFETY: the host's table is static, and the call outlives the call to `release`; the
    // handle is one the library's `prepare` gave, released once.
    unsafe { (shared.table.release)(&HOST, call.ctx(), handle) }
}
