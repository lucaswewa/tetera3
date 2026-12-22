//! The image to encode: 8-bit pixels, borrowed, their rows a stride apart.

use std::fmt;
use tetera_core::frame::{PixelFormat, PixelView};
use tetera_core::{Error, Result};

/// The most pixels a JPEG holds each way: libjpeg's `JPEG_MAX_DIMENSION`.
pub const MOST_PIXELS: u32 = 65_500;

/// What an image's pixels hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Colour {
    /// Red, green and blue bytes, interleaved, as [`PixelFormat::Rgb8`] holds them.
    Rgb,
    /// A byte of grey, as [`PixelFormat::Mono8`] holds it.
    Grey,
}

impl Colour {
    /// The bytes a pixel takes: 3, or 1.
    pub fn bytes(self) -> usize {
        match self {
            Self::Rgb => 3,
            Self::Grey => 1,
        }
    }
}

impl fmt::Display for Colour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Rgb => "RGB",
            Self::Grey => "grey",
        })
    }
}

/// An image of 8-bit pixels to encode, borrowed and checked: `height` rows of `width`
/// pixels, each row `stride` bytes after the one above.
///
/// A row may be followed by padding up to the stride, as a frame's rows are, and nothing
/// after the last row's pixels is read. So the samples may also be a region of a larger
/// image: from the region's first pixel, with the larger image's stride. Either way it
/// encodes without a copy.
///
/// ```
/// use tetera_jpeg::Pixels;
///
/// // A 4 × 2 region at column 2, row 1, of an 8 × 4 image of RGB.
/// let image = vec![0u8; 8 * 4 * 3];
/// let stride = 8 * 3;
/// let region = Pixels::rgb(&image[stride + 2 * 3..], 4, 2, stride)?;
/// assert_eq!(region.row(1).len(), 4 * 3);
/// # Ok::<(), tetera_core::Error>(())
/// ```
#[derive(Clone, Copy)]
pub struct Pixels<'a> {
    samples: &'a [u8],
    width: u32,
    height: u32,
    stride: usize,
    colour: Colour,
}

impl<'a> Pixels<'a> {
    /// `samples` as `width × height` pixels of `colour`, their rows `stride` bytes apart,
    /// checked: each way 1 to [`MOST_PIXELS`] pixels, a stride that holds a row, and samples
    /// that reach the last row's last pixel.
    pub fn new(
        colour: Colour,
        samples: &'a [u8],
        width: u32,
        height: u32,
        stride: usize,
    ) -> Result<Self> {
        if !(1..=MOST_PIXELS).contains(&width) || !(1..=MOST_PIXELS).contains(&height) {
            return Err(Error::invalid_argument(format!(
                "a JPEG is 1 to {MOST_PIXELS} pixels each way, not {width} × {height}"
            )));
        }
        let row = width as usize * colour.bytes();
        if stride < row {
            return Err(Error::invalid_argument(format!(
                "a stride of {stride} bytes is shorter than a row of {row}"
            )));
        }
        // libjpeg-turbo takes the stride as a C `int`.
        if i32::try_from(stride).is_err() {
            return Err(Error::invalid_argument(format!(
                "a stride of {stride} bytes is more than libjpeg-turbo takes, {}",
                i32::MAX
            )));
        }
        let needed = stride
            .checked_mul(height as usize - 1)
            .and_then(|rows| rows.checked_add(row));
        if needed.is_none_or(|needed| samples.len() < needed) {
            return Err(Error::invalid_argument(format!(
                "{} bytes don't hold {width} × {height} pixels of {colour} whose rows are \
                 {stride} bytes apart",
                samples.len()
            )));
        }
        Ok(Self {
            samples,
            width,
            height,
            stride,
            colour,
        })
    }

    /// `samples` as `width × height` pixels of RGB, checked as [`Pixels::new`] does.
    pub fn rgb(samples: &'a [u8], width: u32, height: u32, stride: usize) -> Result<Self> {
        Self::new(Colour::Rgb, samples, width, height, stride)
    }

    /// `samples` as `width × height` pixels of grey, checked as [`Pixels::new`] does.
    pub fn grey(samples: &'a [u8], width: u32, height: u32, stride: usize) -> Result<Self> {
        Self::new(Colour::Grey, samples, width, height, stride)
    }

    /// A frame's pixels, as its layout has them: RGB for [`PixelFormat::Rgb8`], and grey
    /// for [`PixelFormat::Mono8`].
    ///
    /// Any other format is refused. A JPEG holds 8 bits of RGB or grey, so a raw mosaic,
    /// 16-bit words or floats go through the display transform first; and a JPEG has no
    /// place for RGBA's alpha, so dropping it is the caller's choice to make.
    pub fn of<V: PixelView + ?Sized>(frame: &'a V) -> Result<Self> {
        let layout = frame.layout();
        let colour = match layout.format {
            PixelFormat::Rgb8 => Colour::Rgb,
            PixelFormat::Mono8 => Colour::Grey,
            other => {
                return Err(Error::invalid_argument(format!(
                    "a JPEG holds 8-bit RGB or grey, not {other:?}"
                )));
            }
        };
        Self::new(
            colour,
            frame.data(),
            layout.width,
            layout.height,
            layout.stride,
        )
    }

    /// Pixels packed one row after another, as a decoder writes them: checked by whoever
    /// made them.
    pub(crate) fn packed(colour: Colour, samples: &'a [u8], width: u32, height: u32) -> Self {
        Self {
            samples,
            width,
            height,
            stride: width as usize * colour.bytes(),
            colour,
        }
    }

    /// Pixels across.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Pixels down.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Bytes from one row's start to the next's.
    pub fn stride(&self) -> usize {
        self.stride
    }

    /// What its pixels hold.
    pub fn colour(&self) -> Colour {
        self.colour
    }

    /// The samples, from the first row's first pixel, as they were given.
    pub fn samples(&self) -> &'a [u8] {
        self.samples
    }

    /// Row `y`'s pixels, without its padding; empty beyond the image.
    pub fn row(&self, y: u32) -> &'a [u8] {
        if y >= self.height {
            return &[];
        }
        let start = y as usize * self.stride;
        &self.samples[start..start + self.width as usize * self.colour.bytes()]
    }

    /// Each row's pixels, from the top.
    pub fn rows(&self) -> impl Iterator<Item = &'a [u8]> + use<'a> {
        let this = *self;
        (0..self.height).map(move |y| this.row(y))
    }
}

impl fmt::Debug for Pixels<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Pixels({} × {} of {}, stride {})",
            self.width, self.height, self.colour, self.stride
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::ErrorKind;
    use tetera_core::frame::{BayerPattern, FrameLayout, FramePool, HostAllocator};

    fn refused(r: Result<Pixels<'_>>) -> String {
        let e = r.unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
        e.to_string()
    }

    #[test]
    fn rows_are_read_through_their_stride_without_the_padding() {
        // 3 × 2 of RGB, each row padded to 12 bytes; the last row's padding left out.
        let samples: Vec<u8> = (0..21).collect();
        let pixels = Pixels::rgb(&samples, 3, 2, 12).unwrap();
        assert_eq!(pixels.row(0), &samples[0..9]);
        assert_eq!(pixels.row(1), &samples[12..21]);
        assert!(pixels.row(2).is_empty(), "beyond the image");
        assert_eq!(pixels.rows().count(), 2);
        assert_eq!(
            (pixels.width(), pixels.height(), pixels.stride()),
            (3, 2, 12)
        );
        assert_eq!((pixels.colour(), pixels.samples().len()), (Colour::Rgb, 21));
        assert_eq!(format!("{pixels:?}"), "Pixels(3 × 2 of RGB, stride 12)");
        let grey = Pixels::grey(&samples, 21, 1, 21).unwrap();
        assert_eq!(grey.row(0).len(), 21);
        assert_eq!((Colour::Rgb.bytes(), Colour::Grey.bytes()), (3, 1));
    }

    #[test]
    fn sizes_strides_and_short_samples_are_refused_saying_why() {
        let samples = vec![0u8; 64];
        for (width, height) in [(0, 4), (4, 0), (MOST_PIXELS + 1, 1), (1, MOST_PIXELS + 1)] {
            assert_eq!(
                refused(Pixels::rgb(&samples, width, height, 64)),
                format!("a JPEG is 1 to 65500 pixels each way, not {width} × {height}")
            );
        }
        assert_eq!(
            refused(Pixels::rgb(&samples, 4, 2, 11)),
            "a stride of 11 bytes is shorter than a row of 12"
        );
        assert_eq!(
            refused(Pixels::rgb(&samples, 4, 6, 13)),
            "64 bytes don't hold 4 × 6 pixels of RGB whose rows are 13 bytes apart"
        );
        let too_far = i32::MAX as usize + 1;
        assert_eq!(
            refused(Pixels::grey(&samples, 4, 1, too_far)),
            format!("a stride of {too_far} bytes is more than libjpeg-turbo takes, 2147483647")
        );
        assert_eq!(
            refused(Pixels::grey(&samples, 4, 3, i32::MAX as usize)),
            "64 bytes don't hold 4 × 3 pixels of grey whose rows are 2147483647 bytes apart"
        );
        // Exactly enough: three rows of 13 bytes, then the last row's 12.
        assert!(Pixels::rgb(&samples[..51], 4, 4, 13).is_ok());
        assert!(Pixels::rgb(&samples[..50], 4, 4, 13).is_err());
        assert!(Pixels::rgb(&samples, 4, 5, 13).is_ok(), "or more");
    }

    #[test]
    fn a_frame_is_read_by_its_layout_and_only_rgb_and_grey_are_taken() {
        let take = |format: PixelFormat, width: u32, height: u32| {
            let layout = FrameLayout::new(format, width, height).unwrap();
            FramePool::new(layout, 1, &HostAllocator)
                .unwrap()
                .take()
                .unwrap()
        };
        let rgb = take(PixelFormat::Rgb8, 5, 3);
        let pixels = Pixels::of(&rgb).unwrap();
        assert_eq!(
            (
                pixels.colour(),
                pixels.width(),
                pixels.height(),
                pixels.stride()
            ),
            (Colour::Rgb, 5, 3, 64),
            "rows padded to 64 bytes"
        );
        let frame = take(PixelFormat::Mono8, 70, 2).freeze();
        let pixels = Pixels::of(&frame).unwrap();
        assert_eq!((pixels.colour(), pixels.stride()), (Colour::Grey, 128));
        let shared: &dyn PixelView = &frame;
        assert_eq!(Pixels::of(shared).unwrap().width(), 70);

        let raw = PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap();
        for format in [
            raw,
            PixelFormat::Bayer8 {
                pattern: BayerPattern::Gbrg,
            },
            PixelFormat::mono16(12).unwrap(),
            PixelFormat::Rgb16,
            PixelFormat::Rgba8,
            PixelFormat::PlanarF32 { planes: 3 },
        ] {
            let frame = take(format, 4, 4);
            assert_eq!(
                refused(Pixels::of(&frame)),
                format!("a JPEG holds 8-bit RGB or grey, not {format:?}")
            );
        }
    }
}
