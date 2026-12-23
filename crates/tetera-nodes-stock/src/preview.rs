//! The default preview recipe (P1.14), which the server gives P1.15's preview sessions: a
//! frame binned, demosaiced, resized to its viewport and shown through the display
//! transform, as a JPEG. `tetera-acquire`, at layer 2, can't depend on this crate, so the
//! server hands it [`recipe`] (ADR-0023).
//!
//! [`PREVIEW`] is the recipe for the simulated camera's frames, a 12-bit RGGB mosaic, shown
//! at 960 × 720. [`recipe`] makes it for a session's frames, its input `frame` and its output
//! `jpeg`, by setting its nodes' parameters:
//!
//! | Id | Node | What [`recipe`] sets |
//! |---|---|---|
//! | `bin` | `tetera.bin` | `factor`: how far the mosaic bins first, `tetera_imaging::bin_factor` |
//! | `rgb` | `tetera.demosaic` | nothing: it is Malvar, He and Cutler's |
//! | `fit` | `tetera.resize` | `width` and `height`: the preview's size, `tetera_imaging::fit` |
//! | `display` | `tetera.display` | `levels`: black at 0, white at the frame's full scale; the curve is sRGB's |
//! | `jpeg` | `tetera.jpeg` | `quality`; the subsampling is 4:2:0 |
//!
//! Grey and RGB frames skip binning and demosaicing; frames of bytes skip the display
//! transform too.
//!
//! ```
//! use tetera_ext_api::core::frame::{BayerPattern, PixelFormat};
//! use tetera_nodes_stock::preview;
//!
//! let sim = PixelFormat::Bayer16 { pattern: BayerPattern::Rggb, significant_bits: 12 };
//! assert_eq!(preview::recipe(sim, (960, 720), 1, 80)?, preview::default_recipe());
//!
//! // An 8-bit grey camera's frames, shown at 640 × 480: resized, and encoded.
//! let grey = preview::recipe(PixelFormat::Mono8, (640, 480), 1, 60)?;
//! let ids: Vec<&str> = grey.nodes.iter().map(|n| n.id.as_str()).collect();
//! assert_eq!(ids, ["fit", "jpeg"]);
//! # Ok::<(), tetera_ext_api::core::Error>(())
//! ```

use serde_json::json;
use tetera_ext_api::core::frame::PixelFormat;
use tetera_ext_api::core::{Error, Result};
use tetera_node_api::{Channels, NodeUse, PortType, Recipe, SampleType};

/// The default preview recipe, as JSON: for the simulated camera's frames, a mosaic of 12
/// bits, shown at 960 × 720, not binned, as a JPEG of quality 80.
pub const PREVIEW: &str = include_str!("preview.json");

/// The preview recipe's one input: the frame, or the part of it a session shows.
pub const INPUT: &str = "frame";

/// The preview recipe's one output: the JPEG.
pub const OUTPUT: &str = "jpeg";

/// [`PREVIEW`], read.
pub fn default_recipe() -> Recipe {
    Recipe::from_json(PREVIEW).expect("the preview recipe reads, as its tests check")
}

/// The preview recipe for frames of `format`, shown at `size`, their mosaic binned by `bin`
/// first, as JPEGs of `quality`: what a session's shape gives (ADR-0023). `size` is at least
/// 1 × 1, `bin` 1 to 4, and `quality` 1 to 100. A Bayer mosaic, grey and RGB, in bytes or in
/// words, are shown; RGBA and planes of floats are refused. `bin` binds only a mosaic.
pub fn recipe(format: PixelFormat, size: (u32, u32), bin: u32, quality: u8) -> Result<Recipe> {
    if size.0 == 0 || size.1 == 0 {
        return Err(Error::invalid_argument(format!(
            "a preview is at least 1 × 1, not {} × {}",
            size.0, size.1
        )));
    }
    if !(1..=4).contains(&bin) {
        return Err(Error::invalid_argument(format!(
            "a preview's mosaic bins by 1 to 4, not {bin}"
        )));
    }
    if !(1..=100).contains(&quality) {
        return Err(Error::invalid_argument(format!(
            "a preview's quality is 1 to 100, not {quality}"
        )));
    }
    let image = PortType::image;
    // What the recipe takes, and the bits of its words, if it is words.
    let (input, bits) = match format {
        PixelFormat::Bayer8 { .. } => (PortType::Raw, Some(8)),
        PixelFormat::Bayer16 {
            significant_bits, ..
        } => (PortType::Raw, Some(significant_bits)),
        PixelFormat::Mono8 => (image(Channels::One, SampleType::U8), None),
        PixelFormat::Rgb8 => (image(Channels::Three, SampleType::U8), None),
        PixelFormat::Mono16 { significant_bits } => (
            image(Channels::One, SampleType::U16),
            Some(significant_bits),
        ),
        PixelFormat::Rgb16 => (image(Channels::Three, SampleType::U16), Some(16)),
        other => {
            return Err(Error::invalid_argument(format!(
                "the preview shows Bayer mosaics, grey and RGB, not {other:?}"
            )));
        }
    };
    let mut recipe = default_recipe();
    recipe.inputs.insert(INPUT.to_owned(), input);
    if input == PortType::Raw {
        set(&mut recipe, "bin", "factor", json!(bin));
    } else {
        recipe.nodes.retain(|n| n.id != "bin" && n.id != "rgb");
        feed(&mut recipe, "fit", "image", INPUT);
    }
    match bits {
        Some(bits @ 1..=16) => {
            let white = (1u32 << bits) - 1;
            set(
                &mut recipe,
                "display",
                "levels",
                json!([{ "black": 0, "white": white }]),
            );
        }
        Some(bits) => {
            return Err(Error::invalid_argument(format!(
                "a frame's words carry 1 to 16 bits, not {bits}"
            )));
        }
        None => {
            recipe.nodes.retain(|n| n.id != "display");
            feed(&mut recipe, "jpeg", "image", "fit.image");
        }
    }
    set(&mut recipe, "fit", "width", json!(size.0));
    set(&mut recipe, "fit", "height", json!(size.1));
    set(&mut recipe, "jpeg", "quality", json!(quality));
    Ok(recipe)
}

/// The node `id` of the preview recipe.
fn node<'a>(recipe: &'a mut Recipe, id: &str) -> &'a mut NodeUse {
    (recipe.nodes.iter_mut())
        .find(|n| n.id == id)
        .expect("the preview recipe has the node")
}

/// Node `id`'s parameter `name` set to `value`.
fn set(recipe: &mut Recipe, id: &str, name: &str, value: serde_json::Value) {
    node(recipe, id).parameters.insert(name.to_owned(), value);
}

/// Node `id`'s input `name` fed from `from`.
fn feed(recipe: &mut Recipe, id: &str, name: &str, from: &str) {
    node(recipe, id)
        .inputs
        .insert(name.to_owned(), from.to_owned());
}
