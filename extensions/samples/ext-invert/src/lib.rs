//! A sample extension: one node, `samples.invert`, which inverts an image, each sample the
//! largest value less the sample. It is written against `tetera-ext-api` alone, as anyone's
//! extension would be (plan §4.2), and the server installs it as the extension
//! `org.tetera.samples.invert` when it is built with its `samples` feature (ADR-0015). The
//! layer check refuses any dependency of a crate under `extensions/` but `tetera-ext-api`.
//!
//! - **Its input and output:** one image, of any channels, of `u8`, `u16` or `f32` samples.
//!   The output is of the input's type.
//! - **Its parameter, `maximum`:** the samples' largest value. By default it is their type's:
//!   255 for `u8`, 65,535 for `u16` and 1 for `f32`, so a 12-bit image in `u16` takes 4,095.
//!   For an integer type it is a whole number no larger than the type's, and a sample above
//!   it inverts to 0.
//! - **Where it runs:** on the CPU, and live, as it is quick. Tetera's sample ran on the GPU
//!   too, with a kernel of its own that the host loaded for it. A step here is given its GPU
//!   to copy rasters to and from, and no way to run a kernel, so this node runs on the CPU
//!   alone. In a recipe on the GPU the engine copies its image to the host and back.
//!
//! Installed as the server installs it, found in the registry, and run once:
//!
//! ```
//! use tetera_ext_api::node::{AnyImage, Channels, Context, Image, Value, node};
//! use tetera_ext_api::prelude::*;
//! use tetera_ext_api::serde_json::json;
//!
//! let mut registrar = Registrar::new();
//! let about = About::new("org.tetera.samples.invert", "Invert", Version::new(0, 1, 0));
//! registrar.install(&extension::from_fn(about, ext_invert::register))?;
//! let invert = registrar.nodes().find(ext_invert::ID, None)?;
//!
//! let grey = Value::from(Image::new(3, 1, Channels::One, vec![0u8, 55, 255])?);
//! let out = node::run_once(&**invert, &json!({}), &Context::cpu(), &[&grey])?;
//! let [Value::Image(AnyImage::U8(inverted))] = &out[..] else { unreachable!() };
//! assert_eq!(inverted.samples(), [255, 200, 0]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::sync::{Arc, LazyLock};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::node::node::{parameters, wrong_at};
use tetera_ext_api::node::{
    AnyImage, Context, Descriptor, Image, Node, PortSpec, PortType, Sample, Step, Value, Version,
};
use tetera_ext_api::schemars::JsonSchema;
use tetera_ext_api::serde::Deserialize;
use tetera_ext_api::serde_json;

/// The node's ID: lower-case words joined by dots, the first its provider's.
pub const ID: &str = "samples.invert";

/// Registers what this extension provides, as the server installs it: as the extension
/// `org.tetera.samples.invert` (ADR-0015), the node [`InvertNode`].
pub fn register(r: &mut Registrar) -> Result<()> {
    r.node(Arc::new(InvertNode))
}

/// `samples.invert`'s parameters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
pub struct InvertParameters {
    /// The samples' largest value: by default their type's, 255 for u8, 65,535 for u16 and 1
    /// for f32. A 12-bit image in u16 takes 4,095. For u8 and u16 it is a whole number no
    /// larger than the type's.
    #[serde(default)]
    pub maximum: Option<f64>,
}

/// `samples.invert`: each sample of an image, the largest value less the sample.
#[derive(Debug, Clone, Copy)]
pub struct InvertNode;

static DESCRIPTOR: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        ID,
        Version::new(1, 0, 0),
        "An image inverted: each sample, the largest value less the sample.",
    )
    .input(PortSpec::new(
        "image",
        PortType::ANY_IMAGE,
        "The image, of u8, u16 or f32.",
    ))
    .output(
        PortSpec::new(
            "image",
            PortType::ANY_IMAGE,
            "It inverted, its channels and its samples' type kept.",
        )
        .following("image"),
    )
    .parameters::<InvertParameters>()
    .live()
});

impl Node for InvertNode {
    fn descriptor(&self) -> &Descriptor {
        &DESCRIPTOR
    }

    fn prepare(&self, given: &serde_json::Value) -> Result<Box<dyn Step>> {
        let p: InvertParameters = parameters(given)?;
        if let Some(maximum) = p.maximum
            && !(maximum.is_finite() && maximum > 0.0)
        {
            return Err(wrong_at(
                "/maximum",
                format!("a maximum is a number above 0, not {maximum}"),
            ));
        }
        Ok(Box::new(Inverting { maximum: p.maximum }))
    }
}

/// `samples.invert` prepared with its maximum, if one was given.
struct Inverting {
    maximum: Option<f64>,
}

impl Inverting {
    /// The maximum for samples of an integer type whose largest is `largest`: a whole number
    /// no larger, or why not, as
    /// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind).
    fn whole(&self, largest: f64) -> Result<f64> {
        let maximum = self.maximum.unwrap_or(largest);
        if maximum > largest || maximum.fract() != 0.0 {
            return Err(Error::invalid_argument(format!(
                "{ID}'s maximum, {maximum}, isn't a whole number up to {largest}, as its \
                 image's samples are"
            )));
        }
        Ok(maximum)
    }
}

impl Step for Inverting {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Image(image)] = inputs else {
            // The checks before a step runs promise it one image, on the host.
            let given: Vec<String> = inputs.iter().map(|v| v.port_type().to_string()).collect();
            return Err(Error::internal(format!(
                "{ID} was given {}",
                given.join(" and ")
            )));
        };
        let out: AnyImage = match image {
            AnyImage::U8(image) => {
                let maximum = self.whole(f64::from(u8::MAX))? as u8;
                inverted(image, |v| maximum.saturating_sub(v))?.into()
            }
            AnyImage::U16(image) => {
                let maximum = self.whole(f64::from(u16::MAX))? as u16;
                inverted(image, |v| maximum.saturating_sub(v))?.into()
            }
            AnyImage::F32(image) => {
                let maximum = self.maximum.unwrap_or(1.0) as f32;
                inverted(image, |v| maximum - v)?.into()
            }
        };
        Ok(vec![Value::Image(out)])
    }
}

/// `image` with `invert` of each of its samples, its rows packed: its padding isn't read.
fn inverted<T: Sample>(image: &Image<T>, invert: impl Fn(T) -> T) -> Result<Image<T>> {
    let row = image.width() as usize * image.channels().count();
    let mut samples = Vec::with_capacity(row * image.height() as usize);
    for samples_of in image.rows() {
        samples.extend(samples_of.iter().map(|&v| invert(v)));
    }
    Image::new(image.width(), image.height(), image.channels(), samples)
}

#[cfg(test)]
mod tests;
