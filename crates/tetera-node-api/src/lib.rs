//! What a processing node is, for the engine (`tetera-pipeline`), the stock nodes and every
//! extension: its ports and their values, on the host or a GPU; its descriptor and
//! parameters; and recipes, which join nodes into a graph. The decisions behind it are
//! ADR-0009.
//!
//! **Frozen** at the extension API's `1.0.0-alpha.1`, by P0.14 on 2026-12-22, and at its
//! `1.0.0`, for every 1.x, by P2.23 on 2026-12-27 (ADR-0035): a 1.x may add to what this
//! crate makes public, and keeps what it has. Each change is a phase of its own, run while
//! no phase that uses it is in progress: it bumps that version, and updates every
//! implementation and caller with it (plan §7.5).
//!
//! - [`port`]: what a port carries, [`PortType`], and a node's [`PortSpec`]s;
//! - [`value`]: the [`Value`]s on ports: raw mosaics, images of `u8`, `u16` and `f32`,
//!   masks, scalars, tables and encoded images on the host, and rasters on a GPU behind
//!   [`DeviceBuffer`];
//! - [`node`]: a node's [`Descriptor`], and the [`Node`] and [`Step`] traits: a node is
//!   prepared once with its parameters into a step, which runs on one set of inputs after
//!   another;
//! - [`recipe`]: [`Recipe`]s, as JSON with a published schema;
//! - [`check`](mod@check): a recipe checked against the nodes there are, every
//!   [`Problem`] with its JSON path.
//!
//! A toy node, prepared and run:
//!
//! ```
//! use tetera_node_api::{
//!     node, Context, Descriptor, Node, PortSpec, PortType, Step, Value, Version,
//! };
//!
//! #[derive(serde::Deserialize, schemars::JsonSchema)]
//! struct Gain {
//!     /// The factor.
//!     gain: f64,
//! }
//!
//! struct Scale(Descriptor);
//! struct ScaleStep(f64);
//!
//! impl Node for Scale {
//!     fn descriptor(&self) -> &Descriptor {
//!         &self.0
//!     }
//!
//!     fn prepare(&self, parameters: &serde_json::Value) -> tetera_core::Result<Box<dyn Step>> {
//!         let p: Gain = node::parameters(parameters)?;
//!         Ok(Box::new(ScaleStep(p.gain)))
//!     }
//! }
//!
//! impl Step for ScaleStep {
//!     fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> tetera_core::Result<Vec<Value>> {
//!         let [Value::Scalar(x)] = inputs else { unreachable!("the check gives one scalar") };
//!         Ok(vec![Value::Scalar(x * self.0)])
//!     }
//! }
//!
//! let scale = Scale(
//!     Descriptor::new("toy.scale", Version::new(1, 0, 0), "Scales a number.")
//!         .input(PortSpec::new("x", PortType::Scalar, "A number."))
//!         .output(PortSpec::new("y", PortType::Scalar, "It, scaled."))
//!         .parameters::<Gain>(),
//! );
//! scale.descriptor().check()?;
//! let out = node::run_once(&scale, &serde_json::json!({"gain": 3}), &Context::cpu(), &[&Value::Scalar(2.0)])?;
//! assert_eq!(out, [Value::Scalar(6.0)]);
//! # Ok::<(), tetera_core::Error>(())
//! ```

pub mod check;
pub mod node;
pub mod port;
pub mod recipe;
pub mod value;

pub use check::{
    Catalog, Checked, CheckedNode, CheckedOutput, Problem, ProblemKind, Problems, Source, Target,
    check,
};
pub use node::{Backends, Context, Descriptor, NoParameters, Node, Step};
pub use port::{Channels, Encoding, PortSpec, PortType, SampleType};
pub use recipe::{NodeUse, Recipe, Reference};
pub use semver::{Version, VersionReq};
pub use value::{
    AnyImage, DeviceBuffer, DeviceValue, Encoded, Gpu, Image, Mask, Mosaic, Raster, RasterKind,
    Sample, Sites, Table, Value,
};
