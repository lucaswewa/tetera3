//! The images the algorithms take and give: `width × height` pixels of interleaved channels,
//! each row's samples starting `stride` samples after the row above's. A row may be followed
//! by padding up to the stride, and the last row's padding may be left out. This is how
//! `tetera-node-api`'s images hold their samples, and how a GPU's pitched buffer holds a
//! raster, its pitch the stride in bytes, so an algorithm here and its kernel read and write
//! the same rows.
//!
//! - [`ImageRef`] reads and [`ImageMut`] writes, both borrowing their samples, so an
//!   algorithm works on anyone's buffer without a copy;
//! - [`Image`] owns its samples, for results and tests;
//! - [`Sample`] is what an image holds, `u8`, `u16` or `f32`, and [`Integer`] the two
//!   integers, which raw sites and most of the algorithms take.

use rayon::prelude::*;
use std::fmt;
use tetera_core::{Error, Rect, Result};

pub(crate) mod sealed {
    /// What the algorithms need of a sample, kept inside the crate.
    pub trait Sealed: Copy {
        /// `sum / 2^shift`: for an integer, rounded halves up and clamped to `0..=max`; for a
        /// float, exact, and neither rounded nor clamped.
        fn from_sum(sum: i32, shift: u32, max: u16) -> Self;

        /// The sample as a float: exact for every `u8` and `u16`.
        fn to_f32(self) -> f32;

        /// Whether it holds every value to `max`.
        fn holds(max: u16) -> bool;
    }

    impl Sealed for u8 {
        fn from_sum(sum: i32, shift: u32, max: u16) -> Self {
            rounded(sum, shift, max) as u8
        }

        fn to_f32(self) -> f32 {
            f32::from(self)
        }

        fn holds(max: u16) -> bool {
            max <= u16::from(u8::MAX)
        }
    }

    impl Sealed for u16 {
        fn from_sum(sum: i32, shift: u32, max: u16) -> Self {
            rounded(sum, shift, max) as u16
        }

        fn to_f32(self) -> f32 {
            f32::from(self)
        }

        fn holds(_max: u16) -> bool {
            true
        }
    }

    impl Sealed for f32 {
        fn from_sum(sum: i32, shift: u32, _max: u16) -> Self {
            // Exact: |sum| is below 2^24, and the divisor a power of two.
            sum as f32 / (1u32 << shift) as f32
        }

        fn to_f32(self) -> f32 {
            self
        }

        fn holds(_max: u16) -> bool {
            true
        }
    }

    /// `sum / 2^shift`, rounded halves up, clamped to `0..=max`, for `shift` of at least 1.
    fn rounded(sum: i32, shift: u32, max: u16) -> i32 {
        ((sum.max(0) + (1 << (shift - 1))) >> shift).min(i32::from(max))
    }
}

/// A sample an image may hold: `u8`, `u16` or `f32`.
pub trait Sample:
    sealed::Sealed + Default + PartialEq + PartialOrd + fmt::Debug + Send + Sync + 'static
{
    /// Its name, as Rust spells it.
    const NAME: &'static str;
}

impl Sample for u8 {
    const NAME: &'static str = "u8";
}

impl Sample for u16 {
    const NAME: &'static str = "u16";
}

impl Sample for f32 {
    const NAME: &'static str = "f32";
}

/// An integer sample, `u8` or `u16`: a raw mosaic's sites, and what most of the algorithms
/// take.
pub trait Integer: Sample + Ord + Into<u32> {
    /// Its bits: 8 or 16.
    const BITS: u8;

    /// Its largest value.
    const MAX: Self;

    /// `value` as this type, clamped to its largest.
    fn saturating_from(value: u32) -> Self;
}

impl Integer for u8 {
    const BITS: u8 = 8;
    const MAX: Self = u8::MAX;

    fn saturating_from(value: u32) -> Self {
        value.min(u32::from(u8::MAX)) as u8
    }
}

impl Integer for u16 {
    const BITS: u8 = 16;
    const MAX: Self = u16::MAX;

    fn saturating_from(value: u32) -> Self {
        value.min(u32::from(u16::MAX)) as u16
    }
}

/// The most channels an image has: grey, RGB and RGBA are 1, 3 and 4.
pub const MAX_CHANNELS: u8 = 4;

/// An image's shape: its size, its channels and its stride, checked against its samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) channels: u8,
    pub(crate) stride: usize,
}

/// What a shape is of, for its errors: an image's samples, or a mosaic's sites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Of {
    /// An image.
    Image,
    /// A raw mosaic, of one channel.
    Mosaic,
}

impl Shape {
    /// The shape of an image of `samples` samples, checked: 1 to 4 channels, a stride that
    /// holds a row, and samples for every row, the last one's padding optional.
    pub(crate) fn new(
        width: u32,
        height: u32,
        channels: u8,
        stride: usize,
        samples: usize,
    ) -> Result<Self> {
        Self::checked(width, height, channels, stride, samples, Of::Image)
    }

    /// The shape of what `of` says, checked as [`Shape::new`] checks.
    pub(crate) fn checked(
        width: u32,
        height: u32,
        channels: u8,
        stride: usize,
        samples: usize,
        of: Of,
    ) -> Result<Self> {
        if !(1..=MAX_CHANNELS).contains(&channels) {
            return Err(Error::invalid_argument(format!(
                "an image has 1 to {MAX_CHANNELS} channels, not {channels}"
            )));
        }
        let unit = match of {
            Of::Image => "samples",
            Of::Mosaic => "sites",
        };
        let row = (width as usize)
            .checked_mul(usize::from(channels))
            .ok_or_else(|| too_big(width, height))?;
        if stride < row {
            return Err(Error::invalid_argument(format!(
                "a stride of {stride} {unit} is shorter than a row of {row}"
            )));
        }
        let full = stride
            .checked_mul(height as usize)
            .ok_or_else(|| too_big(width, height))?;
        let needed = if height == 0 {
            0
        } else {
            full - (stride - row)
        };
        if !(needed..=full).contains(&samples) {
            let holds = if needed == full {
                format!("{full}")
            } else {
                format!("{needed} to {full}")
            };
            let what = match of {
                Of::Mosaic => format!("a {width} × {height} mosaic"),
                Of::Image => format!("a {width} × {height} image of {}", channels_text(channels)),
            };
            return Err(Error::invalid_argument(format!(
                "{what}, its rows {stride} {unit} apart, holds {holds} {unit}, not {samples}"
            )));
        }
        Ok(Self {
            width,
            height,
            channels,
            stride,
        })
    }

    /// The shape of a packed image, its rows one after another with no padding.
    pub(crate) fn packed(width: u32, height: u32, channels: u8) -> Result<Self> {
        let stride = (width as usize)
            .checked_mul(usize::from(channels))
            .ok_or_else(|| too_big(width, height))?;
        let samples = stride
            .checked_mul(height as usize)
            .ok_or_else(|| too_big(width, height))?;
        Self::new(width, height, channels, stride, samples)
    }

    /// Samples in a row, without its padding.
    pub(crate) fn row_len(&self) -> usize {
        self.width as usize * usize::from(self.channels)
    }

    /// Where row `y` starts.
    fn start(&self, y: u32) -> usize {
        y as usize * self.stride
    }

    /// The samples the image needs: every row, the last without its padding.
    pub(crate) fn needed(&self) -> usize {
        match self.height {
            0 => 0,
            h => self.start(h - 1) + self.row_len(),
        }
    }

    /// Whether it has no samples: no columns or no rows.
    fn is_empty(&self) -> bool {
        self.row_len() == 0 || self.height == 0
    }

    /// The part of it inside `roi`, and where that part's first sample is.
    fn crop(&self, roi: Rect) -> Result<(Self, usize)> {
        let whole = Rect::new(0, 0, self.width, self.height);
        if roi.is_empty() || !whole.contains_rect(&roi) {
            return Err(Error::invalid_argument(format!(
                "{roi:?} isn't inside the {} × {} image",
                self.width, self.height
            )));
        }
        let shape = Self {
            width: roi.width,
            height: roi.height,
            ..*self
        };
        Ok((
            shape,
            self.start(roi.y) + roi.x as usize * usize::from(self.channels),
        ))
    }
}

/// "1 channel", or "3 channels".
pub(crate) fn channels_text(channels: u8) -> String {
    match channels {
        1 => "1 channel".to_owned(),
        c => format!("{c} channels"),
    }
}

fn too_big(width: u32, height: u32) -> Error {
    Error::invalid_argument(format!("a {width} × {height} image is too large to hold"))
}

fn row_of<'a, T>(shape: &Shape, samples: &'a [T], y: u32) -> &'a [T] {
    if y >= shape.height {
        return &[];
    }
    let start = shape.start(y);
    &samples[start..start + shape.row_len()]
}

fn pixel_of<'a, T>(shape: &Shape, samples: &'a [T], x: u32, y: u32) -> Option<&'a [T]> {
    if x >= shape.width {
        return None;
    }
    let c = usize::from(shape.channels);
    row_of(shape, samples, y).get(x as usize * c..(x as usize + 1) * c)
}

/// An image to read, borrowing its samples: `width × height` pixels of `channels`
/// interleaved samples, each row starting `stride` samples after the one above.
#[derive(Clone, Copy)]
pub struct ImageRef<'a, T> {
    shape: Shape,
    samples: &'a [T],
}

impl<'a, T: Sample> ImageRef<'a, T> {
    /// An image of `samples`, its rows `stride` samples apart, checked: 1 to 4 channels, a
    /// stride that holds a row, and samples for every row, the last one's padding optional.
    pub fn new(
        width: u32,
        height: u32,
        channels: u8,
        stride: usize,
        samples: &'a [T],
    ) -> Result<Self> {
        let shape = Shape::new(width, height, channels, stride, samples.len())?;
        Ok(Self { shape, samples })
    }

    /// An image of `samples`, its rows packed with no padding.
    pub fn packed(width: u32, height: u32, channels: u8, samples: &'a [T]) -> Result<Self> {
        let stride = (width as usize)
            .checked_mul(usize::from(channels))
            .ok_or_else(|| too_big(width, height))?;
        Self::new(width, height, channels, stride, samples)
    }

    pub(crate) fn from_parts(shape: Shape, samples: &'a [T]) -> Self {
        debug_assert!(samples.len() >= shape.needed());
        Self { shape, samples }
    }

    /// Pixels across.
    pub fn width(&self) -> u32 {
        self.shape.width
    }

    /// Pixels down.
    pub fn height(&self) -> u32 {
        self.shape.height
    }

    /// Samples a pixel.
    pub fn channels(&self) -> u8 {
        self.shape.channels
    }

    /// Samples from one row's start to the next's.
    pub fn stride(&self) -> usize {
        self.shape.stride
    }

    /// Every sample, padding included.
    pub fn samples(&self) -> &'a [T] {
        self.samples
    }

    /// Row `y`'s samples, `width × channels` of them, without the padding. Empty beyond the
    /// image.
    pub fn row(&self, y: u32) -> &'a [T] {
        row_of(&self.shape, self.samples, y)
    }

    /// Each row, from the top, without its padding.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = &'a [T]> + use<'a, T> {
        let image = *self;
        (0..self.shape.height).map(move |y| image.row(y))
    }

    /// The samples of the pixel at column `x`, row `y`; none beyond the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<&'a [T]> {
        pixel_of(&self.shape, self.samples, x, y)
    }

    /// The part of it inside `roi`, sharing its samples and its stride.
    pub fn crop(&self, roi: Rect) -> Result<Self> {
        let (shape, first) = self.shape.crop(roi)?;
        let samples = &self.samples[first..first + shape.needed()];
        Ok(Self::from_parts(shape, samples))
    }

    /// A copy of it, packed.
    pub fn to_image(&self) -> Image<T> {
        let mut samples = Vec::with_capacity(self.shape.row_len() * self.shape.height as usize);
        for row in self.rows() {
            samples.extend_from_slice(row);
        }
        Image::new(self.width(), self.height(), self.channels(), samples)
            .expect("a packed copy of a checked shape")
    }
}

impl<T: Sample> fmt::Debug for ImageRef<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        debug_shape(f, "ImageRef", &self.shape, T::NAME)
    }
}

fn debug_shape(f: &mut fmt::Formatter<'_>, what: &str, shape: &Shape, name: &str) -> fmt::Result {
    write!(
        f,
        "{what}({} × {}, {} of {name}, stride {})",
        shape.width, shape.height, shape.channels, shape.stride
    )
}

/// An image to write, borrowing its samples: as [`ImageRef`], but writable. The algorithms
/// write each row's pixels and leave its padding as it was.
pub struct ImageMut<'a, T> {
    shape: Shape,
    samples: &'a mut [T],
}

impl<'a, T: Sample> ImageMut<'a, T> {
    /// An image of `samples` to write, its rows `stride` samples apart, checked as
    /// [`ImageRef::new`] checks.
    pub fn new(
        width: u32,
        height: u32,
        channels: u8,
        stride: usize,
        samples: &'a mut [T],
    ) -> Result<Self> {
        let shape = Shape::new(width, height, channels, stride, samples.len())?;
        Ok(Self { shape, samples })
    }

    /// An image of `samples` to write, its rows packed with no padding.
    pub fn packed(width: u32, height: u32, channels: u8, samples: &'a mut [T]) -> Result<Self> {
        let stride = (width as usize)
            .checked_mul(usize::from(channels))
            .ok_or_else(|| too_big(width, height))?;
        Self::new(width, height, channels, stride, samples)
    }

    /// Pixels across.
    pub fn width(&self) -> u32 {
        self.shape.width
    }

    /// Pixels down.
    pub fn height(&self) -> u32 {
        self.shape.height
    }

    /// Samples a pixel.
    pub fn channels(&self) -> u8 {
        self.shape.channels
    }

    /// Samples from one row's start to the next's.
    pub fn stride(&self) -> usize {
        self.shape.stride
    }

    /// Row `y`'s samples, without the padding. Empty beyond the image.
    pub fn row(&self, y: u32) -> &[T] {
        row_of(&self.shape, self.samples, y)
    }

    /// Row `y`'s samples, to write, without the padding. Empty beyond the image.
    pub fn row_mut(&mut self, y: u32) -> &mut [T] {
        if y >= self.shape.height {
            return &mut [];
        }
        let start = self.shape.start(y);
        &mut self.samples[start..start + self.shape.row_len()]
    }

    /// It, to read.
    pub fn as_ref(&self) -> ImageRef<'_, T> {
        ImageRef::from_parts(self.shape, self.samples)
    }

    /// Every pixel's samples set to `value`, the padding left as it was.
    pub fn fill(&mut self, value: T) {
        self.par_rows().for_each(|(_, row)| row.fill(value));
    }

    /// Each row with its number, without its padding, to write in parallel on the rayon
    /// pool the call is made in.
    pub(crate) fn par_rows(&mut self) -> impl IndexedParallelIterator<Item = (u32, &mut [T])> {
        let (stride, len) = (self.shape.stride.max(1), self.shape.row_len());
        // An image without samples has no rows to write; `par_chunks_mut` needs a stride
        // above 0, which one without columns may lack.
        let samples: &mut [T] = if self.shape.is_empty() {
            &mut []
        } else {
            self.samples
        };
        samples
            .par_chunks_mut(stride)
            .take(self.shape.height as usize)
            .enumerate()
            .map(move |(y, row)| (y as u32, &mut row[..len]))
    }

    /// Checks it is `width × height` of `channels`, which `what` writes.
    pub(crate) fn expect(&self, what: &str, width: u32, height: u32, channels: u8) -> Result<()> {
        let s = &self.shape;
        if (s.width, s.height, s.channels) != (width, height, channels) {
            return Err(Error::invalid_argument(format!(
                "{what} writes {width} × {height} of {}, not {} × {} of {}",
                channels_text(channels),
                s.width,
                s.height,
                channels_text(s.channels)
            )));
        }
        Ok(())
    }
}

impl<T: Sample> fmt::Debug for ImageMut<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        debug_shape(f, "ImageMut", &self.shape, T::NAME)
    }
}

/// An image that owns its samples: as [`ImageRef`], its rows `stride` samples apart.
#[derive(Clone)]
pub struct Image<T> {
    shape: Shape,
    samples: Vec<T>,
}

impl<T: Sample> Image<T> {
    /// An image of `samples`, its rows packed with no padding.
    pub fn new(width: u32, height: u32, channels: u8, samples: Vec<T>) -> Result<Self> {
        let stride = (width as usize)
            .checked_mul(usize::from(channels))
            .ok_or_else(|| too_big(width, height))?;
        Self::with_stride(width, height, channels, stride, samples)
    }

    /// An image of `samples`, its rows `stride` samples apart, checked as [`ImageRef::new`]
    /// checks.
    pub fn with_stride(
        width: u32,
        height: u32,
        channels: u8,
        stride: usize,
        samples: Vec<T>,
    ) -> Result<Self> {
        let shape = Shape::new(width, height, channels, stride, samples.len())?;
        Ok(Self { shape, samples })
    }

    /// A packed image with every sample `value`.
    pub fn filled(width: u32, height: u32, channels: u8, value: T) -> Result<Self> {
        let shape = Shape::packed(width, height, channels)?;
        Ok(Self {
            shape,
            samples: vec![value; shape.needed()],
        })
    }

    /// A packed image whose sample `c` of pixel (`x`, `y`) is `f(x, y, c)`.
    pub fn from_fn(
        width: u32,
        height: u32,
        channels: u8,
        mut f: impl FnMut(u32, u32, u8) -> T,
    ) -> Result<Self> {
        let shape = Shape::packed(width, height, channels)?;
        let mut samples = Vec::with_capacity(shape.needed());
        for y in 0..height {
            for x in 0..width {
                samples.extend((0..channels).map(|c| f(x, y, c)));
            }
        }
        Ok(Self { shape, samples })
    }

    /// Pixels across.
    pub fn width(&self) -> u32 {
        self.shape.width
    }

    /// Pixels down.
    pub fn height(&self) -> u32 {
        self.shape.height
    }

    /// Samples a pixel.
    pub fn channels(&self) -> u8 {
        self.shape.channels
    }

    /// Samples from one row's start to the next's.
    pub fn stride(&self) -> usize {
        self.shape.stride
    }

    /// Every sample, padding included.
    pub fn samples(&self) -> &[T] {
        &self.samples
    }

    /// Its samples, padding included, taken.
    pub fn into_samples(self) -> Vec<T> {
        self.samples
    }

    /// Row `y`'s samples, without the padding. Empty beyond the image.
    pub fn row(&self, y: u32) -> &[T] {
        row_of(&self.shape, &self.samples, y)
    }

    /// Each row, from the top, without its padding.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = &[T]> {
        (0..self.shape.height).map(|y| self.row(y))
    }

    /// The samples of the pixel at column `x`, row `y`; none beyond the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<&[T]> {
        pixel_of(&self.shape, &self.samples, x, y)
    }

    /// It, to read.
    pub fn view(&self) -> ImageRef<'_, T> {
        ImageRef::from_parts(self.shape, &self.samples)
    }

    /// It, to write.
    pub fn view_mut(&mut self) -> ImageMut<'_, T> {
        ImageMut {
            shape: self.shape,
            samples: &mut self.samples,
        }
    }

    /// Each sample changed by `f`, packed.
    pub fn map<U: Sample>(&self, mut f: impl FnMut(T) -> U) -> Image<U> {
        let mut samples = Vec::with_capacity(self.shape.row_len() * self.shape.height as usize);
        for row in self.rows() {
            samples.extend(row.iter().map(|&v| f(v)));
        }
        Image::new(self.width(), self.height(), self.channels(), samples)
            .expect("the same shape, packed")
    }

    /// A zeroed image of that size and channels, packed.
    pub(crate) fn zeroed(width: u32, height: u32, channels: u8) -> Result<Self> {
        Self::filled(width, height, channels, T::default())
    }

    /// An image of `samples` in `shape`, already checked against them.
    pub(crate) fn from_parts(shape: Shape, samples: Vec<T>) -> Self {
        debug_assert!(samples.len() >= shape.needed());
        Self { shape, samples }
    }
}

/// Two images are equal when they have the same size, channels and pixels, whatever their
/// strides and padding.
impl<T: Sample> PartialEq for Image<T> {
    fn eq(&self, other: &Self) -> bool {
        let same = |s: &Shape| (s.width, s.height, s.channels);
        same(&self.shape) == same(&other.shape) && self.rows().eq(other.rows())
    }
}

impl<T: Sample> fmt::Debug for Image<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        debug_shape(f, "Image", &self.shape, T::NAME)
    }
}

#[cfg(test)]
mod tests {
    use super::sealed::Sealed;
    use super::*;
    use proptest::prelude::*;
    use tetera_core::ErrorKind;

    #[test]
    fn a_shape_checks_its_channels_stride_and_samples() {
        let image = ImageRef::new(2, 3, 3, 8, &[0u16; 22]).unwrap();
        assert_eq!(
            (
                image.width(),
                image.height(),
                image.channels(),
                image.stride()
            ),
            (2, 3, 3, 8)
        );
        assert!(
            ImageRef::new(2, 3, 3, 8, &[0u16; 24]).is_ok(),
            "the last row padded too"
        );
        let err = ImageRef::new(2, 3, 3, 8, &[0u16; 21]).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a 2 × 3 image of 3 channels, its rows 8 samples apart, holds 22 to 24 samples, not 21"
        );
        let err = ImageRef::new(2, 3, 3, 6, &[0u16; 19]).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a 2 × 3 image of 3 channels, its rows 6 samples apart, holds 18 samples, not 19"
        );
        let err = ImageRef::new(2, 3, 3, 5, &[0u16; 18]).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a stride of 5 samples is shorter than a row of 6"
        );
        for channels in [0, 5] {
            let err = ImageRef::new(1, 1, channels, 8, &[0u8; 8]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidArgument, "{channels}");
        }
        let huge = ImageRef::<u8>::new(u32::MAX, u32::MAX, 4, usize::MAX, &[]).unwrap_err();
        assert!(huge.to_string().ends_with("is too large to hold"), "{huge}");
        assert!(ImageRef::<f32>::packed(0, 4, 1, &[]).is_ok(), "no columns");
        assert!(ImageRef::<f32>::packed(4, 0, 1, &[]).is_ok(), "no rows");
        assert!(Image::<u8>::filled(u32::MAX, u32::MAX, 4, 0).is_err());
    }

    #[test]
    fn rows_leave_out_the_padding_and_pixels_their_neighbours() {
        // Two rows of 3 grey pixels, 5 apart; the last row unpadded.
        let samples = [1u8, 2, 3, 90, 91, 4, 5, 6];
        let image = ImageRef::new(3, 2, 1, 5, &samples).unwrap();
        assert_eq!(image.row(0), [1, 2, 3]);
        assert_eq!(image.row(1), [4, 5, 6]);
        assert!(image.row(2).is_empty());
        assert_eq!(image.rows().collect::<Vec<_>>(), [[1, 2, 3], [4, 5, 6]]);
        assert_eq!(image.pixel(2, 1), Some(&[6u8][..]));
        assert_eq!(image.pixel(3, 0), None, "past the last column");
        assert_eq!(image.pixel(0, 2), None, "past the last row");
        assert_eq!(image.samples().len(), 8);
        let copy = image.to_image();
        assert_eq!(
            (copy.stride(), copy.samples()),
            (3, &[1u8, 2, 3, 4, 5, 6][..])
        );
        let rgb = Image::new(2, 1, 3, vec![1u16, 2, 3, 4, 5, 6]).unwrap();
        assert_eq!(rgb.pixel(1, 0), Some(&[4u16, 5, 6][..]));
        assert!(format!("{rgb:?}").contains("2 × 1, 3 of u16, stride 6"));
        assert!(format!("{image:?}").starts_with("ImageRef(3 × 2, 1 of u8"));
    }

    #[test]
    fn a_crop_shares_the_samples_and_keeps_the_stride() {
        let image =
            Image::from_fn(5, 4, 2, |x, y, c| (100 * y + 10 * x) as u16 + u16::from(c)).unwrap();
        let crop = image.view().crop(Rect::new(1, 2, 3, 2)).unwrap();
        assert_eq!((crop.width(), crop.height(), crop.stride()), (3, 2, 10));
        assert_eq!(crop.row(0), [210, 211, 220, 221, 230, 231]);
        assert_eq!(crop.pixel(2, 1), Some(&[330u16, 331][..]));
        assert_eq!(crop.samples().len(), 10 + 6, "up to its last pixel");
        assert!(std::ptr::eq(
            crop.row(1).as_ptr(),
            image.row(3)[2..].as_ptr()
        ));
        for roi in [
            Rect::new(0, 0, 6, 1),
            Rect::new(4, 3, 2, 1),
            Rect::new(0, 0, 0, 1),
        ] {
            assert!(image.view().crop(roi).is_err(), "{roi:?}");
        }
        let err = image.view().crop(Rect::new(3, 3, 3, 3)).unwrap_err();
        assert!(
            err.to_string().ends_with("isn't inside the 5 × 4 image"),
            "{err}"
        );
    }

    #[test]
    fn writing_rows_leaves_the_padding_alone() {
        let mut samples = vec![7u16; 4 * 3];
        let mut image = ImageMut::new(3, 3, 1, 4, &mut samples[..11]).unwrap();
        image.fill(1);
        image.row_mut(1).copy_from_slice(&[4, 5, 6]);
        assert!(image.row_mut(3).is_empty());
        assert_eq!(image.row(1), [4, 5, 6]);
        assert_eq!(image.as_ref().row(2), [1, 1, 1]);
        assert!(format!("{image:?}").starts_with("ImageMut(3 × 3"));
        assert_eq!(samples, [1, 1, 1, 7, 4, 5, 6, 7, 1, 1, 1, 7]);
        let mut none: [u8; 0] = [];
        let mut empty = ImageMut::packed(0, 3, 1, &mut none).unwrap();
        empty.fill(9);
        assert_eq!(empty.par_rows().count(), 0, "no columns, nothing to write");
        let err = ImageMut::<u8>::packed(2, 2, 1, &mut [0; 3]).unwrap_err();
        assert!(err.to_string().ends_with("holds 4 samples, not 3"), "{err}");
    }

    #[test]
    fn images_are_equal_by_their_pixels_whatever_their_stride() {
        let packed = Image::new(2, 2, 1, vec![1u8, 2, 3, 4]).unwrap();
        let padded = Image::with_stride(2, 2, 1, 3, vec![1u8, 2, 0, 3, 4]).unwrap();
        assert_eq!(packed, padded);
        let other = Image::with_stride(2, 2, 1, 3, vec![1u8, 2, 0, 3, 5]).unwrap();
        assert_ne!(packed, other);
        assert_ne!(packed, Image::new(4, 1, 1, vec![1u8, 2, 3, 4]).unwrap());
        assert_eq!(padded.map(|v| u16::from(v) * 2).samples(), [2, 4, 6, 8]);
        assert_eq!(padded.clone().into_samples(), [1, 2, 0, 3, 4]);
        assert_eq!(
            Image::<f32>::filled(2, 1, 2, 0.5).unwrap().samples(),
            [0.5; 4]
        );
    }

    #[test]
    fn integers_saturate_and_sums_round_halves_up() {
        assert_eq!(u8::saturating_from(300), 255);
        assert_eq!(u16::saturating_from(70_000), 65_535);
        assert_eq!(u16::saturating_from(12), 12);
        assert_eq!((u8::BITS, u16::BITS), (8, 16));
        assert_eq!(u16::from_sum(6, 2, 4_095), 2, "1.5 rounds up");
        assert_eq!(u16::from_sum(5, 2, 4_095), 1, "1.25 rounds down");
        assert_eq!(u16::from_sum(-1, 4, 4_095), 0, "below 0, clamped");
        assert_eq!(u16::from_sum(16 * 5_000, 4, 4_095), 4_095, "clamped");
        assert_eq!(u8::from_sum(16 * 300, 4, 255), 255);
        assert_eq!(f32::from_sum(-8_000, 4, 4_095), -500.0, "exact");
        assert_eq!(f32::from_sum(16 * 5_000 + 1, 4, 4_095), 5_000.062_5);
        assert_eq!((u8::NAME, u16::NAME, f32::NAME), ("u8", "u16", "f32"));
    }

    proptest! {
        #[test]
        fn every_row_is_where_its_stride_puts_it(
            width in 0u32..9, height in 0u32..7, channels in 1u8..=4, pad in 0usize..5,
            unpadded_last in any::<bool>(),
        ) {
            let stride = width as usize * usize::from(channels) + pad;
            let full = stride * height as usize;
            let len = if unpadded_last && height > 0 { full - pad } else { full };
            let samples: Vec<u16> = (0..len as u16).collect();
            let image = ImageRef::new(width, height, channels, stride, &samples).unwrap();
            prop_assert_eq!(image.rows().len(), height as usize);
            for (y, row) in image.rows().enumerate() {
                prop_assert_eq!(row.len(), width as usize * usize::from(channels));
                if let Some(&first) = row.first() {
                    prop_assert_eq!(usize::from(first), y * stride);
                }
            }
            let copy = image.to_image();
            prop_assert_eq!(copy.samples().len(), width as usize * height as usize * usize::from(channels));
            prop_assert!(copy.rows().eq(image.rows()));
        }
    }
}
