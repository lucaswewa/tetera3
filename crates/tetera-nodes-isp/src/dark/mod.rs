//! Master darks (P3.06): the workflow `dark`, frames averaged with the light off at each
//! exposure and gain the camera is used at; and the node `tetera.isp.dark`, which subtracts
//! the current set's from each frame. Empty until P3.06.

use crate::Isp;
use std::sync::Arc;
use tetera_acquire::Shape;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_ext_api::node::Recipe;

/// Registers this module's nodes and workflows, reading `isp`'s sets: none until P3.06.
pub fn register(_r: &mut Registrar, _isp: &Arc<Isp>) -> Result<()> {
    Ok(())
}

/// `recipe` with this module's steps put in, for previews of `shape`: as it came until
/// P3.06.
pub fn preview(_isp: &Isp, recipe: Recipe, _shape: &Shape) -> Result<Recipe> {
    Ok(recipe)
}
