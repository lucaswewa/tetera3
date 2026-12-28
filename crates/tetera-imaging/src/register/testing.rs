//! What the unit tests of registration and sharpness share: frames of any format, made from
//! their samples, their rows padded as a camera's are.

use tetera_core::frame::{FrameLayout, PixelFormat, PixelView};

/// A frame's bytes, as a camera gives them.
pub(crate) struct Raw {
    layout: FrameLayout,
    data: Vec<u8>,
}

impl PixelView for Raw {
    fn layout(&self) -> &FrameLayout {
        &self.layout
    }

    fn data(&self) -> &[u8] {
        &self.data
    }
}

/// A `width × height` frame of `format`, its rows padded to [`FrameLayout::new`]'s stride:
/// sample `c` of pixel (`x`, `y`), or of plane `c` for planes of floats, is `f(x, y, c)`,
/// rounded for an integer format.
pub(crate) fn frame(
    format: PixelFormat,
    width: u32,
    height: u32,
    f: impl Fn(u32, u32, usize) -> f64,
) -> Raw {
    let layout = FrameLayout::new(format, width, height).expect("a layout");
    let mut data = vec![0u8; layout.bytes()];
    let (planes, channels) = (format.planes(), format.samples_per_pixel());
    let size = format.bytes_per_sample();
    for p in 0..planes {
        for y in 0..height {
            for x in 0..width {
                for c in 0..channels {
                    let v = f(x, y, p + c);
                    let at = p * layout.plane_bytes()
                        + y as usize * layout.stride
                        + (x as usize * channels + c) * size;
                    let bytes = &mut data[at..at + size];
                    match size {
                        1 => bytes[0] = v.round() as u8,
                        2 => bytes.copy_from_slice(&(v.round() as u16).to_le_bytes()),
                        _ => bytes.copy_from_slice(&(v as f32).to_le_bytes()),
                    }
                }
            }
        }
    }
    Raw { layout, data }
}
