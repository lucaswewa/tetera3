//! The values on ports, and where they live.
//!
//! - **On the host:** raw mosaics ([`Mosaic`]), images ([`Image`], any of three sample
//!   types as [`AnyImage`]), masks ([`Mask`]), scalars, tables ([`Table`]) and encoded
//!   images ([`Encoded`]). Rasters share their samples by reference count, so a value that
//!   feeds several nodes isn't copied, and a step that changes one copies it only if it is
//!   shared.
//! - **On a GPU:** a raster as a [`DeviceValue`], its samples in a [`DeviceBuffer`] that a
//!   compute backend implements (`tetera-compute`, P1.03), so this crate needs no CUDA. A
//!   [`Gpu`] copies rasters there and back.

use crate::port::{Channels, Encoding, PortType, SampleType};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::fmt;
use std::sync::Arc;
use tetera_core::frame::{BayerPattern, PixelFormat, PixelView};
use tetera_core::{Error, Result};

mod sealed {
    pub trait Sealed {}
    impl Sealed for u8 {}
    impl Sealed for u16 {}
    impl Sealed for f32 {}
}

/// A type an image's samples may have: `u8`, `u16` or `f32`.
pub trait Sample:
    sealed::Sealed + Copy + Default + PartialEq + fmt::Debug + Send + Sync + 'static
{
    /// Its sample type.
    const TYPE: SampleType;
}

impl Sample for u8 {
    const TYPE: SampleType = SampleType::U8;
}

impl Sample for u16 {
    const TYPE: SampleType = SampleType::U16;
}

impl Sample for f32 {
    const TYPE: SampleType = SampleType::F32;
}

/// An image on the host: `width × height` pixels of interleaved channels, each row's
/// samples starting `stride` samples after the row above's. A row may be followed by
/// padding up to the stride. Clones share the samples.
#[derive(Clone)]
pub struct Image<T> {
    width: u32,
    height: u32,
    channels: Channels,
    stride: usize,
    samples: Arc<Vec<T>>,
}

impl<T: Sample> Image<T> {
    /// An image of `samples`, its rows packed with no padding.
    pub fn new(width: u32, height: u32, channels: Channels, samples: Vec<T>) -> Result<Self> {
        let stride = (width as usize)
            .checked_mul(channels.count())
            .ok_or_else(|| too_big(width, height))?;
        Self::with_stride(width, height, channels, stride, samples)
    }

    /// An image of `samples` whose rows start `stride` samples apart, checked: the stride
    /// holds a row, and the samples hold every row, the last one's padding optional.
    pub fn with_stride(
        width: u32,
        height: u32,
        channels: Channels,
        stride: usize,
        samples: Vec<T>,
    ) -> Result<Self> {
        if width == 0 || height == 0 {
            return Err(Error::invalid_argument(format!(
                "an image needs pixels, not {width} × {height}"
            )));
        }
        let row = (width as usize)
            .checked_mul(channels.count())
            .ok_or_else(|| too_big(width, height))?;
        if stride < row {
            return Err(Error::invalid_argument(format!(
                "a stride of {stride} samples is shorter than a row of {row}"
            )));
        }
        let full = stride
            .checked_mul(height as usize)
            .ok_or_else(|| too_big(width, height))?;
        let needed = full - (stride - row);
        if !(needed..=full).contains(&samples.len()) {
            let holds = match needed == full {
                true => format!("{full}"),
                false => format!("{needed} to {full}"),
            };
            return Err(Error::invalid_argument(format!(
                "a {width} × {height} image of {}, its rows {stride} samples apart, \
                 holds {holds} samples, not {}",
                channels,
                samples.len()
            )));
        }
        Ok(Self {
            width,
            height,
            channels,
            stride,
            samples: Arc::new(samples),
        })
    }

    /// A packed image with every sample `value`.
    pub fn filled(width: u32, height: u32, channels: Channels, value: T) -> Result<Self> {
        let n = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(channels.count()))
            .ok_or_else(|| too_big(width, height))?;
        Self::new(width, height, channels, vec![value; n])
    }

    /// Pixels across.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Pixels down.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Samples a pixel.
    pub fn channels(&self) -> Channels {
        self.channels
    }

    /// Samples from one row's start to the next's.
    pub fn stride(&self) -> usize {
        self.stride
    }

    /// Every sample, padding included.
    pub fn samples(&self) -> &[T] {
        &self.samples
    }

    /// Row `y`'s samples, `width × channels` of them, without the padding. Empty beyond the
    /// image.
    pub fn row(&self, y: u32) -> &[T] {
        if y >= self.height {
            return &[];
        }
        let start = y as usize * self.stride;
        &self.samples[start..start + self.row_len()]
    }

    /// Each row, from the top.
    pub fn rows(&self) -> impl Iterator<Item = &[T]> {
        (0..self.height).map(|y| self.row(y))
    }

    /// The samples of the pixel at column `x`, row `y`; none beyond the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<&[T]> {
        if x >= self.width {
            return None;
        }
        let c = self.channels.count();
        self.row(y).get(x as usize * c..(x as usize + 1) * c)
    }

    /// Row `y`'s samples, to write, copying the samples first if they are shared. Empty
    /// beyond the image.
    pub fn row_mut(&mut self, y: u32) -> &mut [T] {
        if y >= self.height {
            return &mut [];
        }
        let (start, len) = (y as usize * self.stride, self.row_len());
        &mut Arc::make_mut(&mut self.samples)[start..start + len]
    }

    /// Its samples, copied only if they are shared.
    pub fn into_samples(self) -> Vec<T> {
        Arc::try_unwrap(self.samples).unwrap_or_else(|shared| shared.as_ref().clone())
    }

    /// Whether `other` shares its samples, rather than holding a copy.
    pub fn shares_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.samples, &other.samples)
    }

    /// What it is, without its samples.
    pub fn raster(&self) -> Raster {
        Raster {
            kind: RasterKind::Image {
                channels: self.channels,
                sample: T::TYPE,
            },
            width: self.width,
            height: self.height,
        }
    }

    fn row_len(&self) -> usize {
        self.width as usize * self.channels.count()
    }
}

/// Two images are equal when they have the same size, channels and pixels, whatever their
/// strides and padding.
impl<T: Sample> PartialEq for Image<T> {
    fn eq(&self, other: &Self) -> bool {
        (self.width, self.height, self.channels) == (other.width, other.height, other.channels)
            && self.rows().eq(other.rows())
    }
}

impl<T: Sample> fmt::Debug for Image<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Image({} × {}, {} of {}, stride {})",
            self.width,
            self.height,
            self.channels.count(),
            T::TYPE,
            self.stride
        )
    }
}

fn too_big(width: u32, height: u32) -> Error {
    Error::invalid_argument(format!("a {width} × {height} image is too large to hold"))
}

/// An image of any sample type.
#[derive(Debug, Clone, PartialEq)]
pub enum AnyImage {
    /// Of `u8` samples.
    U8(Image<u8>),
    /// Of `u16` samples.
    U16(Image<u16>),
    /// Of `f32` samples.
    F32(Image<f32>),
}

impl AnyImage {
    /// What it is, without its samples.
    pub fn raster(&self) -> Raster {
        match self {
            Self::U8(i) => i.raster(),
            Self::U16(i) => i.raster(),
            Self::F32(i) => i.raster(),
        }
    }
}

impl From<Image<u8>> for AnyImage {
    fn from(image: Image<u8>) -> Self {
        Self::U8(image)
    }
}

impl From<Image<u16>> for AnyImage {
    fn from(image: Image<u16>) -> Self {
        Self::U16(image)
    }
}

impl From<Image<f32>> for AnyImage {
    fn from(image: Image<f32>) -> Self {
        Self::F32(image)
    }
}

/// A raw mosaic's sites, one sample each: bytes, or 16-bit words.
#[derive(Debug, Clone, PartialEq)]
pub enum Sites {
    /// A byte a site.
    U8(Image<u8>),
    /// A 16-bit word a site.
    U16(Image<u16>),
}

impl From<Image<u8>> for Sites {
    fn from(image: Image<u8>) -> Self {
        Self::U8(image)
    }
}

impl From<Image<u16>> for Sites {
    fn from(image: Image<u16>) -> Self {
        Self::U16(image)
    }
}

/// A raw Bayer mosaic on the host: its pattern, its significant bits, and its sites.
#[derive(Debug, Clone, PartialEq)]
pub struct Mosaic {
    pattern: BayerPattern,
    significant_bits: u8,
    sites: Sites,
}

impl Mosaic {
    /// A mosaic of `sites`, of which the low `significant_bits` carry the value, checked:
    /// one channel, and 1 to 8 bits in bytes or 1 to 16 in words.
    pub fn new(
        pattern: BayerPattern,
        significant_bits: u8,
        sites: impl Into<Sites>,
    ) -> Result<Self> {
        let sites = sites.into();
        let (channels, most) = match &sites {
            Sites::U8(i) => (i.channels(), 8),
            Sites::U16(i) => (i.channels(), 16),
        };
        if channels != Channels::One {
            return Err(Error::invalid_argument(format!(
                "a mosaic's sites are one channel, not {}",
                channels.count()
            )));
        }
        if !(1..=most).contains(&significant_bits) {
            return Err(Error::invalid_argument(format!(
                "a mosaic of {most}-bit sites has 1 to {most} significant bits, not {significant_bits}"
            )));
        }
        Ok(Self {
            pattern,
            significant_bits,
            sites,
        })
    }

    /// Its first 2 × 2 tile.
    pub fn pattern(&self) -> BayerPattern {
        self.pattern
    }

    /// The bits of each site that carry its value.
    pub fn significant_bits(&self) -> u8 {
        self.significant_bits
    }

    /// Its sites.
    pub fn sites(&self) -> &Sites {
        &self.sites
    }

    /// Its sites, to change.
    pub fn sites_mut(&mut self) -> &mut Sites {
        &mut self.sites
    }

    /// What it is, without its samples.
    pub fn raster(&self) -> Raster {
        let (width, height, sample) = match &self.sites {
            Sites::U8(i) => (i.width(), i.height(), SampleType::U8),
            Sites::U16(i) => (i.width(), i.height(), SampleType::U16),
        };
        Raster {
            kind: RasterKind::Raw {
                pattern: self.pattern,
                significant_bits: self.significant_bits,
                sample,
            },
            width,
            height,
        }
    }
}

/// A mask on the host: a byte a pixel, 0 outside and anything else inside.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask(Image<u8>);

impl Mask {
    /// A mask of `image`'s bytes, checked to be one channel.
    pub fn new(image: Image<u8>) -> Result<Self> {
        if image.channels() != Channels::One {
            return Err(Error::invalid_argument(format!(
                "a mask is one channel, not {}",
                image.channels().count()
            )));
        }
        Ok(Self(image))
    }

    /// A `width × height` mask, inside where `inside` says, 255 there and 0 elsewhere.
    pub fn from_fn(
        width: u32,
        height: u32,
        mut inside: impl FnMut(u32, u32) -> bool,
    ) -> Result<Self> {
        let mut image = Image::filled(width, height, Channels::One, 0u8)?;
        for y in 0..height {
            for (x, byte) in image.row_mut(y).iter_mut().enumerate() {
                *byte = if inside(x as u32, y) { 255 } else { 0 };
            }
        }
        Ok(Self(image))
    }

    /// Its bytes, as an image.
    pub fn image(&self) -> &Image<u8> {
        &self.0
    }

    /// Whether the pixel at column `x`, row `y` is inside; not beyond the mask.
    pub fn contains(&self, x: u32, y: u32) -> bool {
        self.0.pixel(x, y).is_some_and(|p| p[0] != 0)
    }

    /// How many pixels are inside.
    pub fn count(&self) -> u64 {
        let inside = |row: &[u8]| row.iter().filter(|&&b| b != 0).count() as u64;
        self.0.rows().map(inside).sum()
    }

    /// What it is, without its samples.
    pub fn raster(&self) -> Raster {
        Raster {
            kind: RasterKind::Mask,
            width: self.0.width(),
            height: self.0.height(),
        }
    }
}

/// An encoded image: its format and its bytes, shared by clones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded {
    format: Encoding,
    bytes: Arc<[u8]>,
}

impl Encoded {
    /// `bytes`, encoded in `format`.
    pub fn new(format: Encoding, bytes: impl Into<Arc<[u8]>>) -> Self {
        Self {
            format,
            bytes: bytes.into(),
        }
    }

    /// Its format.
    pub fn format(&self) -> Encoding {
        self.format
    }

    /// Its bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// A table: a JSON object, such as a node's measurements or a histogram.
pub type Table = serde_json::Map<String, serde_json::Value>;

/// What a raster is, without its samples: its kind and its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Raster {
    /// What its samples are.
    pub kind: RasterKind,
    /// Pixels, or sites, across.
    pub width: u32,
    /// Pixels, or sites, down.
    pub height: u32,
}

/// What a raster's samples are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RasterKind {
    /// A raw mosaic.
    Raw {
        /// Its first 2 × 2 tile.
        pattern: BayerPattern,
        /// The bits of each site that carry its value.
        significant_bits: u8,
        /// Its sites' type: `u8` or `u16`.
        sample: SampleType,
    },
    /// An image.
    Image {
        /// Samples a pixel.
        channels: Channels,
        /// Their type.
        sample: SampleType,
    },
    /// A mask: a byte a pixel.
    Mask,
}

impl Raster {
    /// The type of a port that carries it.
    pub fn port_type(&self) -> PortType {
        match self.kind {
            RasterKind::Raw { .. } => PortType::Raw,
            RasterKind::Image { channels, sample } => PortType::image(channels, sample),
            RasterKind::Mask => PortType::Mask,
        }
    }

    /// Its samples' type.
    pub fn sample(&self) -> SampleType {
        match self.kind {
            RasterKind::Raw { sample, .. } | RasterKind::Image { sample, .. } => sample,
            RasterKind::Mask => SampleType::U8,
        }
    }

    /// Samples a pixel.
    pub fn channels(&self) -> Channels {
        match self.kind {
            RasterKind::Image { channels, .. } => channels,
            RasterKind::Raw { .. } | RasterKind::Mask => Channels::One,
        }
    }

    /// The bytes of a row's pixels, without padding.
    pub fn row_bytes(&self) -> usize {
        self.width as usize * self.channels().count() * self.sample().bytes()
    }

    /// The frame format that holds it, where `tetera-core` has one: raw mosaics, and images
    /// of grey, RGB and RGBA bytes, of grey and RGB words, and of grey floats.
    pub fn pixel_format(&self) -> Option<PixelFormat> {
        use crate::port::{Channels as C, SampleType as S};
        Some(match self.kind {
            RasterKind::Raw {
                pattern,
                sample: S::U8,
                ..
            } => PixelFormat::Bayer8 { pattern },
            RasterKind::Raw {
                pattern,
                significant_bits,
                ..
            } => PixelFormat::Bayer16 {
                pattern,
                significant_bits,
            },
            RasterKind::Image { channels, sample } => match (channels, sample) {
                (C::One, S::U8) => PixelFormat::Mono8,
                (C::Three, S::U8) => PixelFormat::Rgb8,
                (C::Four, S::U8) => PixelFormat::Rgba8,
                (C::One, S::U16) => PixelFormat::Mono16 {
                    significant_bits: 16,
                },
                (C::Three, S::U16) => PixelFormat::Rgb16,
                (C::One, S::F32) => PixelFormat::PlanarF32 { planes: 1 },
                _ => return None,
            },
            RasterKind::Mask => return None,
        })
    }
}

/// Memory on a GPU that holds a raster's samples. A compute backend implements it
/// (`tetera-compute`, P1.03), and finds its own type again by downcasting: see
/// [`DeviceValue::buffer_as`].
pub trait DeviceBuffer: Any + Send + Sync + fmt::Debug {
    /// The device it is on, as its backend names it, such as `cuda:0`.
    fn device(&self) -> &str;

    /// Its size, in bytes.
    fn bytes(&self) -> usize;
}

/// A raster on a GPU: what it is, its pitch, and its buffer, shared between its readers.
/// Two are equal when they are the same buffer, so a step can tell an input is the one it
/// saw last time without reading it.
#[derive(Clone)]
pub struct DeviceValue {
    raster: Raster,
    pitch: usize,
    buffer: Arc<dyn DeviceBuffer>,
}

impl DeviceValue {
    /// `raster` in `buffer`, its rows `pitch` bytes apart, checked: the pitch holds whole
    /// samples of a row, and the buffer holds every row.
    pub fn new(raster: Raster, pitch: usize, buffer: Arc<dyn DeviceBuffer>) -> Result<Self> {
        let row = raster.row_bytes();
        if raster.width == 0 || raster.height == 0 {
            return Err(Error::invalid_argument(format!(
                "a raster needs pixels, not {} × {}",
                raster.width, raster.height
            )));
        }
        if pitch < row || !pitch.is_multiple_of(raster.sample().bytes()) {
            return Err(Error::invalid_argument(format!(
                "a pitch of {pitch} bytes isn't whole samples of a row of {row}"
            )));
        }
        let needed = pitch
            .checked_mul(raster.height as usize - 1)
            .and_then(|n| n.checked_add(row));
        if needed.is_none_or(|n| buffer.bytes() < n) {
            return Err(Error::invalid_argument(format!(
                "a buffer of {} bytes can't hold a {} × {} raster with a pitch of {pitch}",
                buffer.bytes(),
                raster.width,
                raster.height
            )));
        }
        Ok(Self {
            raster,
            pitch,
            buffer,
        })
    }

    /// What it is.
    pub fn raster(&self) -> Raster {
        self.raster
    }

    /// The bytes from one row's start to the next's.
    pub fn pitch(&self) -> usize {
        self.pitch
    }

    /// Its buffer.
    pub fn buffer(&self) -> &Arc<dyn DeviceBuffer> {
        &self.buffer
    }

    /// Its buffer as the backend's own type, if it is one.
    pub fn buffer_as<B: DeviceBuffer>(&self) -> Option<&B> {
        let any: &dyn Any = &*self.buffer;
        any.downcast_ref()
    }
}

impl PartialEq for DeviceValue {
    fn eq(&self, other: &Self) -> bool {
        (self.raster, self.pitch) == (other.raster, other.pitch)
            && std::ptr::addr_eq(Arc::as_ptr(&self.buffer), Arc::as_ptr(&other.buffer))
    }
}

impl fmt::Debug for DeviceValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceValue")
            .field("raster", &self.raster)
            .field("pitch", &self.pitch)
            .field("buffer", &self.buffer)
            .finish()
    }
}

/// A GPU, as the engine and a step see it: a compute backend implements it
/// (`tetera-compute`, P1.03). A step that runs its own kernels finds the backend's own
/// type by downcasting it.
pub trait Gpu: Any + Send + Sync + fmt::Debug {
    /// Its name, as its backend gives it, such as `cuda:0`.
    fn name(&self) -> &str;

    /// A raster on the host, copied to this GPU; any other value is refused.
    fn upload(&self, value: &Value) -> Result<DeviceValue>;

    /// A raster on this GPU, copied to the host.
    fn download(&self, value: &DeviceValue) -> Result<Value>;
}

/// A value on a port. More kinds may come, so a `match` on one needs a last arm.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Value {
    /// A raw mosaic, on the host.
    Raw(Mosaic),
    /// An image, on the host.
    Image(AnyImage),
    /// A mask, on the host.
    Mask(Mask),
    /// One number.
    Scalar(f64),
    /// A table.
    Table(Table),
    /// An encoded image.
    Encoded(Encoded),
    /// A raw mosaic, an image or a mask, on a GPU.
    Device(DeviceValue),
}

impl Value {
    /// Its type, with nothing left open.
    pub fn port_type(&self) -> PortType {
        match self {
            Self::Raw(m) => m.raster().port_type(),
            Self::Image(i) => i.raster().port_type(),
            Self::Mask(m) => m.raster().port_type(),
            Self::Device(d) => d.raster().port_type(),
            Self::Scalar(_) => PortType::Scalar,
            Self::Table(_) => PortType::Table,
            Self::Encoded(e) => PortType::Encoded { format: e.format() },
        }
    }

    /// What it is without its samples, if it is a raster, on the host or a GPU.
    pub fn raster(&self) -> Option<Raster> {
        match self {
            Self::Raw(m) => Some(m.raster()),
            Self::Image(i) => Some(i.raster()),
            Self::Mask(m) => Some(m.raster()),
            Self::Device(d) => Some(d.raster()),
            Self::Scalar(_) | Self::Table(_) | Self::Encoded(_) => None,
        }
    }

    /// Whether it is on a GPU.
    pub fn on_gpu(&self) -> bool {
        matches!(self, Self::Device(_))
    }

    /// A frame's pixels, copied into a value: a Bayer mosaic as a raw mosaic, and grey,
    /// RGB, RGBA and planes of floats (1, 3 or 4 of them, interleaved) as an image.
    pub fn from_frame(frame: &impl PixelView) -> Result<Value> {
        let layout = *frame.layout();
        let (w, h) = (layout.width, layout.height);
        let bytes = |y: u32| frame.row(0, y);
        let words = |y: u32| frame.samples_u16(y);
        let gather_u8 = || (0..h).flat_map(bytes).copied().collect::<Vec<u8>>();
        let gather_u16 = || (0..h).flat_map(words).collect::<Vec<u16>>();
        Ok(match layout.format {
            PixelFormat::Bayer8 { pattern } => {
                let sites = Image::new(w, h, Channels::One, gather_u8())?;
                Value::Raw(Mosaic::new(pattern, 8, sites)?)
            }
            PixelFormat::Bayer16 {
                pattern,
                significant_bits,
            } => {
                let sites = Image::new(w, h, Channels::One, gather_u16())?;
                Value::Raw(Mosaic::new(pattern, significant_bits, sites)?)
            }
            PixelFormat::Mono8 => Image::new(w, h, Channels::One, gather_u8())?.into(),
            PixelFormat::Rgb8 => Image::new(w, h, Channels::Three, gather_u8())?.into(),
            PixelFormat::Rgba8 => Image::new(w, h, Channels::Four, gather_u8())?.into(),
            PixelFormat::Mono16 { .. } => Image::new(w, h, Channels::One, gather_u16())?.into(),
            PixelFormat::Rgb16 => Image::new(w, h, Channels::Three, gather_u16())?.into(),
            PixelFormat::PlanarF32 { planes } => {
                let channels = Channels::try_from(planes).map_err(Error::invalid_argument)?;
                let n = usize::from(planes);
                let mut samples = vec![0f32; w as usize * h as usize * n];
                for p in 0..n {
                    for y in 0..h {
                        let row = frame.row(p, y).as_chunks::<4>().0;
                        for (x, b) in row.iter().enumerate() {
                            samples[(y as usize * w as usize + x) * n + p] = f32::from_le_bytes(*b);
                        }
                    }
                }
                Image::new(w, h, channels, samples)?.into()
            }
            other => {
                return Err(Error::invalid_argument(format!(
                    "a frame's pixels are {other:?}, which no value holds yet"
                )));
            }
        })
    }
}

impl<T: Sample> From<Image<T>> for Value
where
    AnyImage: From<Image<T>>,
{
    fn from(image: Image<T>) -> Self {
        Self::Image(image.into())
    }
}

impl From<Mosaic> for Value {
    fn from(mosaic: Mosaic) -> Self {
        Self::Raw(mosaic)
    }
}

impl From<Mask> for Value {
    fn from(mask: Mask) -> Self {
        Self::Mask(mask)
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Self::Scalar(n)
    }
}

impl From<Table> for Value {
    fn from(table: Table) -> Self {
        Self::Table(table)
    }
}

impl From<Encoded> for Value {
    fn from(encoded: Encoded) -> Self {
        Self::Encoded(encoded)
    }
}

impl From<DeviceValue> for Value {
    fn from(value: DeviceValue) -> Self {
        Self::Device(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use tetera_core::frame::{FrameLayout, FramePool, HostAllocator};

    fn rgb(width: u32, height: u32) -> Image<u8> {
        let n = width as usize * height as usize * 3;
        Image::new(
            width,
            height,
            Channels::Three,
            (0..n).map(|i| i as u8).collect(),
        )
        .unwrap()
    }

    #[test]
    fn an_image_reads_its_rows_without_their_padding() {
        // Two rows of two grey pixels, each row padded to four samples, the last one not.
        let image = Image::with_stride(2, 2, Channels::One, 4, vec![1u16, 2, 0, 0, 3, 4]).unwrap();
        assert_eq!((image.width(), image.height(), image.stride()), (2, 2, 4));
        assert_eq!(image.row(1), [3, 4]);
        assert!(image.row(2).is_empty());
        assert_eq!(image.rows().collect::<Vec<_>>(), [&[1, 2][..], &[3, 4]]);
        assert_eq!(image.pixel(1, 0), Some(&[2][..]));
        assert_eq!((image.pixel(2, 0), image.pixel(0, 2)), (None, None));
        let packed = Image::new(2, 2, Channels::One, vec![1u16, 2, 3, 4]).unwrap();
        assert_eq!(image, packed, "equal pixels, whatever the stride");
        assert_eq!(rgb(2, 1).pixel(1, 0), Some(&[3, 4, 5][..]));
        assert_eq!(format!("{packed:?}"), "Image(2 × 2, 1 of u16, stride 2)");
        assert_eq!(
            packed.raster().port_type(),
            PortType::image(Channels::One, SampleType::U16)
        );
    }

    #[test]
    fn an_impossible_image_is_refused() {
        let err = |r: Result<Image<f32>>| r.unwrap_err().to_string();
        assert_eq!(
            err(Image::new(0, 2, Channels::One, vec![])),
            "an image needs pixels, not 0 × 2"
        );
        assert_eq!(
            err(Image::with_stride(3, 1, Channels::Three, 8, vec![0.0; 9])),
            "a stride of 8 samples is shorter than a row of 9"
        );
        assert_eq!(
            err(Image::new(2, 2, Channels::Four, vec![0.0; 15])),
            "a 2 × 2 image of 4 channels, its rows 8 samples apart, holds 16 samples, not 15"
        );
        assert_eq!(
            err(Image::with_stride(1, 2, Channels::One, 3, vec![0.0; 7])),
            "a 1 × 2 image of 1 channel, its rows 3 samples apart, holds 4 to 6 samples, not 7"
        );
        assert!(Image::<u8>::filled(u32::MAX, u32::MAX, Channels::Four, 0).is_err());
    }

    #[test]
    fn a_shared_image_is_copied_only_when_changed() {
        let a = rgb(2, 2);
        let mut b = a.clone();
        assert!(a.shares_with(&b));
        b.row_mut(1)[0] = 99;
        assert!(!a.shares_with(&b), "copied on the write");
        assert_eq!((a.row(1)[0], b.row(1)[0]), (6, 99));
        assert_ne!(a, b);
        let mut alone = rgb(1, 1);
        alone.row_mut(0).copy_from_slice(&[7, 8, 9]);
        assert!(alone.row_mut(5).is_empty());
        assert_eq!(alone.into_samples(), [7, 8, 9]);
        assert_eq!(
            a.clone().into_samples().len(),
            12,
            "a copy, as `a` still shares it"
        );
    }

    #[test]
    fn a_mosaic_has_one_channel_and_bits_its_sites_can_hold() {
        let sites = Image::new(2, 2, Channels::One, vec![0u16, 4095, 7, 9]).unwrap();
        let raw = Mosaic::new(BayerPattern::Grbg, 12, sites.clone()).unwrap();
        assert_eq!(
            (raw.pattern(), raw.significant_bits()),
            (BayerPattern::Grbg, 12)
        );
        assert_eq!(raw.sites(), &Sites::U16(sites.clone()));
        let kind = RasterKind::Raw {
            pattern: BayerPattern::Grbg,
            significant_bits: 12,
            sample: SampleType::U16,
        };
        assert_eq!(
            raw.raster(),
            Raster {
                kind,
                width: 2,
                height: 2
            }
        );
        assert_eq!(Value::from(raw.clone()).port_type(), PortType::Raw);
        let err = |r: Result<Mosaic>| r.unwrap_err().to_string();
        assert_eq!(
            err(Mosaic::new(BayerPattern::Rggb, 17, sites)),
            "a mosaic of 16-bit sites has 1 to 16 significant bits, not 17"
        );
        let bytes = Image::new(2, 1, Channels::One, vec![1u8, 2]).unwrap();
        assert_eq!(
            err(Mosaic::new(BayerPattern::Rggb, 12, bytes.clone())),
            "a mosaic of 8-bit sites has 1 to 8 significant bits, not 12"
        );
        assert!(Mosaic::new(BayerPattern::Rggb, 8, bytes).is_ok());
        assert_eq!(
            err(Mosaic::new(BayerPattern::Rggb, 8, rgb(1, 1))),
            "a mosaic's sites are one channel, not 3"
        );
        let mut changed = raw;
        let Sites::U16(s) = changed.sites_mut() else {
            unreachable!()
        };
        s.row_mut(0)[0] = 1;
        assert_eq!(changed.raster().width, 2);
    }

    #[test]
    fn a_mask_is_one_channel_inside_where_not_zero() {
        let mask = Mask::from_fn(3, 2, |x, y| x == y).unwrap();
        assert_eq!(mask.image().row(0), [255, 0, 0]);
        assert!(mask.contains(1, 1) && !mask.contains(1, 0) && !mask.contains(9, 9));
        assert_eq!(mask.count(), 2);
        assert_eq!(Value::from(mask.clone()).port_type(), PortType::Mask);
        assert_eq!(mask.raster().row_bytes(), 3);
        let err = Mask::new(rgb(1, 1)).unwrap_err().to_string();
        assert_eq!(err, "a mask is one channel, not 3");
        let ones = Image::new(2, 1, Channels::One, vec![1u8, 0]).unwrap();
        assert!(
            Mask::new(ones).unwrap().contains(0, 0),
            "any byte but 0 is inside"
        );
    }

    #[test]
    fn each_value_knows_its_type_and_whether_it_is_a_raster() {
        let floats = Image::filled(2, 2, Channels::Four, 0.5f32).unwrap();
        let jpeg = Encoded::new(Encoding::Jpeg, vec![0xFF, 0xD8]);
        let mut table = Table::new();
        table.insert("mean".into(), serde_json::json!([1.5, 2.0, 3.0]));
        let cases = [
            (
                Value::from(floats),
                PortType::image(Channels::Four, SampleType::F32),
                true,
            ),
            (
                Value::from(rgb(1, 1)),
                PortType::image(Channels::Three, SampleType::U8),
                true,
            ),
            (Value::from(2.5), PortType::Scalar, false),
            (Value::from(table), PortType::Table, false),
            (
                Value::from(jpeg.clone()),
                PortType::Encoded {
                    format: Encoding::Jpeg,
                },
                false,
            ),
        ];
        for (value, ty, raster) in cases {
            assert_eq!(value.port_type(), ty, "{value:?}");
            assert_eq!(value.raster().is_some(), raster, "{value:?}");
            assert!(!value.on_gpu());
        }
        assert_eq!(
            (jpeg.format(), jpeg.bytes()),
            (Encoding::Jpeg, &[0xFF, 0xD8][..])
        );
    }

    #[test]
    fn a_raster_names_the_frame_format_that_holds_it() {
        let image = |c, s| Raster {
            kind: RasterKind::Image {
                channels: c,
                sample: s,
            },
            width: 4,
            height: 2,
        };
        use crate::port::{Channels as C, SampleType as S};
        assert_eq!(
            image(C::Three, S::U8).pixel_format(),
            Some(PixelFormat::Rgb8)
        );
        assert_eq!(
            image(C::Four, S::U8).pixel_format(),
            Some(PixelFormat::Rgba8)
        );
        assert_eq!(
            image(C::One, S::F32).pixel_format(),
            Some(PixelFormat::PlanarF32 { planes: 1 })
        );
        assert_eq!(
            image(C::Four, S::U16).pixel_format(),
            None,
            "core has no RGBA16"
        );
        assert_eq!(image(C::Three, S::F32).row_bytes(), 48);
        let raw = |sample| Raster {
            kind: RasterKind::Raw {
                pattern: BayerPattern::Bggr,
                significant_bits: 8,
                sample,
            },
            width: 4,
            height: 2,
        };
        assert_eq!(
            raw(S::U8).pixel_format(),
            Some(PixelFormat::Bayer8 {
                pattern: BayerPattern::Bggr
            })
        );
        let words = PixelFormat::Bayer16 {
            pattern: BayerPattern::Bggr,
            significant_bits: 8,
        };
        assert_eq!(raw(S::U16).pixel_format(), Some(words));
        let mask = Raster {
            kind: RasterKind::Mask,
            width: 1,
            height: 1,
        };
        assert_eq!(
            (mask.pixel_format(), mask.channels(), mask.sample()),
            (None, C::One, S::U8)
        );
        let json = serde_json::to_value(raw(S::U16)).unwrap();
        assert_eq!(json["kind"]["kind"], "raw");
        assert_eq!(json["kind"]["pattern"], "BGGR");
    }

    /// A frame of `format`, its bytes counting up from 0.
    fn frame(format: PixelFormat, width: u32, height: u32) -> tetera_core::Frame {
        let layout = FrameLayout::new(format, width, height).unwrap();
        let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
        let mut f = pool.take().unwrap();
        for (i, b) in f.data_mut().iter_mut().enumerate() {
            *b = i as u8;
        }
        f.freeze()
    }

    #[test]
    fn a_frame_becomes_a_value_without_its_padding() {
        let raw = PixelFormat::bayer16(BayerPattern::Gbrg, 12).unwrap();
        let Value::Raw(mosaic) = Value::from_frame(&frame(raw, 3, 2)).unwrap() else {
            panic!("a mosaic")
        };
        assert_eq!(
            (mosaic.pattern(), mosaic.significant_bits()),
            (BayerPattern::Gbrg, 12)
        );
        let Sites::U16(sites) = mosaic.sites() else {
            panic!("words")
        };
        // Rows are 64 bytes apart: row 1 starts at byte 64, little-endian words.
        assert_eq!(sites.row(0), [0x0100, 0x0302, 0x0504]);
        assert_eq!(sites.row(1), [0x4140, 0x4342, 0x4544]);
        let bayer8 = PixelFormat::Bayer8 {
            pattern: BayerPattern::Rggb,
        };
        let Value::Raw(m8) = Value::from_frame(&frame(bayer8, 2, 2)).unwrap() else {
            panic!()
        };
        assert_eq!(
            m8.sites(),
            &Sites::U8(Image::new(2, 2, Channels::One, vec![0, 1, 64, 65]).unwrap())
        );
        let rgb = Value::from_frame(&frame(PixelFormat::Rgb8, 1, 2)).unwrap();
        assert_eq!(
            rgb,
            Value::from(Image::new(1, 2, Channels::Three, vec![0u8, 1, 2, 64, 65, 66]).unwrap())
        );
        let grey16 = Value::from_frame(&frame(PixelFormat::mono16(10).unwrap(), 1, 1)).unwrap();
        assert_eq!(
            grey16.port_type(),
            PortType::image(Channels::One, SampleType::U16)
        );
        for (format, ty) in [
            (
                PixelFormat::Mono8,
                PortType::image(Channels::One, SampleType::U8),
            ),
            (
                PixelFormat::Rgba8,
                PortType::image(Channels::Four, SampleType::U8),
            ),
            (
                PixelFormat::Rgb16,
                PortType::image(Channels::Three, SampleType::U16),
            ),
        ] {
            assert_eq!(
                Value::from_frame(&frame(format, 2, 2)).unwrap().port_type(),
                ty
            );
        }
        let err =
            Value::from_frame(&frame(PixelFormat::PlanarF32 { planes: 2 }, 1, 1)).unwrap_err();
        assert_eq!(err.message(), "an image has 1, 3 or 4 channels, not 2");
    }

    #[test]
    fn planes_of_floats_become_an_interleaved_image() {
        let layout = FrameLayout::new(PixelFormat::PlanarF32 { planes: 3 }, 2, 1).unwrap();
        let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
        let mut f = pool.take().unwrap();
        let plane = layout.plane_bytes();
        for (p, value) in [(0, [1.0f32, 2.0]), (1, [10.0, 20.0]), (2, [100.0, 200.0])] {
            for (x, v) in value.iter().enumerate() {
                let at = p * plane + x * 4;
                f.data_mut()[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        let value = Value::from_frame(&f.freeze()).unwrap();
        let expected = Image::new(
            2,
            1,
            Channels::Three,
            vec![1.0f32, 10.0, 100.0, 2.0, 20.0, 200.0],
        );
        assert_eq!(value, Value::from(expected.unwrap()));
    }

    /// A GPU's buffer, in host memory, for tests.
    #[derive(Debug)]
    struct Fake(usize);

    impl DeviceBuffer for Fake {
        fn device(&self) -> &str {
            "fake:0"
        }

        fn bytes(&self) -> usize {
            self.0
        }
    }

    #[test]
    fn a_device_value_is_checked_and_known_by_its_buffer() {
        let raster = rgb(4, 2).raster();
        let buffer: Arc<dyn DeviceBuffer> = Arc::new(Fake(64 + 12));
        let on_gpu = DeviceValue::new(raster, 64, buffer.clone()).unwrap();
        assert_eq!((on_gpu.raster(), on_gpu.pitch()), (raster, 64));
        assert_eq!(on_gpu.buffer().device(), "fake:0");
        assert_eq!(on_gpu.buffer_as::<Fake>().map(|f| f.0), Some(76));
        let value = Value::from(on_gpu.clone());
        assert!(value.on_gpu());
        assert_eq!(
            value.port_type(),
            PortType::image(Channels::Three, SampleType::U8)
        );
        assert_eq!(value.raster(), Some(raster));
        assert_eq!(on_gpu, on_gpu.clone(), "the same buffer");
        let another = DeviceValue::new(raster, 64, Arc::new(Fake(76))).unwrap();
        assert_ne!(on_gpu, another, "another buffer, though the same raster");
        assert!(format!("{on_gpu:?}").contains("Fake(76)"));
        let err = |pitch, bytes| {
            DeviceValue::new(raster, pitch, Arc::new(Fake(bytes)))
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            err(11, 100),
            "a pitch of 11 bytes isn't whole samples of a row of 12"
        );
        assert_eq!(
            err(64, 75),
            "a buffer of 75 bytes can't hold a 4 × 2 raster with a pitch of 64"
        );
        let words = Image::<u16>::filled(1, 1, Channels::One, 0)
            .unwrap()
            .raster();
        assert!(
            DeviceValue::new(words, 3, Arc::new(Fake(3))).is_err(),
            "half a sample"
        );
        let empty = Raster { width: 0, ..raster };
        assert!(DeviceValue::new(empty, 64, buffer).is_err());
    }

    proptest! {
        #[test]
        fn any_padded_image_reads_back_the_pixels_it_was_given(
            width in 1u32..20, height in 1u32..20, pad in 0usize..7, c in 0usize..3,
        ) {
            let channels = [Channels::One, Channels::Three, Channels::Four][c];
            let row = width as usize * channels.count();
            let stride = row + pad;
            let samples: Vec<u16> = (0..stride * height as usize).map(|i| i as u16).collect();
            let image = Image::with_stride(width, height, channels, stride, samples).unwrap();
            let packed: Vec<u16> = image.rows().flatten().copied().collect();
            prop_assert_eq!(packed.len(), row * height as usize);
            let again = Image::new(width, height, channels, packed).unwrap();
            prop_assert_eq!(&again, &image);
            for y in 0..height {
                prop_assert_eq!(image.row(y)[0], (y as usize * stride) as u16);
            }
        }
    }
}
