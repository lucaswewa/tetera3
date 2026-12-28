//! Colour (P3.07): the workflows `white_balance` and `colour_matrix`, kept as the current
//! set's colour part; and the nodes `tetera.isp.white-balance`, on the mosaic, and
//! `tetera.isp.colour-matrix`, after demosaicing. Empty until P3.07.

use crate::Isp;
use std::sync::Arc;
use tetera_acquire::Shape;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_ext_api::node::Recipe;

/// Registers this module's nodes and workflows, reading `isp`'s sets: none until P3.07.
pub fn register(_r: &mut Registrar, _isp: &Arc<Isp>) -> Result<()> {
    Ok(())
}

/// `recipe` with this module's steps put in, for previews of `shape`: as it came until
/// P3.07.
pub fn preview(_isp: &Isp, recipe: Recipe, _shape: &Shape) -> Result<Recipe> {
    Ok(recipe)
}
