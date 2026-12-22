//! Nodes: what each declares, its [`Descriptor`], and how it runs. A [`Node`] is prepared
//! once with its parameters into a [`Step`], which then runs on one set of inputs after
//! another, with a [`Context`] that says where.

use crate::port::{PortSpec, PortType};
use crate::value::{Gpu, Value};
use schemars::JsonSchema;
use semver::Version;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;
use tetera_core::{Cancel, Error, Result};

/// Where a node's step can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Backends {
    /// On the CPU alone.
    Cpu,
    /// On a GPU alone.
    Gpu,
    /// On either.
    Both,
}

impl Backends {
    /// Whether it runs on the CPU.
    pub fn cpu(self) -> bool {
        matches!(self, Self::Cpu | Self::Both)
    }

    /// Whether it runs on a GPU.
    pub fn gpu(self) -> bool {
        matches!(self, Self::Gpu | Self::Both)
    }
}

/// What a node declares: its id and version, its ports, its parameters' JSON Schema, where
/// it runs, and whether it may run live. Its names are owned or static, so that a node in
/// code and one an extension describes at run time are the same type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Descriptor {
    /// Its id, lower-case words joined by dots, the first its provider's: `tetera.crop`.
    pub id: Cow<'static, str>,
    /// Its version: a recipe may ask for a range of them.
    #[schemars(with = "String")]
    pub version: Version,
    /// What it does, in a sentence.
    pub summary: Cow<'static, str>,
    /// Its inputs, in the order its step takes them.
    pub inputs: Vec<PortSpec>,
    /// Its outputs, in the order its step gives them.
    pub outputs: Vec<PortSpec>,
    /// Its parameters' JSON Schema, for an object.
    pub parameters: serde_json::Value,
    /// Where it runs.
    pub backends: Backends,
    /// Whether it may run in a live recipe, on every frame of a stream: it is quick, and
    /// gives its outputs from its latest inputs alone or from its own state.
    #[serde(default)]
    pub live: bool,
    /// Whether its step keeps state from one run to the next, as an average over frames
    /// does, so it must run every time, even on inputs that haven't changed.
    #[serde(default)]
    pub stateful: bool,
}

/// The parameters of a node that takes none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoParameters {}

impl Descriptor {
    /// A node with no ports yet, taking no parameters, on the CPU alone, not live.
    pub fn new(
        id: impl Into<Cow<'static, str>>,
        version: Version,
        summary: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            id: id.into(),
            version,
            summary: summary.into(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            parameters: schema::<NoParameters>(),
            backends: Backends::Cpu,
            live: false,
            stateful: false,
        }
    }

    /// The same, with `port` as its next input.
    pub fn input(mut self, port: PortSpec) -> Self {
        self.inputs.push(port);
        self
    }

    /// The same, with `port` as its next output.
    pub fn output(mut self, port: PortSpec) -> Self {
        self.outputs.push(port);
        self
    }

    /// The same, its parameters those of `P`, whose JSON Schema `schemars` makes.
    pub fn parameters<P: JsonSchema>(mut self) -> Self {
        self.parameters = schema::<P>();
        self
    }

    /// The same, running on `backends`.
    pub fn backends(mut self, backends: Backends) -> Self {
        self.backends = backends;
        self
    }

    /// The same, allowed to run live.
    pub fn live(mut self) -> Self {
        self.live = true;
        self
    }

    /// The same, keeping state from one run to the next.
    pub fn stateful(mut self) -> Self {
        self.stateful = true;
        self
    }

    /// Whether it is sound: an id of two or more lower-case words joined by dots; ports
    /// named by lower-case words, uniquely on each side; each output's type either complete
    /// schema within the subset of JSON Schema that [`tetera_core::schema`] checks: what
    /// schema within the subset of JSON Schema that a recipe's check supports: what
    /// `schemars` writes for Rust types (ADR-0009).
    pub fn check(&self) -> Result<()> {
        let bad = |why: String| {
            Err(Error::invalid_argument(format!(
                "node `{}`: {why}",
                self.id
            )))
        };
        if !self.id.split('.').all(is_word) || !self.id.contains('.') {
            return bad("an id is lower-case words joined by dots, such as `tetera.crop`".into());
        }
        for (side, ports) in [("input", &self.inputs), ("output", &self.outputs)] {
            for (i, port) in ports.iter().enumerate() {
                if !is_word(&port.name) {
                    return bad(format!("{side} `{}` isn't a lower-case word", port.name));
                }
                if ports[..i].iter().any(|p| p.name == port.name) {
                    return bad(format!("two {side}s are named `{}`", port.name));
                }
            }
        }
        for port in &self.outputs {
            match &port.follows {
                Some(input) if !self.inputs.iter().any(|p| p.name == *input) => {
                    return bad(format!(
                        "output `{}` follows `{input}`, which is no input",
                        port.name
                    ));
                }
                None if !port.ty.is_concrete() => {
                    return bad(format!(
                        "output `{}` leaves its type open, and follows no input",
                        port.name
                    ));
                }
                _ => {}
            }
        }
        if self.parameters.get("type").and_then(|t| t.as_str()) != Some("object") {
            return bad("its parameters' schema isn't for an object".into());
        }
        let refused = tetera_core::schema::unsupported(&self.parameters);
        if !refused.is_empty() {
            let why: Vec<String> = refused.into_iter().map(|f| f.message).collect();
            return bad(format!(
                "its parameters' schema can't be checked: {}",
                why.join("; ")
            ));
        }
        Ok(())
    }

    /// The types of its outputs, given the types of its inputs, in order.
    pub fn output_types(&self, inputs: &[PortType]) -> Vec<PortType> {
        self.outputs
            .iter()
            .map(|port| {
                let followed = port.follows.as_ref().and_then(|name| {
                    let i = self.inputs.iter().position(|p| p.name == *name)?;
                    inputs.get(i)
                });
                followed.map_or(port.ty, |ty| port.ty.following(ty))
            })
            .collect()
    }

    /// The types of `inputs`, if they are what its inputs take: one for each, in order.
    pub fn check_inputs(&self, inputs: &[&Value]) -> Result<Vec<PortType>> {
        if inputs.len() != self.inputs.len() {
            return Err(Error::invalid_argument(format!(
                "node `{}` takes {} inputs, not {}",
                self.id,
                self.inputs.len(),
                inputs.len()
            )));
        }
        let mut types = Vec::with_capacity(inputs.len());
        for (port, value) in self.inputs.iter().zip(inputs) {
            let ty = value.port_type();
            if !port.ty.accepts(&ty) {
                return Err(Error::invalid_argument(format!(
                    "node `{}`'s input `{}` takes {}, not {ty}",
                    self.id, port.name, port.ty
                )));
            }
            types.push(ty);
        }
        Ok(types)
    }

    /// Whether `outputs`, from inputs of `inputs`' types, are what it declares: one for
    /// each output, in order, each of the type [`Descriptor::output_types`] gives.
    pub fn check_outputs(&self, inputs: &[PortType], outputs: &[Value]) -> Result<()> {
        let expected = self.output_types(inputs);
        if outputs.len() != expected.len() {
            return Err(Error::internal(format!(
                "node `{}` gave {} outputs, not {}",
                self.id,
                outputs.len(),
                expected.len()
            )));
        }
        for ((port, ty), value) in self.outputs.iter().zip(&expected).zip(outputs) {
            let given = value.port_type();
            if !ty.accepts(&given) {
                return Err(Error::internal(format!(
                    "node `{}`'s output `{}` is {ty}, but it gave {given}",
                    self.id, port.name
                )));
            }
        }
        Ok(())
    }
}

/// Whether `w` is a lower-case word: letters, digits and `_`, at least one.
fn is_word(w: &str) -> bool {
    !w.is_empty()
        && w.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// `P`'s JSON Schema, as JSON.
fn schema<P: JsonSchema>() -> serde_json::Value {
    schemars::schema_for!(P).to_value()
}

/// What a step runs with: the GPU it runs on, if any, and a token that cancels a long run.
#[derive(Debug, Clone, Copy, Default)]
pub struct Context<'a> {
    gpu: Option<&'a dyn Gpu>,
    cancel: Option<&'a Cancel>,
}

impl<'a> Context<'a> {
    /// A run on the CPU.
    pub fn cpu() -> Self {
        Self::default()
    }

    /// A run on `gpu`.
    pub fn on_gpu(gpu: &'a dyn Gpu) -> Self {
        Self {
            gpu: Some(gpu),
            cancel: None,
        }
    }

    /// The same, cancelled by `cancel`.
    pub fn with_cancel(self, cancel: &'a Cancel) -> Self {
        Self {
            cancel: Some(cancel),
            ..self
        }
    }

    /// The GPU it runs on; none on the CPU.
    pub fn gpu(&self) -> Option<&'a dyn Gpu> {
        self.gpu
    }

    /// Whether the run has been cancelled: a long step looks now and then, and stops.
    pub fn cancelled(&self) -> bool {
        self.cancel.is_some_and(Cancel::is_cancelled)
    }
}

/// A node, as a registry holds it: its descriptor, and steps made from its parameters.
pub trait Node: Send + Sync {
    /// What it declares.
    fn descriptor(&self) -> &Descriptor;

    /// A step that runs it with `parameters`, a JSON object its schema describes, or why
    /// they won't do: [`parameters`] reads them, and [`wrong_at`] says where a value is
    /// wrong. A recipe's check prepares every node, so preparing does nothing slow: a step
    /// sets up anything costly on its first run.
    fn prepare(&self, parameters: &serde_json::Value) -> Result<Box<dyn Step>>;
}

/// A node prepared with its parameters, run on one set of inputs after another. It may
/// keep state from one run to the next, if its node says it is stateful.
pub trait Step: Send {
    /// Its outputs, from `inputs`: one value for each of its node's inputs, in order, each
    /// of a type its port takes. It gives one value for each output, in order, of the types
    /// [`Descriptor::output_types`] gives.
    ///
    /// **Where values are:** on a GPU (`context.gpu()` is some), its raster inputs are
    /// on that GPU, and it gives its raster outputs there. On the CPU, every value is on
    /// the host. Scalars, tables and encoded images are always on the host.
    fn run(&mut self, context: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>>;
}

/// `node` prepared with `parameters` and run once on `inputs`, its inputs and outputs
/// checked against its descriptor: for tests, and for callers that run a node alone.
pub fn run_once(
    node: &dyn Node,
    parameters: &serde_json::Value,
    context: &Context<'_>,
    inputs: &[&Value],
) -> Result<Vec<Value>> {
    let descriptor = node.descriptor();
    let types = descriptor.check_inputs(inputs)?;
    let outputs = node.prepare(parameters)?.run(context, inputs)?;
    descriptor.check_outputs(&types, &outputs)?;
    Ok(outputs)
}

/// `parameters` read as `P`, or serde's words for why not, such as ``missing field
/// `width` ``.
pub fn parameters<P: DeserializeOwned>(parameters: &serde_json::Value) -> Result<P> {
    P::deserialize(parameters).map_err(|e| Error::invalid_argument(e.to_string()))
}

/// Where in a node's parameters something is wrong: a JSON Pointer (RFC 6901), carried as
/// an error's source, so that a recipe's check places the problem by structure, not from
/// its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At(pub String);

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.as_str() {
            "" => f.write_str("at the whole"),
            pointer => write!(f, "at `{pointer}`"),
        }
    }
}

impl std::error::Error for At {}

/// An error in a node's parameters at `pointer`, a JSON Pointer such as `/width`.
pub fn wrong_at(pointer: impl Into<String>, message: impl Into<String>) -> Error {
    Error::invalid_argument(message).with_source(At(pointer.into()))
}

/// Where in its node's parameters `error` is, if it says.
pub fn pointer_of(error: &Error) -> Option<&str> {
    std::error::Error::source(error)?
        .downcast_ref::<At>()
        .map(|at| at.0.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::{Channels, SampleType};

    fn v1() -> Version {
        Version::new(1, 0, 0)
    }

    fn image(name: &'static str) -> PortSpec {
        PortSpec::new(name, PortType::ANY_IMAGE, "an image")
    }

    #[derive(Debug, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct Gain {
        /// The factor.
        gain: f64,
    }

    #[test]
    fn a_descriptor_gives_its_outputs_types_from_its_inputs() {
        let u8_image = PortType::Image {
            channels: None,
            sample: Some(SampleType::U8),
        };
        let d = Descriptor::new("test.convert", v1(), "converts")
            .input(image("image"))
            .input(PortSpec::new("gain", PortType::Scalar, "a gain"))
            .output(PortSpec::new("image", u8_image, "it in 8 bits").following("image"))
            .output(PortSpec::new("count", PortType::Scalar, "pixels"))
            .backends(Backends::Both)
            .live();
        d.check().unwrap();
        let rgb16 = PortType::image(Channels::Three, SampleType::U16);
        let rgb8 = PortType::image(Channels::Three, SampleType::U8);
        assert_eq!(
            d.output_types(&[rgb16, PortType::Scalar]),
            [rgb8, PortType::Scalar]
        );
        let json = serde_json::to_value(&d).unwrap();
        assert_eq!(json["version"], "1.0.0");
        assert_eq!(json["outputs"][0]["follows"], "image");
        assert_eq!(json["outputs"][0]["type"]["sample"], "u8");
        assert!(json["outputs"][1].get("follows").is_none());
        assert_eq!(
            (&json["backends"], &json["live"]),
            (&"both".into(), &true.into())
        );
        assert_eq!(serde_json::from_value::<Descriptor>(json).unwrap(), d);
        assert!(Backends::Both.cpu() && Backends::Both.gpu());
        assert!(!Backends::Cpu.gpu() && !Backends::Gpu.cpu());
    }

    #[test]
    fn a_descriptor_that_isnt_sound_is_refused() {
        let ok = || Descriptor::new("test.ok", v1(), "fine").input(image("image"));
        let message = |d: Descriptor| d.check().unwrap_err().to_string();
        for id in [
            "crop",
            "Test.Crop",
            "test..crop",
            "test.crop-it",
            ".crop",
            "test.",
        ] {
            assert!(Descriptor::new(id, v1(), "x").check().is_err(), "{id}");
        }
        assert!(Descriptor::new("tetera.crop_2", v1(), "x").check().is_ok());
        assert_eq!(
            message(ok().input(image("image"))),
            "node `test.ok`: two inputs are named `image`"
        );
        assert_eq!(
            message(ok().output(image("out"))),
            "node `test.ok`: output `out` leaves its type open, and follows no input"
        );
        assert_eq!(
            message(ok().output(image("out").following("picture"))),
            "node `test.ok`: output `out` follows `picture`, which is no input"
        );
        assert_eq!(
            message(ok().input(image("Big"))),
            "node `test.ok`: input `Big` isn't a lower-case word"
        );
        let twice = ok()
            .output(image("a").following("image"))
            .output(image("a").following("image"));
        assert_eq!(message(twice), "node `test.ok`: two outputs are named `a`");
        let mut numbers = ok();
        numbers.parameters = serde_json::json!({"type": "number"});
        assert_eq!(
            message(numbers),
            "node `test.ok`: its parameters' schema isn't for an object"
        );
        let mut patterned = ok();
        patterned.parameters = serde_json::json!({
            "type": "object",
            "properties": { "name": { "type": "string", "pattern": "^[a-z]+$" } },
        });
        assert_eq!(
            message(patterned),
            "node `test.ok`: its parameters' schema can't be checked: `pattern` at \
             `#/properties/name` is outside the subset of JSON Schema this check supports"
        );
        assert!(ok().output(image("out").following("image")).check().is_ok());
    }

    #[test]
    fn parameters_are_read_with_serdes_own_words_and_have_a_schema() {
        let gain: Gain = parameters(&serde_json::json!({"gain": 2.5})).unwrap();
        assert_eq!(gain.gain, 2.5);
        let err = |v| parameters::<Gain>(&v).unwrap_err().to_string();
        assert_eq!(err(serde_json::json!({})), "missing field `gain`");
        assert_eq!(
            err(serde_json::json!({"gain": 1.0, "offset": 2})),
            "unknown field `offset`, expected `gain`"
        );
        assert_eq!(
            err(serde_json::json!({"gain": "high"})),
            "invalid type: string \"high\", expected f64"
        );
        let d = Descriptor::new("test.gain", v1(), "gains").parameters::<Gain>();
        assert_eq!(d.parameters["properties"]["gain"]["type"], "number");
        let none = Descriptor::new("test.none", v1(), "nothing");
        assert_eq!(none.parameters["type"], "object");
        assert!(parameters::<NoParameters>(&serde_json::json!({})).is_ok());
        assert!(parameters::<NoParameters>(&serde_json::json!({"x": 1})).is_err());
    }

    #[test]
    fn a_node_says_where_in_its_parameters_they_are_wrong() {
        let e = wrong_at("/levels/0/black", "a level is at most the white");
        assert_eq!(pointer_of(&e), Some("/levels/0/black"));
        assert_eq!(e.message(), "a level is at most the white");
        let source = std::error::Error::source(&e).unwrap().to_string();
        assert_eq!(source, "at `/levels/0/black`");
        assert_eq!(At(String::new()).to_string(), "at the whole");
        assert_eq!(pointer_of(&Error::invalid_argument("no")), None);
    }

    #[test]
    fn a_context_says_where_a_step_runs_and_whether_it_is_cancelled() {
        let cancel = Cancel::new();
        let context = Context::cpu().with_cancel(&cancel);
        assert!(context.gpu().is_none() && !context.cancelled());
        cancel.cancel();
        assert!(context.cancelled());
        assert!(!Context::default().cancelled());
    }
}
