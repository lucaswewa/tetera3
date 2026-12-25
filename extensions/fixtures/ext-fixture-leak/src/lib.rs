//! A fixture for the ABI's tests (P2.10b): the extension `org.example.leak`, whose node
//! `leak.keep` gives its image as it is, and keeps it from one run to the next. A step built
//! into the server may keep what it is given, as the pipeline's values share their samples;
//! a library's step is lent its values for its call alone, and keeps a copy if it keeps
//! anything, so ABI 1 refuses this one's every run (ADR-0029).
//!
//! Ported from Tetera's `extensions/fixtures/ext-fixture-leak`, whose node lost memory on
//! each run for the soak to find; here it keeps its input instead, which the boundary
//! catches at once.

use std::sync::Arc;
use tetera_ext_api::node::{Context, PortSpec, PortType, Value};
use tetera_ext_api::prelude::*;
use tetera_ext_api::serde_json;

/// The extension's ID, as its package's manifest says it.
pub const ID: &str = "org.example.leak";

/// Registers the fixture's node.
pub fn register(r: &mut Registrar) -> Result<()> {
    r.node(Arc::new(Keep(keep())))
}

tetera_ext_sdk::export!(About::new(ID, "Leak", Version::new(0, 1, 0)), register);

/// `leak.keep`.
struct Keep(NodeDescriptor);

/// `leak.keep`'s descriptor.
fn keep() -> NodeDescriptor {
    let image = |summary: &'static str| PortSpec::new("image", PortType::ANY_IMAGE, summary);
    let summary = "Gives its image as it is, and keeps it.";
    NodeDescriptor::new("leak.keep", Version::new(1, 0, 0), summary)
        .input(image("An image."))
        .output(image("It, as it is.").following("image"))
        .stateful()
}

impl Node for Keep {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.0
    }

    fn prepare(&self, _: &serde_json::Value) -> Result<Box<dyn Step>> {
        Ok(Box::new(Kept(None)))
    }
}

/// The step, and the value it keeps.
struct Kept(Option<Value>);

impl Step for Kept {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [image] = inputs else {
            return Err(Error::internal(format!(
                "it takes one image, and was given {} values",
                inputs.len()
            )));
        };
        let kept = self.0.insert((*image).clone());
        Ok(vec![kept.clone()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::node::{Channels, Image};

    #[test]
    fn built_in_it_gives_its_image_as_it_is_and_keeps_it() {
        let mut step = Keep(keep()).prepare(&serde_json::json!({})).unwrap();
        let image = Image::new(2, 2, Channels::One, vec![0_u8, 7, 200, 255]).unwrap();
        let given = step.run(&Context::cpu(), &[&image.clone().into()]).unwrap();
        assert_eq!(given, [image.clone().into()]);
        drop(given);
        // Its samples still shared once what it gave is dropped: the step keeps them.
        let at = image.samples().as_ptr();
        let given_up = image.into_samples();
        assert_ne!(given_up.as_ptr(), at, "kept");
    }
}
