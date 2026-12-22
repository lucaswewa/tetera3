//! Simulated specimens (plan §4.3): procedural H&E tissue, sparse blobs on a clear
//! background, and an image loaded as a slide, each endless, by tiles, deterministic by seed,
//! with its ground truth.
//!
//! P1.00 made this skeleton, with the [`gpu`] module; P1.02 fills it on the CPU, and P1.22
//! fills [`gpu`]. It registers nothing: the simulated camera draws its specimens (P1.13).

pub mod gpu;
