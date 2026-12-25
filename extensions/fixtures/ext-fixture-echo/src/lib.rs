//! A fixture for the ABI's tests (P2.10b): the extension `org.example.echo`, whose nodes
//! take frames and images as the pipeline has them on the host, lent across ABI 1, and give
//! back theirs, which the host makes. It is written against `tetera-ext-api` as an
//! extension built into the server is, and exported as a library with
//! `tetera_ext_sdk::export!`; and it is built as an rlib too, so that its nodes run built in,
//! to compare with the same nodes run from its DLL.
//!
//! - `echo.copy`: each input given back as it is, at the output of its index, whatever its
//!   kind. Its ports say one image, as a pipeline gives one value to a port; run alone, it
//!   takes any values.
//! - `echo.invert`: an image inverted, each sample its type's greatest less it: 255, 65,535,
//!   or 1.0 for floats.
//! - `echo.invert_raw`: a mosaic inverted, as a camera gives one: each site its significant
//!   bits' greatest less it.
//! - `echo.count`: how many times it has run: a step keeps its state.
//!
//! Ported in part from Tetera's `extensions/fixtures/ext-fixture-echo`: its nodes that copy
//! and count. Those that misbehave are P2.10's: its crafted tables, and
//! `ext-fixture-numbers`.

use std::sync::Arc;
use tetera_ext_api::node::{
    AnyImage, Context, Image, Mosaic, PortSpec, PortType, Sample, Sites, Value,
};
use tetera_ext_api::prelude::*;
use tetera_ext_api::serde_json;

/// The extension's ID, as its package's manifest says it.
pub const ID: &str = "org.example.echo";

/// Its nodes, as its package's manifest provides them.
pub const NODES: [&str; 4] = ["echo.copy", "echo.count", "echo.invert", "echo.invert_raw"];

/// The extension, as its package's manifest says it.
pub fn about() -> About {
    About::new(ID, "Echo", Version::new(0, 1, 0))
}

/// Registers the fixture's nodes.
pub fn register(r: &mut Registrar) -> Result<()> {
    for node in nodes() {
        r.node(Arc::new(node))?;
    }
    Ok(())
}

tetera_ext_sdk::export!(about(), register);

/// A node of the fixture: its descriptor, and how it prepares its step.
struct Echo {
    descriptor: NodeDescriptor,
    prepare: fn() -> Box<dyn Step>,
}

impl Node for Echo {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.descriptor
    }

    fn prepare(&self, _: &serde_json::Value) -> Result<Box<dyn Step>> {
        Ok((self.prepare)())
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

/// `image` with `f` of each of its samples.
fn mapped<T: Sample>(image: &Image<T>, f: impl Fn(T) -> T) -> Result<Image<T>> {
    let samples = image.rows().flat_map(|row| row.iter().map(|&s| f(s)));
    Image::new(
        image.width(),
        image.height(),
        image.channels(),
        samples.collect(),
    )
}

/// The one input, which must be what `what` says.
fn one<'a>(inputs: &[&'a Value], what: &str) -> Result<&'a Value> {
    match inputs {
        [value] => Ok(value),
        _ => Err(Error::internal(format!(
            "it takes {what}, and was given {} values",
            inputs.len()
        ))),
    }
}

/// `image`, inverted.
fn invert(image: &AnyImage) -> Result<Value> {
    Ok(match image {
        AnyImage::U8(image) => mapped(image, |s| u8::MAX - s)?.into(),
        AnyImage::U16(image) => mapped(image, |s| u16::MAX - s)?.into(),
        AnyImage::F32(image) => mapped(image, |s| 1.0 - s)?.into(),
    })
}

/// `mosaic`, inverted within its significant bits.
fn invert_raw(mosaic: &Mosaic) -> Result<Value> {
    let bits = mosaic.significant_bits();
    let most = (1_u32 << bits) - 1;
    let sites: Sites = match mosaic.sites() {
        Sites::U8(sites) => mapped(sites, |s| (most - u32::from(s)) as u8)?.into(),
        Sites::U16(sites) => mapped(sites, |s| (most - u32::from(s)) as u16)?.into(),
    };
    Ok(Mosaic::new(mosaic.pattern(), bits, sites)?.into())
}

/// The fixture's nodes.
fn nodes() -> Vec<Echo> {
    let v1 = Version::new(1, 0, 0);
    let image = |summary: &'static str| PortSpec::new("image", PortType::ANY_IMAGE, summary);
    let raw = |summary: &'static str| PortSpec::new("raw", PortType::Raw, summary);
    vec![
        Echo {
            descriptor: NodeDescriptor::new("echo.copy", v1.clone(), "Its inputs, as they are.")
                .input(image("An image, or any values run alone."))
                .output(image("It, as it is.").following("image")),
            prepare: || step(|inputs| Ok(inputs.iter().map(|&v| v.clone()).collect())),
        },
        Echo {
            descriptor: NodeDescriptor::new("echo.invert", v1.clone(), "An image inverted.")
                .input(image("An image."))
                .output(
                    image("Each sample its type's greatest less it: 255, 65,535, or 1.0.")
                        .following("image"),
                ),
            prepare: || {
                step(|inputs| match one(inputs, "an image")? {
                    Value::Image(image) => Ok(vec![invert(image)?]),
                    other => Err(Error::internal(format!(
                        "it takes an image, and was given {}",
                        other.port_type()
                    ))),
                })
            },
        },
        Echo {
            descriptor: NodeDescriptor::new("echo.invert_raw", v1.clone(), "A mosaic inverted.")
                .input(raw("A mosaic, as a camera gives one."))
                .output(raw("Each site its significant bits' greatest less it.")),
            prepare: || {
                step(|inputs| match one(inputs, "a mosaic")? {
                    Value::Raw(mosaic) => Ok(vec![invert_raw(mosaic)?]),
                    other => Err(Error::internal(format!(
                        "it takes a mosaic, and was given {}",
                        other.port_type()
                    ))),
                })
            },
        },
        Echo {
            descriptor: NodeDescriptor::new("echo.count", v1, "Its runs counted.")
                .input(image("An image, which it doesn't look at."))
                .output(PortSpec::new(
                    "count",
                    PortType::Scalar,
                    "How many runs, this one too.",
                ))
                .stateful(),
            prepare: || {
                let mut runs = 0.0;
                step(move |_| {
                    runs += 1.0;
                    Ok(vec![Value::Scalar(runs)])
                })
            },
        },
    ]
}
