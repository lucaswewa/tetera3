//! The stock nodes (plan §4.2, P1.14), which the server installs as the extension
//! `tetera.nodes-stock` (ADR-0015), and the default preview recipe.
//!
//! | Node | What it does | Where it runs |
//! |---|---|---|
//! | `tetera.bin` | A raw mosaic binned by 1 to 4, keeping its pattern | CPU, GPU |
//! | `tetera.superpixel` | A raw mosaic as RGB at half its size | CPU, GPU |
//! | `tetera.demosaic` | A raw mosaic as RGB, bilinear or Malvar–He–Cutler's | CPU, GPU |
//! | `tetera.resize` | An image resized | CPU, GPU |
//! | `tetera.display` | Levels and a tone curve, to bytes | CPU, GPU |
//! | `tetera.histogram` | An image's histogram for each channel | CPU |
//! | `tetera.raw_histogram` | A mosaic's histograms of red, green and blue | CPU |
//! | `tetera.jpeg` | Bytes, grey or RGB, as a JPEG | CPU |
//!
//! Crop and statistics are the pipeline's glue nodes, `tetera.crop` and
//! `tetera.statistics`, so this crate registers neither.
//!
//! **Twins.** On the CPU, a node runs `tetera-imaging`'s algorithm. On a CUDA device, it
//! runs `tetera-compute`'s stock kernel, which does the same arithmetic, so a recipe gives the
//! same result, bit for bit, on either: the twin tests hold each kernel to it. On a GPU that
//! isn't CUDA, a node runs its CPU twin, its rasters copied from that GPU and back.
//!
//! - [`raw`]: binning, the superpixel and demosaicing.
//! - [`resize`] and [`display`]: the size and the look of an image.
//! - [`histogram`]: histograms of an image or a mosaic.
//! - [`jpeg`]: JPEG, through `tetera-jpeg`.
//! - [`preview`]: the default preview recipe, and the recipe for a session's frames.
//!
//! A flat 12-bit mosaic, demosaiced and shown:
//!
//! ```
//! use serde_json::json;
//! use tetera_ext_api::core::frame::BayerPattern;
//! use tetera_node_api::node::run_once;
//! use tetera_node_api::{AnyImage, Channels, Context, Image, Mosaic, Value};
//! use tetera_nodes_stock::display::DisplayNode;
//! use tetera_nodes_stock::raw::DemosaicNode;
//!
//! let sites = Image::filled(8, 6, Channels::One, 4095u16)?;
//! let raw = Value::Raw(Mosaic::new(BayerPattern::Rggb, 12, sites)?);
//! let rgb = run_once(&DemosaicNode, &json!({}), &Context::cpu(), &[&raw])?;
//! let levels = json!({"levels": [{"black": 0, "white": 4095}]});
//! let shown = run_once(&DisplayNode, &levels, &Context::cpu(), &[&rgb[0]])?;
//! let [Value::Image(AnyImage::U8(image))] = &shown[..] else { unreachable!() };
//! assert_eq!((image.width(), image.height(), image.channels()), (8, 6, Channels::Three));
//! assert!(image.samples().iter().all(|&v| v == 255), "full scale is white");
//! # Ok::<(), tetera_ext_api::core::Error>(())
//! ```

pub mod display;
pub mod histogram;
pub mod jpeg;
pub mod preview;
pub mod raw;
pub mod resize;
mod step;

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_node_api::Node;

/// The stock nodes, in the order they register.
pub fn nodes() -> Vec<Arc<dyn Node>> {
    vec![
        Arc::new(raw::BinNode),
        Arc::new(raw::SuperpixelNode),
        Arc::new(raw::DemosaicNode),
        Arc::new(resize::ResizeNode),
        Arc::new(display::DisplayNode),
        Arc::new(histogram::HistogramNode),
        Arc::new(histogram::RawHistogramNode),
        Arc::new(jpeg::JpegNode),
    ]
}

/// Registers what this crate provides, as the server installs it: as the extension
/// `tetera.nodes-stock` (ADR-0015), the stock nodes.
pub fn register(r: &mut Registrar) -> Result<()> {
    nodes().into_iter().try_for_each(|node| r.node(node))
}
