//! Simulated specimens (plan §4.3): what lies on the simulated slide, drawn at any place,
//! scale and depth, the same each time for the same configuration, with its ground truth.
//!
//! - **[`Specimen`]**, the trait a simulated camera draws through (P1.13), held as
//!   `Arc<dyn Specimen>` and drawn from any thread: [`Specimen::render`] gives a [`View`]'s
//!   [`Transmittance`], linear light, each pixel the average of what it covers; the ground
//!   truth is its [`Nucleus`]es, its outline ([`Specimen::tissue`]) and its section's height
//!   and thickness.
//! - **The specimens:** [`Tissue`], a section stained with haematoxylin and eosin, Tetera's
//!   model ([`he`]); [`Blobs`], sparse blobs on clear glass, like OpenFlexure's default,
//!   microscope's; [`SlideImage`], a picture laid on the slide; [`Glass`]; and the
//!   calibration targets, a stage micrometer and a colour chart, Tetera's ([`targets`],
//!   P3.08). Each is endless, and [`SpecimenConfig`] names one.
//! - **Dust on the slide** ([`dust`], P3.08): specks over whatever specimen lies there,
//!   moving with it.
//! - **Tiles:** each draws its views from tiles at levels of detail, kept in an LRU cache
//!   ([`tiles`]); a tile is a [`Patch`] of a level's pixels, which [`Specimen::draw`] draws on
//!   the CPU, to the same bits whichever patch holds a pixel, so tiles meet without a seam.
//! - **The GPU's hook:** a specimen's tiles are drawn by the [`Renderer`] that
//!   [`gpu::renderer`] gives as it is made: the GPU's, once the host has installed it
//!   ([`gpu`], P1.22), and until then none, so the CPU draws them.
//!
//! **The slide's plane** is in µm, x to the right and y down, as the camera sees the slide;
//! depths are µm above the section's lower face, which lies on its [`Surface`].
//!
//! P1.00 made this crate's skeleton; P1.02 filled it, porting Tetera's H&E model, noise,
//! surface, rendering and tile cache, and microscope's blobs and pictures. It registers
//! nothing.

pub mod blobs;
pub mod colour;
pub mod config;
pub mod dust;
pub mod glass;
pub mod gpu;
pub mod he;
pub mod noise;
pub mod render;
pub mod slide;
pub mod specimen;
pub mod surface;
pub mod targets;
pub mod tiles;
pub mod tissue;

pub use blobs::{BlobConfig, Blobs};
pub use config::SpecimenConfig;
pub use dust::{Dusted, SlideDust};
pub use glass::{Glass, GlassConfig};
pub use he::{Piece, Stain};
pub use slide::{Layout, Picture, SlideConfig, SlideImage};
pub use specimen::{
    Area, Depth, Kind, LAYER, LEAST_PIXEL, MOST_AREA_MM2, MOST_PIXELS, Nucleus, Patch, REACH,
    Renderer, Specimen, THIN, Transmittance, View,
};
pub use surface::Surface;
pub use targets::{Target, TargetConfig, TargetKind};
pub use tiles::{COARSEST, CacheStats, FINEST, Options, TILE};
pub use tissue::{Tissue, TissueConfig};
