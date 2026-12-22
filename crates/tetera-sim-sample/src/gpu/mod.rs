//! The specimens' rendering on the GPU, beside its CPU twin. Declared by P1.00, its hook put
//! here by P1.02, and filled by P1.22, which owns this folder: every specimen asks
//! [`renderer`] for what draws its tiles as it is made, through [`crate::Options::new`], so
//! a renderer given here draws them with nothing outside this folder changed.

use crate::Renderer;
use std::sync::Arc;

/// What draws the specimens' tiles on the GPU, if there is one: none until P1.22, so the CPU
/// draws them.
pub fn renderer() -> Option<Arc<dyn Renderer>> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn until_the_gpu_is_filled_the_cpu_draws() {
        assert!(super::renderer().is_none());
    }
}
