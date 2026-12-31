//! The deep-zoom pyramid (P4.04, ADR-0052, docs/phases/m4.md): a mosaic written as DZI, its
//! descriptor the artifact `mosaic.dzi` and each tile a part of it,
//! `mosaic_files/<level>/<column>_<row>.jpeg` (P4.11), a band of tile rows at a time, so that
//! its memory is bounded by the mosaic's width.
//!
//! Declared empty by M4's kickoff, for P4.04 to fill in.
