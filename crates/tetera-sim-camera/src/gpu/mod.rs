//! The camera's rendering on the GPU: defocus, the sensor's noise and the mosaic, each beside
//! its CPU twin. Declared by P1.00, its hook put here by P1.13, and filled by P1.22, which
//! owns this folder: the camera asks [`renderer`] for what draws its frames as it is made, so
//! a renderer given here draws them with nothing outside this folder changed.

use crate::render::Renderer;
use std::sync::Arc;

/// What draws the camera's frames on the GPU, if there is one: none until P1.22, so the CPU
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
