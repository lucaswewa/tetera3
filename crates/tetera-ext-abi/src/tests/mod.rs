//! The unit tests: ABI 1 pinned, and both sides of it in the process, the library's glue and
//! the host's table, nodes and devices, with extensions of the tests' own and tables made by
//! hand.
//! The fixtures' libraries are loaded in `tests/libraries.rs`.

mod abi;
mod crafted;
mod devices;
mod glue;
mod host;
mod json;
mod library;
mod nodes;
mod values;
mod workflows;

use std::cell::Cell;
use std::sync::Arc;
use tetera_core::{Error, Result};
use tetera_ext_api::semver::Version;
use tetera_ext_api::{About, Extension, Registrar};
use tetera_node_api::node::{parameters, wrong_at};
use tetera_node_api::{Context, Descriptor, Node, PortSpec, PortType, Step, Table, Value};

/// The extension `id`, at 0.1.0, as its manifest says it.
fn about(id: &str) -> About {
    About::new(id, id, Version::new(0, 1, 0))
}

/// The in-process test extension's ID.
const CALC: &str = "org.example.calc";

/// The tests' extension, made in the process: `calc.add`, `calc.scale` (refusing a factor of
/// 0 at `/factor`), `calc.tally` (stateful), `calc.table`, `calc.fail` (busy, in context),
/// `calc.panic`, which panics where its parameter `in` says, `calc.copy`, which gives each
/// input back as it is, whatever its kind, and `calc.keep`, which keeps its input.
struct Calc;

impl Extension for Calc {
    fn about(&self) -> About {
        about(CALC)
    }

    fn register(&self, r: &mut Registrar) -> Result<()> {
        for node in calc() {
            r.node(Arc::new(node))?;
        }
        Ok(())
    }
}

thread_local! {
    /// The test steps dropped on this thread: a step is released on the thread that drops
    /// it, so each test counts its own.
    static DROPPED: Cell<usize> = const { Cell::new(0) };
}

/// The test steps dropped on this thread so far.
fn dropped() -> usize {
    DROPPED.get()
}

/// A test node: its descriptor, and how it prepares its step.
struct Calculating {
    descriptor: Descriptor,
    prepare: fn(&serde_json::Value) -> Result<Box<dyn Step>>,
}

impl Node for Calculating {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    fn prepare(&self, parameters: &serde_json::Value) -> Result<Box<dyn Step>> {
        (self.prepare)(parameters)
    }
}

/// A test step: a function of its inputs, counted as it drops, which panics as it drops if
/// it is asked to.
struct Calculation<F> {
    run: F,
    panics_as_it_drops: bool,
}

impl<F: FnMut(&[&Value]) -> Result<Vec<Value>> + Send> Step for Calculation<F> {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        (self.run)(inputs)
    }
}

impl<F> Drop for Calculation<F> {
    fn drop(&mut self) {
        DROPPED.set(DROPPED.get() + 1);
        if self.panics_as_it_drops {
            panic!("a test's step panics as it drops");
        }
    }
}

/// The step that runs `run`.
fn step(run: impl FnMut(&[&Value]) -> Result<Vec<Value>> + Send + 'static) -> Box<dyn Step> {
    Box::new(Calculation {
        run,
        panics_as_it_drops: false,
    })
}

/// Input `i`'s number.
fn number(inputs: &[&Value], i: usize) -> Result<f64> {
    match inputs.get(i) {
        Some(Value::Scalar(x)) => Ok(*x),
        other => Err(Error::internal(format!("input {i} is {other:?}"))),
    }
}

fn scalar(name: &'static str) -> PortSpec {
    PortSpec::new(name, PortType::Scalar, "A number.")
}

/// A test node's descriptor, at 1.0.0.
fn node(id: &'static str) -> Descriptor {
    Descriptor::new(id, Version::new(1, 0, 0), "A test's node.")
}

/// The test extension's nodes.
fn calc() -> Vec<Calculating> {
    vec![
        Calculating {
            descriptor: node("calc.add")
                .input(scalar("a"))
                .input(scalar("b"))
                .output(scalar("sum")),
            prepare: |_| {
                Ok(step(|i| {
                    Ok(vec![Value::Scalar(number(i, 0)? + number(i, 1)?)])
                }))
            },
        },
        Calculating {
            descriptor: node("calc.scale")
                .input(scalar("x"))
                .output(scalar("y"))
                .parameters::<Factor>(),
            prepare: |given| {
                let Factor { factor } = parameters(given)?;
                if factor == 0.0 {
                    return Err(wrong_at("/factor", "a factor of 0 loses the number"));
                }
                Ok(step(move |i| {
                    Ok(vec![Value::Scalar(number(i, 0)? * factor)])
                }))
            },
        },
        Calculating {
            descriptor: node("calc.tally")
                .input(scalar("x"))
                .output(scalar("count"))
                .stateful(),
            prepare: |_| {
                let mut count = 0.0;
                Ok(step(move |_| {
                    count += 1.0;
                    Ok(vec![Value::Scalar(count)])
                }))
            },
        },
        Calculating {
            descriptor: node("calc.table")
                .input(PortSpec::new("table", PortType::Table, "A table."))
                .output(PortSpec::new("table", PortType::Table, "It, counted.")),
            prepare: |_| {
                Ok(step(|i| {
                    let Some(Value::Table(table)) = i.first() else {
                        return Err(Error::internal("no table"));
                    };
                    let mut counted: Table = table.clone();
                    counted.insert("count".into(), table.len().into());
                    Ok(vec![Value::Table(counted)])
                }))
            },
        },
        Calculating {
            descriptor: node("calc.fail").input(scalar("x")).output(scalar("y")),
            prepare: |_| {
                Ok(step(|_| {
                    Err(Error::busy("it fails on purpose").context("failing"))
                }))
            },
        },
        Calculating {
            descriptor: node("calc.copy")
                .input(PortSpec::new("value", PortType::ANY_IMAGE, "Any value."))
                .output(PortSpec::new("value", PortType::ANY_IMAGE, "It.").following("value")),
            prepare: |_| Ok(step(|i| Ok(i.iter().map(|&v| v.clone()).collect()))),
        },
        Calculating {
            descriptor: node("calc.keep")
                .input(PortSpec::new("value", PortType::ANY_IMAGE, "Any value."))
                .output(PortSpec::new("value", PortType::ANY_IMAGE, "It.").following("value"))
                .stateful(),
            prepare: |_| {
                // The last input it was given, kept from one run to the next.
                let mut kept: Vec<Value> = Vec::new();
                Ok(step(move |i| {
                    let first: Value = (*i.first().ok_or_else(|| Error::internal("none"))?).clone();
                    kept.clear();
                    kept.push(first.clone());
                    Ok(vec![first])
                }))
            },
        },
        Calculating {
            descriptor: node("calc.panic")
                .input(scalar("x"))
                .output(scalar("y"))
                .parameters::<Where>(),
            prepare: |given| {
                let Where { place } = parameters(given)?;
                match place.as_deref() {
                    Some("prepare") => panic!("a test's prepare panics"),
                    Some("drop") => Ok(Box::new(Calculation {
                        run: |i: &[&Value]| Ok(vec![Value::Scalar(number(i, 0)?)]),
                        panics_as_it_drops: true,
                    })),
                    _ => Ok(step(|_| panic!("a test's step panics"))),
                }
            },
        },
    ]
}

/// `calc.scale`'s parameters.
#[derive(serde::Deserialize, tetera_ext_api::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Factor {
    /// Not 0.
    factor: f64,
}

/// `calc.panic`'s parameters.
#[derive(serde::Deserialize, tetera_ext_api::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Where {
    /// `prepare`, `run`, the default, or `drop`.
    #[serde(default, rename = "in")]
    place: Option<String>,
}
