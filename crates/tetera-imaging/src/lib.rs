//! Imaging algorithms, the CPU's reference of each, with rayon, on padded rows: Bayer planes
//! and demosaicing, binning and resizing, the display transform, histograms and line
//! profiles, and a test pattern with its PSNR.
//!
//! It has no entry point: the stock nodes use it for their own work (plan §4.2), and their
//! CUDA kernels are its twins (P1.14). So each algorithm:
//!
//! - **reads and writes padded rows,** [`ImageRef`] and [`MosaicRef`] in and [`ImageMut`]
//!   out, each row `stride` samples after the one above, as `tetera-node-api`'s images and
//!   the GPU's pitched buffers hold them; its `_into` form writes into the caller's buffer,
//!   and its plain form returns an [`Image`] or a [`Mosaic`];
//! - **runs on the rayon pool it is called in,** a row a task: wrap a call in
//!   `tetera-compute`'s `CpuBackend::install` to choose the pool;
//! - **keeps its arithmetic in a form a kernel can repeat,** and says so in its module:
//!   integers summed over powers of two, rounded once, or tables made on the host. Each is
//!   matched by a kernel that does the same to the bit: no float is rounded in a different
//!   order, and none is fused.
//!
//! ```
//! use tetera_core::frame::BayerPattern;
//! use tetera_imaging::{Curve, Demosaic, Histograms, Stretch, demosaic, display, pattern};
//!
//! # fn main() -> tetera_core::Result<()> {
//! // A test pattern sampled as a 12-bit sensor would, then demosaiced back.
//! let rgb = pattern::test_pattern(160, 120, 12);
//! let raw = tetera_imaging::bayer::mosaic(rgb.view(), BayerPattern::Rggb, 12)?;
//! let image: tetera_imaging::Image<u16> = demosaic(raw.view(), Demosaic::MalvarHeCutler)?;
//! assert!(pattern::psnr(rgb.view(), image.view(), raw.layout().max())? > 25.0);
//!
//! // Stretched to 8 bits for the screen, from its own histograms.
//! let histograms = Histograms::of_image(image.view(), raw.layout().max(), 256)?;
//! let transform = Stretch::default().transform(&histograms, Curve::Srgb)?;
//! let screen = display(image.view(), &transform)?;
//! assert_eq!((screen.width(), screen.height(), screen.channels()), (160, 120, 3));
//! # Ok(())
//! # }
//! ```

pub mod bayer;
pub mod demosaic;
pub mod display;
pub mod image;
pub mod mosaic;
pub mod pattern;
pub mod resize;
pub mod stats;

// M3's modules, declared here empty by its kickoff, so that each phase owns only its own
// folder (plan §7.3): [`register`] and [`focus`], P3.01's; [`correct`], P3.06's; [`colour`]
// and [`denoise`], P3.07's.
pub mod colour;
pub mod correct;
pub mod denoise;
pub mod focus;
pub mod register;

pub use bayer::{BayerPlanes, bin, bin_into, split, split_into, superpixel, superpixel_into};
pub use demosaic::{Demosaic, demosaic, demosaic_into};
pub use display::{Curve, DisplayTransform, Levels, Stretch, TABLE_SIZE, display, display_into};
pub use image::{Image, ImageMut, ImageRef, Integer, Sample};
pub use mosaic::{BinMode, Mosaic, MosaicLayout, MosaicRef, mirror};
pub use resize::{Resize, ResizeAxis, WEIGHT_ONE, bin_factor, fit, resize, resize_into};
pub use stats::{
    Histograms, Line, Profile, Saturation, mosaic_profile, profile, saturation, saturation_into,
};
