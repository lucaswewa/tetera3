//! A recipe checked against the nodes there are: either every problem with it, each with
//! its JSON path, or its nodes prepared and put in the order they run, each fed from its
//! sources, with every value's type known.
//!
//! What a check refuses, as a [`ProblemKind`]:
//!
//! - **names:** an input or a node id that is empty or holds a `.`; two nodes with one id,
//!   or a node with an input's name;
//! - **the recipe's inputs and outputs:** an input whose type leaves something open; no
//!   outputs;
//! - **each node:** a node that isn't there, or not in the versions asked for; one that runs
//!   on a GPU alone, with none; one that may not run live, in a live recipe; parameters its
//!   schema or its node refuses;
//! - **what feeds each input:** an input the node hasn't; one that nothing feeds; a
//!   reference to nothing; a value of a type its port doesn't take;
//! - **the graph:** a cycle.
//!
//! Each problem is said once: what a broken node feeds isn't reported again.

use crate::node::{Descriptor, Node, Step, pointer_of};
use crate::port::PortType;
use crate::recipe::{Recipe, Reference};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;
use tetera_core::schema;

/// What a check finds nodes in: the registry, for the engine; a list, in tests.
pub trait Catalog {
    /// Every version of the node `id` it has, in any order; none if it has no such node.
    fn versions(&self, id: &str) -> Vec<&dyn Node>;
}

impl Catalog for [Arc<dyn Node>] {
    fn versions(&self, id: &str) -> Vec<&dyn Node> {
        let found = self.iter().filter(|n| n.descriptor().id == id);
        found.map(|n| n.as_ref()).collect()
    }
}

impl Catalog for Vec<Arc<dyn Node>> {
    fn versions(&self, id: &str) -> Vec<&dyn Node> {
        self.as_slice().versions(id)
    }
}

/// What a recipe is checked to run on: whether there is a GPU, and whether it runs live.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Target {
    /// Whether a GPU is there, for the nodes that run on a GPU alone.
    pub gpu: bool,
    /// Whether it runs live, on every frame of a stream: only nodes that may run live may
    /// be in it.
    pub live: bool,
}

impl Target {
    /// A batch run, on the CPU.
    pub fn batch() -> Self {
        Self::default()
    }

    /// A live run, on the CPU.
    pub fn live() -> Self {
        Self {
            live: true,
            ..Self::default()
        }
    }

    /// The same, with a GPU there.
    pub fn with_gpu(self) -> Self {
        Self { gpu: true, ..self }
    }
}

/// What kind of problem a recipe has. More may come, so a `match` on one needs a last arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ProblemKind {
    /// An input's name or a node's id is empty, or holds a `.`.
    BadName,
    /// Two nodes have one id, or a node has an input's name.
    DuplicateName,
    /// A recipe input's type leaves its channels or sample type open.
    OpenType,
    /// The recipe gives no outputs.
    NoOutputs,
    /// No node has the id a node names.
    UnknownNode,
    /// The node is there, but in none of the versions asked for.
    NoVersion,
    /// The node runs on a GPU alone, and there is none.
    NeedsGpu,
    /// The node may not run live, and the recipe runs live.
    NotLive,
    /// The node's parameters won't do: its schema or the node refuses them.
    Parameters,
    /// A node is fed on an input it hasn't.
    UnknownPort,
    /// Nothing feeds one of a node's inputs.
    Unfed,
    /// A reference names nothing: no input, no node, or no output of that node; or an
    /// output names an input.
    BadReference,
    /// A value feeds a port that doesn't take its type.
    WrongType,
    /// Nodes feed each other in a loop.
    Cycle,
}

impl ProblemKind {
    /// Every kind there is.
    pub const ALL: [ProblemKind; 14] = [
        Self::BadName,
        Self::DuplicateName,
        Self::OpenType,
        Self::NoOutputs,
        Self::UnknownNode,
        Self::NoVersion,
        Self::NeedsGpu,
        Self::NotLive,
        Self::Parameters,
        Self::UnknownPort,
        Self::Unfed,
        Self::BadReference,
        Self::WrongType,
        Self::Cycle,
    ];
}

/// One thing wrong with a recipe: where, what kind, and what, in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Problem {
    /// Where in the recipe's JSON, a JSON Pointer (RFC 6901) such as
    /// `/nodes/2/inputs/image`. For something missing, where it would be.
    pub path: String,
    /// What kind of problem it is.
    pub kind: ProblemKind,
    /// What is wrong, in words, starting with where: ``node `a`, input `b`: nothing feeds
    /// it``.
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Every problem a recipe has, in the order the check found them: an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problems {
    /// The recipe's name.
    pub recipe: String,
    /// Its problems, one or more.
    pub problems: Vec<Problem>,
}

impl fmt::Display for Problems {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = self.problems.len();
        write!(f, "recipe `{}` has {n} problem", self.recipe)?;
        f.write_str(if n == 1 { ": " } else { "s: " })?;
        for (i, problem) in self.problems.iter().enumerate() {
            if i > 0 {
                f.write_str("; ")?;
            }
            write!(f, "{problem}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Problems {}

impl From<Problems> for tetera_core::Error {
    fn from(problems: Problems) -> Self {
        tetera_core::Error::invalid_argument(problems.to_string()).with_source(problems)
    }
}

/// Where a checked node's input comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The recipe's input of this index in [`Checked::inputs`].
    Input(usize),
    /// An output of a node that runs before it.
    Output {
        /// The node's index in [`Checked::nodes`].
        node: usize,
        /// The output's index among its node's outputs.
        port: usize,
    },
}

/// A node of a checked recipe, prepared.
pub struct CheckedNode {
    /// Its id in the recipe.
    pub id: String,
    /// Its index in the recipe's nodes.
    pub index: usize,
    /// What its node declares.
    pub descriptor: Descriptor,
    /// Its step, prepared with its parameters.
    pub step: Box<dyn Step>,
    /// What feeds each of its inputs, in its descriptor's order.
    pub sources: Vec<Source>,
    /// The types of its outputs, in its descriptor's order, with nothing left open.
    pub outputs: Vec<PortType>,
}

/// One of a checked recipe's outputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedOutput {
    /// Its name.
    pub name: String,
    /// The node it comes from: its index in [`Checked::nodes`].
    pub node: usize,
    /// The output's index among that node's outputs.
    pub port: usize,
    /// Its type, with nothing left open.
    pub ty: PortType,
}

/// A recipe with no problems: its nodes prepared, in an order where each runs after those
/// that feed it, ties kept in the recipe's order.
pub struct Checked {
    /// The recipe's name.
    pub name: String,
    /// Its inputs and their types, by name, in name order.
    pub inputs: Vec<(String, PortType)>,
    /// Its nodes, in the order they run.
    pub nodes: Vec<CheckedNode>,
    /// Its outputs, by name, in name order.
    pub outputs: Vec<CheckedOutput>,
}

impl Checked {
    /// The nodes' ids, in the order they run.
    pub fn order(&self) -> Vec<&str> {
        self.nodes.iter().map(|n| n.id.as_str()).collect()
    }
}

impl fmt::Debug for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Checked")
            .field("name", &self.name)
            .field("order", &self.order())
            .field("outputs", &self.outputs)
            .finish_non_exhaustive()
    }
}

/// A reference token in a JSON Pointer: `~` as `~0` and `/` as `~1`.
fn token(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

/// A list of names in backticks: `` `a`, `b` and `c` ``.
fn listed<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let names: Vec<String> = names.into_iter().map(|n| format!("`{n}`")).collect();
    match names.as_slice() {
        [] => "none".to_string(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Whether `name` may name an input or a node: not empty, and holding no `.`.
fn is_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('.')
}

/// A source as the check resolves it: by the recipe's indices.
#[derive(Debug, Clone, Copy)]
enum Resolved {
    Input(usize),
    Output(usize, usize),
}

/// What the check knows of one of the recipe's nodes.
struct Found {
    descriptor: Descriptor,
    /// Its step, if its parameters would do.
    step: Option<Box<dyn Step>>,
}

/// The problems found so far.
struct Report(Vec<Problem>);

impl Report {
    fn add(&mut self, path: String, kind: ProblemKind, at: &str, what: impl fmt::Display) {
        self.0.push(Problem {
            path,
            kind,
            message: format!("{at}: {what}"),
        });
    }
}

/// `recipe` checked against the nodes in `catalog`, to run on `target`: every problem it
/// has, or its nodes prepared and in order.
pub fn check(recipe: &Recipe, catalog: &dyn Catalog, target: Target) -> Result<Checked, Problems> {
    use ProblemKind as K;
    let mut report = Report(Vec::new());
    let node_at = |id: &str| format!("node `{id}`");
    let port_at = |id: &str, port: &str| format!("node `{id}`, input `{port}`");
    let node_path = |i: usize, rest: &str| format!("/nodes/{i}{rest}");

    // The recipe's inputs: names, and types with nothing left open.
    let inputs: Vec<(String, PortType)> =
        recipe.inputs.iter().map(|(n, t)| (n.clone(), *t)).collect();
    for (name, ty) in &inputs {
        let (path, at) = (
            format!("/inputs/{}", token(name)),
            format!("input `{name}`"),
        );
        if !is_name(name) {
            report.add(path, K::BadName, &at, "a name can't be empty or hold a `.`");
        } else if !ty.is_concrete() {
            let why = format!("{ty} leaves its channels or sample type open");
            report.add(path, K::OpenType, &at, why);
        }
    }
    if recipe.outputs.is_empty() {
        report.add(
            "/outputs".into(),
            K::NoOutputs,
            "the recipe",
            "it gives no outputs",
        );
    }

    // Each node: its id, the node it names, where it runs, and its parameters.
    let mut found: Vec<Option<Found>> = Vec::with_capacity(recipe.nodes.len());
    for (i, use_) in recipe.nodes.iter().enumerate() {
        let (id, at) = (use_.id.as_str(), node_at(&use_.id));
        let id_path = node_path(i, "/id");
        if !is_name(id) {
            report.add(
                id_path,
                K::BadName,
                &at,
                "an id can't be empty or hold a `.`",
            );
        } else if recipe.nodes[..i].iter().any(|u| u.id == id) {
            report.add(id_path, K::DuplicateName, &at, "another node has this id");
        } else if recipe.inputs.contains_key(id) {
            report.add(
                id_path,
                K::DuplicateName,
                &at,
                "the recipe has an input of this name",
            );
        }
        let versions = catalog.versions(&use_.node);
        let wanted = |n: &&dyn Node| {
            use_.version
                .as_ref()
                .is_none_or(|v| v.matches(&n.descriptor().version))
        };
        let newest = versions
            .iter()
            .copied()
            .filter(wanted)
            .max_by(|a, b| a.descriptor().version.cmp(&b.descriptor().version));
        let Some(node) = newest else {
            if versions.is_empty() {
                let why = format!("no node `{}` is registered", use_.node);
                report.add(node_path(i, "/node"), K::UnknownNode, &at, why);
            } else {
                let mut have: Vec<&semver::Version> =
                    versions.iter().map(|n| &n.descriptor().version).collect();
                have.sort();
                let have: Vec<String> = have.iter().map(ToString::to_string).collect();
                let asked = use_
                    .version
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                let why = format!(
                    "`{}` has no version `{asked}`; it has {}",
                    use_.node,
                    listed(have.iter().map(String::as_str))
                );
                report.add(node_path(i, "/version"), K::NoVersion, &at, why);
            }
            found.push(None);
            continue;
        };
        let descriptor = node.descriptor().clone();
        if descriptor.backends.gpu() && !descriptor.backends.cpu() && !target.gpu {
            let why = format!("`{}` runs on a GPU alone, and there is none", descriptor.id);
            report.add(node_path(i, "/node"), K::NeedsGpu, &at, why);
        }
        if target.live && !descriptor.live {
            let why = format!("`{}` may not run live", descriptor.id);
            report.add(node_path(i, "/node"), K::NotLive, &at, why);
        }
        for name in use_.inputs.keys() {
            if !descriptor.inputs.iter().any(|p| p.name == name.as_str()) {
                let names = descriptor.inputs.iter().map(|p| &*p.name);
                let why = format!(
                    "`{}` has no such input; its inputs are {}",
                    descriptor.id,
                    listed(names)
                );
                let path = node_path(i, &format!("/inputs/{}", token(name)));
                report.add(path, K::UnknownPort, &port_at(id, name), why);
            }
        }
        let parameters = serde_json::Value::Object(use_.parameters.clone());
        let faults = schema::validate(&descriptor.parameters, &parameters);
        let place = |pointer: &str| match pointer {
            "" => (node_path(i, "/parameters"), format!("{at}, parameters")),
            p => (
                node_path(i, &format!("/parameters{p}")),
                format!("{at}, parameters at `{p}`"),
            ),
        };
        let step = if faults.is_empty() {
            match node.prepare(&parameters) {
                Ok(step) => Some(step),
                Err(e) => {
                    let (path, at) = place(pointer_of(&e).unwrap_or(""));
                    report.add(path, K::Parameters, &at, e.message());
                    None
                }
            }
        } else {
            for fault in faults {
                let (path, at) = place(&fault.pointer);
                report.add(path, K::Parameters, &at, fault.message);
            }
            None
        };
        found.push(Some(Found { descriptor, step }));
    }

    // What feeds each node's inputs, when it resolves. A reference to a node that isn't
    // there resolves to nothing, silently: that node's problem is reported already.
    let index_of = |id: &str| recipe.nodes.iter().position(|u| u.id == id);
    let resolve = |text: &str| -> Result<Resolved, Option<String>> {
        match Reference::parse(text) {
            Reference::Input(name) => match inputs.iter().position(|(n, _)| n == name) {
                Some(k) => Ok(Resolved::Input(k)),
                None => {
                    let names = listed(inputs.iter().map(|(n, _)| n.as_str()));
                    Err(Some(format!(
                        "`{name}` is no input of the recipe; its inputs are {names}"
                    )))
                }
            },
            Reference::Output { node, port } => {
                let Some(n) = index_of(node) else {
                    return Err(Some(format!("`{text}` names no node of the recipe")));
                };
                let Some(f) = &found[n] else { return Err(None) };
                let outputs = &f.descriptor.outputs;
                match outputs.iter().position(|p| p.name == port) {
                    Some(o) => Ok(Resolved::Output(n, o)),
                    None => {
                        let names = listed(outputs.iter().map(|p| &*p.name));
                        Err(Some(format!(
                            "`{node}` has no output `{port}`; its outputs are {names}"
                        )))
                    }
                }
            }
        }
    };
    let mut feeds: Vec<Vec<Option<Resolved>>> = Vec::with_capacity(recipe.nodes.len());
    for (i, (use_, f)) in recipe.nodes.iter().zip(&found).enumerate() {
        let Some(f) = f else {
            feeds.push(Vec::new());
            continue;
        };
        let mut sources = Vec::with_capacity(f.descriptor.inputs.len());
        for port in &f.descriptor.inputs {
            let path = node_path(i, &format!("/inputs/{}", token(&port.name)));
            let at = port_at(&use_.id, &port.name);
            sources.push(match use_.inputs.get(&*port.name) {
                None => {
                    report.add(path, K::Unfed, &at, "nothing feeds it");
                    None
                }
                Some(text) => match resolve(text) {
                    Ok(source) => Some(source),
                    Err(why) => {
                        if let Some(why) = why {
                            report.add(path, K::BadReference, &at, why);
                        }
                        None
                    }
                },
            });
        }
        feeds.push(sources);
    }

    // The order: each node after those that feed it, ties kept in the recipe's order. A
    // cycle is reported from its first node in the recipe, in the order data flows.
    let n = recipe.nodes.len();
    let depends = |i: usize| -> Vec<usize> {
        let upstream = feeds[i].iter().filter_map(|s| match s {
            Some(Resolved::Output(from, _)) => Some(*from),
            _ => None,
        });
        upstream.collect()
    };
    let mut placed = vec![false; n];
    let mut order = Vec::with_capacity(n);
    while let Some(start) = (0..n).find(|&i| !placed[i]) {
        if let Some(i) = (0..n).find(|&i| !placed[i] && depends(i).iter().all(|&d| placed[d])) {
            placed[i] = true;
            order.push(i);
            continue;
        }
        // Every node left waits on another: walk back along what each waits on to a node
        // seen before.
        let mut path = vec![start];
        let cycle = loop {
            let last = *path.last().expect("the walk starts with a node");
            let next = depends(last).into_iter().find(|&d| !placed[d]);
            let next = next.expect("a node left waits on another left");
            if let Some(at) = path.iter().position(|&p| p == next) {
                break path[at..].to_vec();
            }
            path.push(next);
        };
        let mut flow: Vec<usize> = cycle.iter().rev().copied().collect();
        let first = (0..flow.len())
            .min_by_key(|&k| flow[k])
            .expect("a loop has a node");
        flow.rotate_left(first);
        flow.push(flow[0]);
        let arrows: Vec<String> = flow
            .iter()
            .map(|&i| format!("`{}`", recipe.nodes[i].id))
            .collect();
        let why = format!("its nodes {} form a cycle", arrows.join(" → "));
        report.add(node_path(flow[0], ""), K::Cycle, "the recipe", why);
        // Its nodes are set aside, so what they feed is still ordered, and left unchecked.
        for &i in &cycle {
            placed[i] = true;
        }
    }

    // Each input's type against what feeds it, in order, so that every source's type is
    // known first. A node fed by a problem is left unchecked, to report each problem once.
    let mut types: Vec<Option<Vec<PortType>>> = vec![None; n];
    for &i in &order {
        let Some(f) = &found[i] else { continue };
        let mut given = Vec::with_capacity(f.descriptor.inputs.len());
        for (port, source) in f.descriptor.inputs.iter().zip(&feeds[i]) {
            let ty = match source {
                Some(Resolved::Input(k)) => Some(inputs[*k].1).filter(PortType::is_concrete),
                Some(Resolved::Output(from, o)) => types[*from].as_ref().map(|t| t[*o]),
                None => None,
            };
            if let Some(ty) = ty
                && !port.ty.accepts(&ty)
            {
                let text = &recipe.nodes[i].inputs[&*port.name];
                let path = node_path(i, &format!("/inputs/{}", token(&port.name)));
                let why = format!("it takes {}, but `{text}` gives {ty}", port.ty);
                report.add(
                    path,
                    K::WrongType,
                    &port_at(&recipe.nodes[i].id, &port.name),
                    why,
                );
            }
            given.push(ty.filter(|t| port.ty.accepts(t)));
        }
        if given.iter().all(Option::is_some) {
            let given: Vec<PortType> = given.into_iter().flatten().collect();
            types[i] = Some(f.descriptor.output_types(&given));
        }
    }

    // The recipe's outputs.
    let mut outputs = Vec::with_capacity(recipe.outputs.len());
    for (name, text) in &recipe.outputs {
        let (path, at) = (
            format!("/outputs/{}", token(name)),
            format!("output `{name}`"),
        );
        match resolve(text) {
            Ok(Resolved::Output(from, o)) => outputs.push((name.clone(), from, o)),
            Ok(Resolved::Input(_)) => {
                let why = format!("`{text}` is an input; an output comes from a node, `node.port`");
                report.add(path, K::BadReference, &at, why);
            }
            Err(Some(why)) => report.add(path, K::BadReference, &at, why),
            Err(None) => {}
        }
    }

    if !report.0.is_empty() {
        return Err(Problems {
            recipe: recipe.name.clone(),
            problems: report.0,
        });
    }

    // No problems: every node is found and prepared, every input fed, every type known.
    let position = |i: usize| {
        order
            .iter()
            .position(|&o| o == i)
            .expect("every node is in order")
    };
    let nodes = order
        .iter()
        .map(|&i| {
            let f = found[i].take().expect("every node is found");
            let sources = feeds[i]
                .iter()
                .map(|s| match s.expect("every input is fed") {
                    Resolved::Input(k) => Source::Input(k),
                    Resolved::Output(from, port) => Source::Output {
                        node: position(from),
                        port,
                    },
                });
            CheckedNode {
                id: recipe.nodes[i].id.clone(),
                index: i,
                descriptor: f.descriptor,
                step: f.step.expect("every node is prepared"),
                sources: sources.collect(),
                outputs: types[i].clone().expect("every type is known"),
            }
        })
        .collect();
    let outputs = outputs
        .into_iter()
        .map(|(name, from, port)| CheckedOutput {
            ty: types[from].as_ref().expect("every type is known")[port],
            name,
            node: position(from),
            port,
        })
        .collect();
    Ok(Checked {
        name: recipe.name.clone(),
        inputs,
        nodes,
        outputs,
    })
}
