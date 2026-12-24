//! A frame's pictures: its preview, a JPEG of the whole frame at its full size, which the
//! Gallery's viewer shows; and its thumbnail, a JPEG at most [`THUMBNAIL_SIZE`] pixels on a
//! side, which its card shows.
//!
//! A frame is shown as P1.14's preview recipe shows the live image, so a capture looks as
//! it did on screen: a Bayer mosaic demosaiced by Malvar, He and Cutler's method; words of
//! 16 bits, a mosaic's, grey or RGB, through the display transform, black at 0 and white
//! at the frame's full scale, on sRGB's curve; grey and RGB bytes as they are. RGBA and
//! planes of floats aren't shown.
//!
//! The preview is encoded at quality [`PREVIEW_QUALITY`], as microscope saved its
//! captures, and the thumbnail at the live stream's, 80, both in 4:2:0.

use tetera_ext_api::core::frame::PixelView;
use tetera_ext_api::core::{Error, FrameLayout, PixelFormat, Result};
use tetera_ext_api::data::FrameShape;
use tetera_imaging::{
    Curve, Demosaic, DisplayTransform, Image, Levels, Mosaic, Resize, demosaic, display, fit,
    resize,
};
use tetera_jpeg::{Options, Pixels, Subsampling};

/// The preview's JPEG quality: microscope's for its captures.
pub const PREVIEW_QUALITY: u8 = 95;

/// The longest side of a thumbnail, in pixels: microscope's.
pub const THUMBNAIL_SIZE: u32 = 320;

/// A frame's preview and its thumbnail, as JPEG files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pictures {
    /// The whole frame, at its full size.
    pub preview: Vec<u8>,
    /// The frame at most [`THUMBNAIL_SIZE`] pixels on a side, its shape kept.
    pub thumbnail: Vec<u8>,
}

/// `frame`'s preview, as a JPEG: refused, as
/// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), for a format that isn't
/// shown.
pub fn preview(frame: &impl PixelView) -> Result<Vec<u8>> {
    jpeg(&shown(frame)?, PREVIEW_QUALITY)
}

/// `frame`'s preview and thumbnail, from one look at it: refused as [`preview`] is.
pub fn pictures(frame: &impl PixelView) -> Result<Pictures> {
    let shown = shown(frame)?;
    Ok(Pictures {
        preview: jpeg(&shown, PREVIEW_QUALITY)?,
        thumbnail: jpeg(&small(&shown)?, Options::DEFAULT_QUALITY)?,
    })
}

/// `frame` as a screen shows it: 8-bit grey or RGB, at its full size.
fn shown(frame: &impl PixelView) -> Result<Image<u8>> {
    let layout = *frame.layout();
    let full = |bits: u8| (u32::from(u16::MAX) >> (16 - u32::from(bits.clamp(1, 16)))) as u16;
    let through = |image: Image<u16>, white: u16| {
        let transform =
            DisplayTransform::uniform(image.channels(), Levels::full(white), Curve::Srgb)?;
        display(image.view(), &transform)
    };
    match layout.format {
        PixelFormat::Bayer8 { .. } | PixelFormat::Bayer16 { .. } => {
            let mosaic = Mosaic::<u16>::from_frame(frame)?;
            let white = mosaic.layout().max();
            let rgb: Image<u16> = demosaic(mosaic.view(), Demosaic::MalvarHeCutler)?;
            through(rgb, white)
        }
        PixelFormat::Mono8 => bytes(frame, 1),
        PixelFormat::Rgb8 => bytes(frame, 3),
        PixelFormat::Mono16 { significant_bits } => {
            through(words(frame, 1)?, full(significant_bits))
        }
        PixelFormat::Rgb16 => through(words(frame, 3)?, u16::MAX),
        other => Err(Error::invalid_argument(format!(
            "a frame's preview shows Bayer mosaics, grey and RGB, not {other:?}"
        ))),
    }
}

/// `frame`'s bytes, `channels` a pixel, packed.
fn bytes(frame: &impl PixelView, channels: u8) -> Result<Image<u8>> {
    let layout = frame.layout();
    let mut samples = Vec::with_capacity(layout.row_bytes() * layout.height as usize);
    for y in 0..layout.height {
        samples.extend_from_slice(frame.row(0, y));
    }
    Image::new(layout.width, layout.height, channels, samples)
}

/// `frame`'s 16-bit words, `channels` a pixel, packed.
fn words(frame: &impl PixelView, channels: u8) -> Result<Image<u16>> {
    let layout = frame.layout();
    let mut samples = Vec::with_capacity(layout.row_bytes() / 2 * layout.height as usize);
    for y in 0..layout.height {
        let row = frame.row(0, y).as_chunks::<2>().0;
        samples.extend(row.iter().map(|&b| u16::from_le_bytes(b)));
    }
    Image::new(layout.width, layout.height, channels, samples)
}

/// `image` shrunk to at most [`THUMBNAIL_SIZE`] pixels on a side, its shape kept: as it is,
/// if it is that small already.
fn small(image: &Image<u8>) -> Result<Image<u8>> {
    let size = (image.width(), image.height());
    let to = fit(size, (THUMBNAIL_SIZE, THUMBNAIL_SIZE), 1.0);
    if to == size {
        return Ok(image.clone());
    }
    resize(image.view(), &Resize::new(size.0, size.1, to.0, to.1)?)
}

/// `image` as a JPEG of `quality`, in 4:2:0.
fn jpeg(image: &Image<u8>, quality: u8) -> Result<Vec<u8>> {
    let (width, height, stride) = (image.width(), image.height(), image.stride());
    let pixels = match image.channels() {
        1 => Pixels::grey(image.samples(), width, height, stride)?,
        3 => Pixels::rgb(image.samples(), width, height, stride)?,
        other => {
            return Err(Error::internal(format!(
                "a picture of {other} channels can't be a JPEG"
            )));
        }
    };
    tetera_jpeg::encode(pixels, Options::new(quality, Subsampling::S420)?)
}

/// A frame's pixels as the store gives them back, packed row after row
/// ([`FrameShape::pack`]): a view of them, to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    layout: FrameLayout,
    data: Vec<u8>,
}

impl Packed {
    /// `data`, packed pixels of a frame of `shape`: refused, as
    /// [`ErrorKind::Internal`](tetera_ext_api::core::ErrorKind), if there are too few of them.
    pub fn new(shape: &FrameShape, data: Vec<u8>) -> Result<Self> {
        let layout =
            FrameLayout::with_stride(shape.format, shape.width, shape.height, shape.row_bytes())?;
        if data.len() < layout.bytes() {
            return Err(Error::internal(format!(
                "a {} × {} frame's packed pixels are {} bytes, not {}",
                shape.width,
                shape.height,
                layout.bytes(),
                data.len()
            )));
        }
        Ok(Self { layout, data })
    }
}

impl PixelView for Packed {
    fn layout(&self) -> &FrameLayout {
        &self.layout
    }

    fn data(&self) -> &[u8] {
        &self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::frame::{BayerPattern, HostAllocator};
    use tetera_ext_api::core::{ErrorKind, Frame, FramePool};
    use tetera_imaging::pattern;

    /// A `width` × `height` frame of `format`, its pixels from `fill`, a sample at a time:
    /// each row padded, as a camera's are.
    fn frame(
        format: PixelFormat,
        width: u32,
        height: u32,
        fill: impl Fn(u32, u32, usize) -> u16,
    ) -> Frame {
        let layout = FrameLayout::new(format, width, height).unwrap();
        let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
        let mut frame = pool.take().unwrap();
        let (per, wide) = (format.samples_per_pixel(), format.bytes_per_sample() == 2);
        let stride = layout.stride;
        let data = frame.data_mut();
        for y in 0..height {
            for x in 0..width {
                for c in 0..per {
                    let v = fill(x, y, c);
                    let i = y as usize * stride + (x as usize * per + c) * if wide { 2 } else { 1 };
                    if wide {
                        data[i..i + 2].copy_from_slice(&v.to_le_bytes());
                    } else {
                        data[i] = v as u8;
                    }
                }
            }
        }
        frame.freeze()
    }

    /// The JPEG's size and colour, as decoded.
    fn size(jpeg: &[u8]) -> (u32, u32, tetera_jpeg::Colour) {
        let decoded = tetera_jpeg::decode(jpeg, 64 << 20).unwrap();
        (decoded.width(), decoded.height(), decoded.colour())
    }

    #[test]
    fn a_12_bit_mosaic_is_shown_demosaiced_at_its_full_size_with_a_small_thumbnail() {
        let rgb = pattern::test_pattern(640, 480, 12);
        let raw = tetera_imaging::bayer::mosaic(rgb.view(), BayerPattern::Rggb, 12).unwrap();
        let format = PixelFormat::Bayer16 {
            pattern: BayerPattern::Rggb,
            significant_bits: 12,
        };
        let sites = raw.sites();
        let frame = frame(format, 640, 480, |x, y, _| sites.pixel(x, y).unwrap()[0]);
        let pictures = pictures(&frame).unwrap();
        assert_eq!(
            size(&pictures.preview),
            (640, 480, tetera_jpeg::Colour::Rgb)
        );
        assert_eq!(
            size(&pictures.thumbnail),
            (320, 240, tetera_jpeg::Colour::Rgb)
        );
        assert_eq!(
            preview(&frame).unwrap(),
            pictures.preview,
            "the same either way"
        );

        // Close to the pattern itself, through the display transform alone.
        let shown_back = tetera_jpeg::decode(&pictures.preview, 64 << 20).unwrap();
        let transform = DisplayTransform::uniform(3, Levels::full(4095), Curve::Srgb).unwrap();
        let truth = display(rgb.view(), &transform).unwrap();
        let truth = Pixels::rgb(truth.samples(), 640, 480, truth.stride()).unwrap();
        let psnr = tetera_jpeg::psnr(shown_back.pixels(), truth).unwrap();
        assert!(psnr > 25.0, "{psnr} dB");
    }

    #[test]
    fn grey_and_rgb_frames_in_bytes_and_in_words_are_shown_and_the_rest_are_refused() {
        let ramp = |x: u32, y: u32, c: usize| ((x + y) as u16 + c as u16 * 40) % 256;
        let cases = [
            (PixelFormat::Mono8, tetera_jpeg::Colour::Grey),
            (PixelFormat::Rgb8, tetera_jpeg::Colour::Rgb),
            (
                PixelFormat::Mono16 {
                    significant_bits: 12,
                },
                tetera_jpeg::Colour::Grey,
            ),
            (PixelFormat::Rgb16, tetera_jpeg::Colour::Rgb),
            (
                PixelFormat::Bayer8 {
                    pattern: BayerPattern::Gbrg,
                },
                tetera_jpeg::Colour::Rgb,
            ),
        ];
        for (format, colour) in cases {
            let frame = frame(format, 200, 100, ramp);
            let pictures = pictures(&frame).unwrap();
            assert_eq!(size(&pictures.preview), (200, 100, colour), "{format:?}");
            // Smaller than a thumbnail's limit across as it is: kept at its size.
            assert_eq!(size(&pictures.thumbnail), (200, 100, colour), "{format:?}");
        }
        for format in [PixelFormat::Rgba8, PixelFormat::PlanarF32 { planes: 1 }] {
            let frame = frame(format, 64, 64, |_, _, _| 0);
            let e = pictures(&frame).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{format:?}");
            assert!(e.message().contains("Bayer mosaics, grey and RGB"), "{e}");
        }
    }

    #[test]
    fn words_are_shown_to_their_full_scale_and_bytes_as_they_are() {
        // A 12-bit frame at its full scale is white; one of bytes at 128 is 128.
        let white = frame(
            PixelFormat::Mono16 {
                significant_bits: 12,
            },
            64,
            64,
            |_, _, _| 4095,
        );
        let shown_white = shown(&white).unwrap();
        assert!(shown_white.samples().iter().all(|&s| s == 255));
        let grey = frame(PixelFormat::Mono8, 64, 64, |_, _, _| 128);
        let shown_grey = shown(&grey).unwrap();
        assert!(shown_grey.samples().iter().all(|&s| s == 128));
        // A tall frame's thumbnail is 320 down.
        let tall = frame(PixelFormat::Mono8, 400, 800, |_, _, _| 7);
        assert_eq!(size(&pictures(&tall).unwrap().thumbnail).0, 160);
        assert_eq!(size(&pictures(&tall).unwrap().thumbnail).1, 320);
    }

    #[test]
    fn packed_pixels_read_back_from_the_store_show_as_the_frame_does() {
        let format = PixelFormat::Bayer16 {
            pattern: BayerPattern::Rggb,
            significant_bits: 12,
        };
        // 100 sites across: rows of 200 bytes, padded to 256 in the frame.
        let frame = frame(format, 100, 60, |x, y, _| ((x * 37 + y * 11) % 4096) as u16);
        let shape = FrameShape::of(frame.layout());
        let packed = Packed::new(&shape, shape.pack(&frame).unwrap()).unwrap();
        assert_eq!(packed.layout().stride, 200);
        assert_eq!(pictures(&packed).unwrap(), pictures(&frame).unwrap());
        let e = Packed::new(&shape, vec![0; 10]).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Internal, "{e}");
    }
}
