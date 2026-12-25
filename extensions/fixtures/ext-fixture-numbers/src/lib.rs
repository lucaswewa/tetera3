//! A fixture for the ABI's tests (P2.10): the extension `org.example.numbers`, whose nodes
//! work on data alone, numbers and tables, as ABI 1 carries them. It is written against
//! `tetera-ext-api` as an extension built into the server is, and exported as a library with
//! `tetera_ext_sdk::export!`. Each node shows one thing the boundary must keep:
//!
//! - `numbers.add`: two inputs and an output.
//! - `numbers.scale`, at 1.0.0 and at 2.0.0: one ID at two versions; and a parameter
//!   refused where it is, `/factor`.
//! - `numbers.sum`: a table in, as the pipeline's `tetera.statistics` gives one, and a
//!   number and a table out, with text in it.
//! - `numbers.tally`: a stateful step, which counts its runs and keeps a total.
//! - `numbers.fail`: a run's failure, of its own kind, with its context.
//! - `numbers.panic`: a panic where its parameter `in` says: `prepare`, `run` or `drop`.

use std::sync::Arc;
use tetera_ext_api::node::node::{parameters, wrong_at};
use tetera_ext_api::node::{Context, PortSpec, PortType, Table, Value};
use tetera_ext_api::prelude::*;
use tetera_ext_api::schemars::JsonSchema;
use tetera_ext_api::serde::Deserialize;
use tetera_ext_api::serde_json;

/// The extension's ID, as its package's manifest says it.
pub const ID: &str = "org.example.numbers";

/// Registers the fixture's nodes.
pub fn register(r: &mut Registrar) -> Result<()> {
    for node in nodes() {
        r.node(Arc::new(node))?;
    }
    Ok(())
}

tetera_ext_sdk::export!(About::new(ID, "Numbers", Version::new(0, 1, 0)), register);

/// A node of the fixture: its descriptor, and how it prepares its step.
struct Numbers {
    descriptor: NodeDescriptor,
    prepare: fn(&serde_json::Value) -> Result<Box<dyn Step>>,
}

impl Node for Numbers {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.descriptor
    }

    fn prepare(&self, parameters: &serde_json::Value) -> Result<Box<dyn Step>> {
        (self.prepare)(parameters)
    }
}

/// A step that runs a function of its inputs, which may keep state.
struct Running<F>(F);

impl<F> Step for Running<F>
where
    F: FnMut(&[&Value]) -> Result<Vec<Value>> + Send,
{
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        (self.0)(inputs)
    }
}

/// The step that runs `f`.
fn step(f: impl FnMut(&[&Value]) -> Result<Vec<Value>> + Send + 'static) -> Box<dyn Step> {
    Box::new(Running(f))
}

/// A port of a number.
fn scalar(name: &'static str, summary: &'static str) -> PortSpec {
    PortSpec::new(name, PortType::Scalar, summary)
}

/// Input `i`'s number.
fn number(inputs: &[&Value], i: usize) -> Result<f64> {
    match inputs.get(i) {
        Some(Value::Scalar(x)) => Ok(*x),
        other => Err(Error::internal(format!(
            "input {i} is {other:?}, not a number"
        ))),
    }
}

/// `numbers.scale`'s parameters at 1.0.0.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Factor {
    /// What the number is multiplied by: not 0.
    factor: f64,
}

/// `numbers.scale`'s parameters at 2.0.0.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Affine {
    /// What the number is multiplied by: not 0.
    factor: f64,
    /// What is added after.
    #[serde(default)]
    offset: f64,
}

/// `numbers.panic`'s parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Where {
    /// Where it panics: `prepare`, `run`, the default, or `drop`.
    #[serde(default, rename = "in")]
    place: Option<String>,
}

/// `factor`, if it isn't 0.
fn factor(factor: f64) -> Result<f64> {
    if factor == 0.0 {
        return Err(wrong_at("/factor", "a factor of 0 loses the number"));
    }
    Ok(factor)
}

/// The fixture's nodes.
fn nodes() -> Vec<Numbers> {
    let v1 = Version::new(1, 0, 0);
    vec![
        Numbers {
            descriptor: NodeDescriptor::new("numbers.add", v1.clone(), "Two numbers added.")
                .input(scalar("a", "A number."))
                .input(scalar("b", "Another."))
                .output(scalar("sum", "Their sum.")),
            prepare: |_| {
                Ok(step(|i| {
                    Ok(vec![Value::Scalar(number(i, 0)? + number(i, 1)?)])
                }))
            },
        },
        Numbers {
            descriptor: NodeDescriptor::new("numbers.scale", v1.clone(), "A number scaled.")
                .input(scalar("x", "The number."))
                .output(scalar("y", "It multiplied by the factor."))
                .parameters::<Factor>(),
            prepare: |given| {
                let p: Factor = parameters(given)?;
                let factor = factor(p.factor)?;
                Ok(step(move |i| {
                    Ok(vec![Value::Scalar(number(i, 0)? * factor)])
                }))
            },
        },
        Numbers {
            descriptor: NodeDescriptor::new(
                "numbers.scale",
                Version::new(2, 0, 0),
                "A number scaled, and moved.",
            )
            .input(scalar("x", "The number."))
            .output(scalar(
                "y",
                "It multiplied by the factor, with the offset added.",
            ))
            .parameters::<Affine>(),
            prepare: |given| {
                let p: Affine = parameters(given)?;
                let (factor, offset) = (factor(p.factor)?, p.offset);
                Ok(step(move |i| {
                    Ok(vec![Value::Scalar(number(i, 0)? * factor + offset)])
                }))
            },
        },
        Numbers {
            descriptor: NodeDescriptor::new("numbers.sum", v1.clone(), "A table's numbers summed.")
                .input(PortSpec::new("table", PortType::Table, "A table."))
                .output(scalar("total", "Its numbers' sum."))
                .output(PortSpec::new(
                    "summary",
                    PortType::Table,
                    "`count`, the numbers summed; `names`, theirs; and `skipped`, the names of \
                     what else it held.",
                )),
            prepare: |_| Ok(step(sum)),
        },
        Numbers {
            descriptor: NodeDescriptor::new("numbers.tally", v1.clone(), "Runs counted.")
                .input(scalar("x", "A number."))
                .output(scalar("count", "How many runs, this one too."))
                .output(scalar("total", "The numbers' sum, over the runs."))
                .stateful(),
            prepare: |_| {
                let (mut count, mut total) = (0.0, 0.0);
                Ok(step(move |i| {
                    count += 1.0;
                    total += number(i, 0)?;
                    Ok(vec![Value::Scalar(count), Value::Scalar(total)])
                }))
            },
        },
        Numbers {
            descriptor: NodeDescriptor::new("numbers.fail", v1.clone(), "A run that fails.")
                .input(scalar("x", "A number."))
                .output(scalar("y", "Never given.")),
            prepare: |_| {
                Ok(step(|_| {
                    Err(Error::busy("the fixture fails on purpose").context("failing"))
                }))
            },
        },
        Numbers {
            descriptor: NodeDescriptor::new("numbers.panic", v1, "A panic.")
                .input(scalar("x", "A number."))
                .output(scalar(
                    "y",
                    "Its number, from a step that panics as it drops.",
                ))
                .parameters::<Where>(),
            prepare: |given| {
                let p: Where = parameters(given)?;
                match p.place.as_deref().unwrap_or("run") {
                    "prepare" => panic!("a fixture's prepare panics"),
                    "run" => Ok(Box::new(Panicking { as_it_drops: false })),
                    "drop" => Ok(Box::new(Panicking { as_it_drops: true })),
                    other => Err(wrong_at(
                        "/in",
                        format!("it panics in prepare, run or drop, not {other}"),
                    )),
                }
            },
        },
    ]
}

/// `numbers.sum`'s run: the table's numbers summed, and what else it holds named.
fn sum(inputs: &[&Value]) -> Result<Vec<Value>> {
    let Some(Value::Table(table)) = inputs.first() else {
        return Err(Error::internal("numbers.sum was given no table"));
    };
    let (mut total, mut summed, mut skipped) = (0.0, Vec::new(), Vec::new());
    for (name, value) in table {
        match value.as_f64() {
            Some(number) => {
                total += number;
                summed.push(name.as_str());
            }
            None => skipped.push(name.as_str()),
        }
    }
    let mut summary = Table::new();
    summary.insert("count".into(), summed.len().into());
    summary.insert("names".into(), summed.join(", ").into());
    summary.insert("skipped".into(), skipped.join(", ").into());
    Ok(vec![Value::Scalar(total), Value::Table(summary)])
}

/// `numbers.panic`'s step: it panics as it runs, or gives its number and panics as it drops.
struct Panicking {
    as_it_drops: bool,
}

impl Step for Panicking {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        if !self.as_it_drops {
            panic!("a fixture's step panics");
        }
        Ok(vec![Value::Scalar(number(inputs, 0)?)])
    }
}

impl Drop for Panicking {
    fn drop(&mut self) {
        if self.as_it_drops {
            panic!("a fixture's step panics as it drops");
        }
    }
}
