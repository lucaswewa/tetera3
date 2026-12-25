//! A node's values as ABI 1 carries them (ADR-0029), both ways, each in one layout:
//!
//! - **The host lends** each input by its address and layout, read only, and copies
//!   nothing: a frame's or an image's samples where it keeps them, a JPEG image's bytes, a
//!   scalar's number, and a table's JSON, kept for the call ([`lend`]).
//! - **The library reads** each input through a view checked against its layout, which
//!   can't read past the bytes lent, and copies it into a value of its own, so that a step
//!   holds nothing of the host's ([`read`]). After the run, it tells whether the step kept
//!   it ([`Read::kept`]).
//! - **The library asks** for each output at its sizes ([`ask`]). **The host makes** its
//!   buffer, its samples zero and a guard after them ([`make`]). **The library fills** it
//!   through a view that can't write past it ([`fill`]). **The host keeps** the buffer as the
//!   output's samples, once it has found the guard as it made it ([`Made::finish`]): so
//!   nothing the library allocates crosses.
//!
//! A frame's or an image's kind says its samples' type and the channels it may have, and a
//! mosaic's its significant bits.
//!
//! Ported from Tetera's `tetera-ext-sdk/src/values.rs`, its views and checks, and
//! `tetera-ext-sdk/src/owned.rs`, its host's values, here the pipeline's.

use crate::abi::{self, Kind, Str, Value as Lent};
use crate::host::MAX_OUTPUT;
use std::alloc::{self, Layout};
use std::sync::{Arc, Weak};
use tetera_core::frame::BayerPattern;
use tetera_node_api::{
    AnyImage, Channels, Encoded, Encoding, Image, Mask, Mosaic, Sample, SampleType, Sites, Table,
    Value,
};

/// What a frame's or an image's kind says: its samples' type, the channels it may have, and
/// a mosaic's most significant bits.
#[derive(Debug, Clone, Copy)]
struct Shape {
    sample: SampleType,
    channels: &'static [u32],
    most_bits: Option<u32>,
}

/// The shape of a frame's or an image's kind; none for any other.
fn shape(kind: Kind) -> Option<Shape> {
    const ANY: &[u32] = &[1, 3, 4];
    const ONE: &[u32] = &[1];
    let (sample, channels, most_bits) = match kind {
        Kind::RAW_U16 => (SampleType::U16, ONE, Some(16)),
        Kind::RAW_U8 => (SampleType::U8, ONE, Some(8)),
        Kind::IMAGE_U8 => (SampleType::U8, ANY, None),
        Kind::IMAGE_U16 => (SampleType::U16, ANY, None),
        Kind::IMAGE_F32 => (SampleType::F32, ANY, None),
        Kind::MASK => (SampleType::U8, ONE, None),
        _ => return None,
    };
    Some(Shape {
        sample,
        channels,
        most_bits,
    })
}

/// ABI 1's number for a mosaic's first tile.
fn bayer_of(pattern: BayerPattern) -> u32 {
    match pattern {
        BayerPattern::Rggb => abi::bayer::RGGB,
        BayerPattern::Bggr => abi::bayer::BGGR,
        BayerPattern::Grbg => abi::bayer::GRBG,
        BayerPattern::Gbrg => abi::bayer::GBRG,
    }
}

/// The first tile ABI 1's `bayer` names.
fn pattern_of(bayer: u32) -> Result<BayerPattern, String> {
    match bayer {
        abi::bayer::RGGB => Ok(BayerPattern::Rggb),
        abi::bayer::BGGR => Ok(BayerPattern::Bggr),
        abi::bayer::GRBG => Ok(BayerPattern::Grbg),
        abi::bayer::GBRG => Ok(BayerPattern::Gbrg),
        other => Err(format!("its tile is {other}, which ABI 1 has no tile for")),
    }
}

/// The channels `n` says.
fn channels_of(n: u32) -> Result<Channels, String> {
    match n {
        1 => Ok(Channels::One),
        3 => Ok(Channels::Three),
        4 => Ok(Channels::Four),
        other => Err(format!("it has {other} channels")),
    }
}

/// An error of the node API's, in its words.
fn words(e: tetera_core::Error) -> String {
    e.message().to_owned()
}

/// `value`'s frame or image, checked as its kind says: its channels, and a mosaic's tile and
/// bits.
fn checked(value: &Lent) -> Result<Shape, String> {
    let shape = shape(value.kind)
        .ok_or_else(|| format!("its kind is {}, which ABI 1 doesn't have", (value.kind).0))?;
    if !shape.channels.contains(&value.channels) {
        return Err(format!("it has {} channels", value.channels));
    }
    if let Some(most) = shape.most_bits {
        pattern_of(value.bayer)?;
        if !(1..=most).contains(&value.bits) {
            return Err(format!(
                "its {most}-bit sites have {} significant bits",
                value.bits
            ));
        }
    }
    Ok(shape)
}

/// Whether `value`'s sizes, stride and bytes are a frame's or an image's, of samples of
/// `size` bytes: the samples its bytes hold, and its stride in samples.
fn layout_of(value: &Lent, size: usize) -> Result<(usize, usize), String> {
    if value.width == 0 || value.height == 0 {
        return Err(format!("it is {} × {}", value.width, value.height));
    }
    let row = (value.width as usize)
        .checked_mul(value.channels as usize)
        .and_then(|n| n.checked_mul(size))
        .ok_or("its rows are too long")?;
    if value.stride < row || !value.stride.is_multiple_of(size) {
        return Err(format!(
            "its stride, {} bytes, isn't whole samples of a row of {row}",
            value.stride
        ));
    }
    let needed = (value.stride)
        .checked_mul(value.height as usize - 1)
        .and_then(|n| n.checked_add(row))
        .ok_or("it is too large")?;
    if value.len < needed {
        return Err(format!(
            "it holds {} bytes, fewer than its {needed}",
            value.len
        ));
    }
    if value.len > isize::MAX as usize {
        return Err(format!(
            "it holds {} bytes, more than memory can",
            value.len
        ));
    }
    // A sample's alignment is its size, for each of ABI 1's types.
    if value.data.is_null() || !(value.data as usize).is_multiple_of(size) {
        return Err("its samples aren't where an image of its type can be".into());
    }
    Ok((value.len / size, value.stride / size))
}

/// `samples`' bytes.
#[allow(unsafe_code)]
fn bytes_of<T: Sample>(samples: &[T]) -> &[u8] {
    // SAFETY: a sample is a `u8`, a `u16` or an `f32`, which has no padding: its bytes are
    // readable as bytes, borrowed as the samples are.
    unsafe { std::slice::from_raw_parts(samples.as_ptr().cast::<u8>(), size_of_val(samples)) }
}

/// `samples`' bytes, to write.
#[allow(unsafe_code)]
fn bytes_of_mut<T: Sample>(samples: &mut [T]) -> &mut [u8] {
    // SAFETY: as for `bytes_of`; and any bytes are a sample of each of the three types, so
    // whatever is written stays one. The view is borrowed as the samples are.
    unsafe {
        std::slice::from_raw_parts_mut(samples.as_mut_ptr().cast::<u8>(), size_of_val(samples))
    }
}

// The host's side: inputs lent, outputs made.

/// `value`, lent as ABI 1's, read only: its samples or its bytes where the host keeps them,
/// and a table's JSON kept in `texts`, which must outlive the loan. Nothing is copied.
pub(crate) fn lend(value: &Value, texts: &mut Vec<String>) -> Result<Lent, String> {
    Ok(match value {
        Value::Raw(mosaic) => {
            let (kind, sites) = match mosaic.sites() {
                Sites::U8(sites) => (Kind::RAW_U8, raster(sites)),
                Sites::U16(sites) => (Kind::RAW_U16, raster(sites)),
            };
            Lent {
                kind,
                bayer: bayer_of(mosaic.pattern()),
                bits: u32::from(mosaic.significant_bits()),
                ..sites
            }
        }
        Value::Image(AnyImage::U8(image)) => Lent {
            kind: Kind::IMAGE_U8,
            ..raster(image)
        },
        Value::Image(AnyImage::U16(image)) => Lent {
            kind: Kind::IMAGE_U16,
            ..raster(image)
        },
        Value::Image(AnyImage::F32(image)) => Lent {
            kind: Kind::IMAGE_F32,
            ..raster(image)
        },
        Value::Mask(mask) => Lent {
            kind: Kind::MASK,
            ..raster(mask.image())
        },
        Value::Scalar(number) => Lent {
            kind: Kind::SCALAR,
            scalar: *number,
            ..Lent::NONE
        },
        Value::Table(table) => {
            let json = serde_json::to_string(table)
                .map_err(|e| format!("its table won't serialise: {e}"))?;
            // A string's text stays where it is when `texts` grows: only the string moves.
            texts.push(json);
            let text = texts.last().map_or(Str::EMPTY, |json| Str::of(json));
            Lent {
                kind: Kind::TABLE,
                text,
                ..Lent::NONE
            }
        }
        Value::Encoded(encoded) => match encoded.format() {
            Encoding::Jpeg => {
                let bytes = encoded.bytes();
                Lent {
                    kind: Kind::JPEG,
                    // Lent read only: ABI 1's inputs are never written.
                    data: bytes.as_ptr().cast_mut(),
                    len: bytes.len(),
                    ..Lent::NONE
                }
            }
            other => {
                return Err(format!(
                    "it is encoded as {other}, which ABI 1 has no kind for"
                ));
            }
        },
        Value::Device(_) => {
            return Err("it is on a GPU, and ABI 1 carries values on the host".into());
        }
        other => {
            return Err(format!(
                "it is {}, which ABI 1 has no kind for",
                other.port_type()
            ));
        }
    })
}

/// `image`'s layout and samples, where the host keeps them, its kind to be said.
fn raster<T: Sample>(image: &Image<T>) -> Lent {
    let samples = image.samples();
    Lent {
        channels: image.channels().count() as u32,
        width: image.width(),
        height: image.height(),
        stride: image.stride() * size_of::<T>(),
        // Lent read only: ABI 1's inputs are never written.
        data: samples.as_ptr().cast::<u8>().cast_mut(),
        len: size_of_val(samples),
        ..Lent::NONE
    }
}

/// The value `lent` holds, a scalar or a table, read.
///
/// # Safety
///
/// A table's text must be readable, and unchanged, for the length of the call.
#[allow(unsafe_code)]
pub(crate) unsafe fn take(lent: &Lent) -> Result<Value, String> {
    match lent.kind {
        Kind::SCALAR => Ok(Value::Scalar(lent.scalar)),
        Kind::TABLE => {
            // SAFETY: as the caller promises.
            let text = unsafe { lent.text.as_str() }.ok_or("its table isn't UTF-8")?;
            serde_json::from_str::<Table>(text)
                .map(Value::Table)
                .map_err(|e| format!("its table isn't a JSON object: {e}"))
        }
        Kind(other) => Err(format!("its kind is {other}, which ABI 1 doesn't have")),
    }
}

/// An output the host made, as a run gave it: a value taken at once, or a buffer the library
/// fills.
#[derive(Debug)]
pub(crate) enum Output {
    /// A scalar or a table, the host's once taken.
    Taken(Value),
    /// A frame's, an image's or a JPEG image's buffer.
    Made(Made),
}

/// What the host makes of the output `spec` asks for: a scalar or a table taken at once; a
/// frame's, an image's or a JPEG image's buffer.
///
/// # Safety
///
/// A table's text must be readable, and unchanged, for the length of the call.
#[allow(unsafe_code)]
pub(crate) unsafe fn output(spec: &Lent) -> Result<Output, String> {
    match spec.kind {
        // SAFETY: as the caller promises.
        Kind::SCALAR | Kind::TABLE => unsafe { take(spec) }.map(Output::Taken),
        _ => make(spec).map(Output::Made),
    }
}

/// An output's buffer, as the host made it: the value lent to the library to fill, and its
/// samples, a guard after them.
#[derive(Debug)]
pub(crate) struct Made {
    lent: Lent,
    buffer: Buffer,
    /// The samples before the guard.
    samples: usize,
}

/// The samples of an output's buffer, of its kind's type.
#[derive(Debug)]
enum Buffer {
    U8(Vec<u8>),
    U16(Vec<u16>),
    F32(Vec<f32>),
}

/// The bytes of guard after an output a row of `row` bytes long, or of `row` bytes: a row,
/// to catch a row too many, within 64 bytes and 64 KiB.
fn guard(row: usize) -> usize {
    row.clamp(64, 64 << 10)
}

/// The guard's byte at `i`: a pattern, so that a library writing its own value over it
/// changes it.
fn pattern(i: usize) -> u8 {
    ((i ^ (i >> 8)) as u8).wrapping_mul(0x9d) ^ 0xa5
}

/// `n` samples of zero, or why not: an allocation that fails is refused, never the end of
/// the server.
#[allow(unsafe_code)]
fn zeroed<T: Sample>(n: usize) -> Result<Vec<T>, String> {
    let layout =
        Layout::array::<T>(n).map_err(|_| format!("{n} samples are more than memory can hold"))?;
    if layout.size() == 0 {
        return Ok(Vec::new());
    }
    // SAFETY: the layout's size isn't zero.
    let at = unsafe { alloc::alloc_zeroed(layout) };
    if at.is_null() {
        return Err(format!("the host can't allocate {} bytes", layout.size()));
    }
    // SAFETY: `at` is the global allocator's, of the layout of `n` samples of `T`, and its
    // bytes are zero, which is a sample of each type: so `n` samples, and room for `n`.
    Ok(unsafe { Vec::from_raw_parts(at.cast::<T>(), n, n) })
}

/// The buffer of the output `spec` asks for, a frame's, an image's or a JPEG image's, at its
/// sizes, of no more than [`MAX_OUTPUT`] bytes: its samples zero, and a guard after them.
pub(crate) fn make(spec: &Lent) -> Result<Made, String> {
    if spec.kind == Kind::JPEG {
        if spec.len > MAX_OUTPUT {
            return Err(format!(
                "{} bytes is larger than {MAX_OUTPUT} bytes",
                spec.len
            ));
        }
        let buffer = Buffer::U8(zeroed(spec.len + guard(spec.len))?);
        let lent = Lent {
            kind: Kind::JPEG,
            len: spec.len,
            ..Lent::NONE
        };
        return Ok(Made::new(lent, buffer, spec.len));
    }
    let shape = checked(spec)?;
    let (width, height, channels) = (spec.width, spec.height, spec.channels);
    if width == 0 || height == 0 {
        return Err(format!("it is {width} × {height}"));
    }
    let size = shape.sample.bytes();
    let too_large = || format!("{width} × {height} × {channels} is larger than {MAX_OUTPUT} bytes");
    let samples = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(channels as usize))
        .filter(|n| n.checked_mul(size).is_some_and(|bytes| bytes <= MAX_OUTPUT))
        .ok_or_else(too_large)?;
    // Within the samples' bytes, so within `MAX_OUTPUT`.
    let row = width as usize * channels as usize * size;
    let extra = guard(row).div_ceil(size);
    let buffer = match shape.sample {
        SampleType::U8 => Buffer::U8(zeroed(samples + extra)?),
        SampleType::U16 => Buffer::U16(zeroed(samples + extra)?),
        SampleType::F32 => Buffer::F32(zeroed(samples + extra)?),
    };
    let lent = Lent {
        kind: spec.kind,
        channels,
        width,
        height,
        stride: row,
        bayer: spec.bayer,
        bits: spec.bits,
        len: samples * size,
        ..Lent::NONE
    };
    Ok(Made::new(lent, buffer, samples))
}

impl Made {
    /// `lent`'s buffer, `buffer`, its guard written after its first `samples`, and its
    /// address in the value to lend.
    fn new(mut lent: Lent, mut buffer: Buffer, samples: usize) -> Self {
        let guard = match &mut buffer {
            Buffer::U8(v) => bytes_of_mut(&mut v[samples..]),
            Buffer::U16(v) => bytes_of_mut(&mut v[samples..]),
            Buffer::F32(v) => bytes_of_mut(&mut v[samples..]),
        };
        for (i, byte) in guard.iter_mut().enumerate() {
            *byte = pattern(i);
        }
        // Its address taken last, as no reference to the buffer is made after it until the
        // library has given it back.
        lent.data = match &mut buffer {
            Buffer::U8(v) => v.as_mut_ptr(),
            Buffer::U16(v) => v.as_mut_ptr().cast(),
            Buffer::F32(v) => v.as_mut_ptr().cast(),
        };
        Self {
            lent,
            buffer,
            samples,
        }
    }

    /// The value lent to the library to fill: its kind and sizes as asked, its stride the
    /// host's, its rows packed, and its buffer, the host's.
    pub(crate) fn lent(&self) -> Lent {
        self.lent
    }

    /// Whether the library wrote past it: its guard isn't as the host made it.
    pub(crate) fn wrote_past(&self) -> bool {
        let guard = match &self.buffer {
            Buffer::U8(v) => bytes_of(&v[self.samples..]),
            Buffer::U16(v) => bytes_of(&v[self.samples..]),
            Buffer::F32(v) => bytes_of(&v[self.samples..]),
        };
        guard
            .iter()
            .enumerate()
            .any(|(i, &byte)| byte != pattern(i))
    }

    /// The output, its samples the buffer the host made, but a JPEG image's, which are
    /// shared as one block: copied once, on the host.
    pub(crate) fn finish(self) -> Result<Value, String> {
        let Made {
            lent,
            buffer,
            samples,
        } = self;
        if let (Kind::JPEG, Buffer::U8(bytes)) = (lent.kind, &buffer) {
            return Ok(Value::Encoded(Encoded::new(
                Encoding::Jpeg,
                &bytes[..samples],
            )));
        }
        let c = channels_of(lent.channels)?;
        Ok(match (lent.kind, buffer) {
            (Kind::IMAGE_U8, Buffer::U8(v)) => Value::from(packed(&lent, c, v, samples)?),
            (Kind::IMAGE_U16, Buffer::U16(v)) => Value::from(packed(&lent, c, v, samples)?),
            (Kind::IMAGE_F32, Buffer::F32(v)) => Value::from(packed(&lent, c, v, samples)?),
            (Kind::MASK, Buffer::U8(v)) => {
                Value::Mask(Mask::new(packed(&lent, c, v, samples)?).map_err(words)?)
            }
            (Kind::RAW_U8, Buffer::U8(v)) => mosaic(&lent, packed(&lent, c, v, samples)?)?,
            (Kind::RAW_U16, Buffer::U16(v)) => mosaic(&lent, packed(&lent, c, v, samples)?)?,
            (kind, _) => return Err(format!("its kind is {}, made as another", kind.0)),
        })
    }
}

/// The first `n` of `samples`, `lent`'s image, the guard after them let go of: its bytes
/// stay with the buffer, unused, as giving them back could move the samples.
fn packed<T: Sample>(
    lent: &Lent,
    channels: Channels,
    mut samples: Vec<T>,
    n: usize,
) -> Result<Image<T>, String> {
    samples.truncate(n);
    Image::new(lent.width, lent.height, channels, samples).map_err(words)
}

/// The mosaic `lent` says, of `sites`.
fn mosaic(lent: &Lent, sites: impl Into<Sites>) -> Result<Value, String> {
    let pattern = pattern_of(lent.bayer)?;
    let bits = u8::try_from(lent.bits)
        .map_err(|_| format!("its sites have {} significant bits", lent.bits))?;
    Mosaic::new(pattern, bits, sites)
        .map(Value::Raw)
        .map_err(words)
}

// The library's side: inputs read, outputs asked for and filled.

/// An input as the library reads it: a value of its own, and what tells whether the step
/// kept it.
#[derive(Debug)]
pub(crate) struct Read {
    /// The value, the library's.
    pub value: Value,
    /// A JPEG image's bytes, watched, as an encoded value shares them out of sight.
    bytes: Option<Weak<[u8]>>,
}

impl Read {
    /// Whether the step kept the value past its call, now that the glue lets go of its own:
    /// its samples still shared. A frame's or an image's are copied to find it out, if they
    /// are.
    pub(crate) fn kept(self) -> bool {
        match self.value {
            Value::Image(AnyImage::U8(image)) => shared(image),
            Value::Image(AnyImage::U16(image)) => shared(image),
            Value::Image(AnyImage::F32(image)) => shared(image),
            Value::Mask(mask) => {
                let image = mask.image().clone();
                drop(mask);
                shared(image)
            }
            Value::Raw(mosaic) => {
                let sites = mosaic.sites().clone();
                drop(mosaic);
                match sites {
                    Sites::U8(sites) => shared(sites),
                    Sites::U16(sites) => shared(sites),
                }
            }
            value => {
                drop(value);
                (self.bytes).is_some_and(|bytes| bytes.strong_count() > 0)
            }
        }
    }
}

/// Whether `image`'s samples are shared with a value out of sight: if they are, those it
/// gives up are a copy.
fn shared<T: Sample>(image: Image<T>) -> bool {
    let at = image.samples().as_ptr();
    let given = image.into_samples();
    given.as_ptr() != at
}

/// The input `lent` holds, read through a view checked against its layout, which can't read
/// past its bytes, and copied into a value of the library's own, in its layout.
///
/// # Safety
///
/// `lent`'s `len` bytes at `data`, and its text, must be readable, and unchanged, for the
/// length of the call.
#[allow(unsafe_code)]
pub(crate) unsafe fn read(lent: &Lent) -> Result<Read, String> {
    let own = |value| Read { value, bytes: None };
    match lent.kind {
        // SAFETY: as the caller promises.
        Kind::SCALAR | Kind::TABLE => unsafe { take(lent) }.map(own),
        Kind::JPEG => {
            // SAFETY: as the caller promises.
            let bytes: Arc<[u8]> = Arc::from(unsafe { view(lent) }?);
            let watched = Arc::downgrade(&bytes);
            Ok(Read {
                value: Value::Encoded(Encoded::new(Encoding::Jpeg, bytes)),
                bytes: Some(watched),
            })
        }
        kind => {
            checked(lent)?;
            let channels = channels_of(lent.channels)?;
            // SAFETY: as the caller promises, for each.
            let value = unsafe {
                match kind {
                    Kind::IMAGE_U8 => Value::from(copied::<u8>(lent, channels)?),
                    Kind::IMAGE_U16 => Value::from(copied::<u16>(lent, channels)?),
                    Kind::IMAGE_F32 => Value::from(copied::<f32>(lent, channels)?),
                    Kind::MASK => Value::Mask(Mask::new(copied(lent, channels)?).map_err(words)?),
                    Kind::RAW_U8 => mosaic(lent, copied::<u8>(lent, channels)?)?,
                    _ => mosaic(lent, copied::<u16>(lent, channels)?)?,
                }
            };
            Ok(own(value))
        }
    }
}

/// `lent`'s image of `T`, read through a view of its bytes, and copied in its layout: its
/// rows and the padding between them.
///
/// # Safety
///
/// As for [`read`].
#[allow(unsafe_code)]
unsafe fn copied<T: Sample>(lent: &Lent, channels: Channels) -> Result<Image<T>, String> {
    let (n, stride) = layout_of(lent, size_of::<T>())?;
    // SAFETY: `layout_of` found `data` non-null and aligned for `T`, and `n` samples within
    // the `len` bytes, no more than `isize::MAX`, which the caller promises are readable and
    // unchanged for the call.
    let view = unsafe { std::slice::from_raw_parts(lent.data.cast::<T>().cast_const(), n) };
    // Every row, with no padding after the last row's stride.
    let held = n.min(stride.saturating_mul(lent.height as usize));
    Image::with_stride(
        lent.width,
        lent.height,
        channels,
        stride,
        view[..held].to_vec(),
    )
    .map_err(words)
}

/// `lent`'s `len` bytes at `data`, viewed.
///
/// # Safety
///
/// As for [`read`].
#[allow(unsafe_code)]
unsafe fn view<'a>(lent: &Lent) -> Result<&'a [u8], String> {
    if lent.len == 0 {
        return Ok(&[]);
    }
    if lent.data.is_null() || lent.len > isize::MAX as usize {
        return Err("its bytes aren't where it says".into());
    }
    // SAFETY: as the caller promises: `len` readable bytes at `data`, checked non-null and
    // within `isize::MAX`, unchanged for the call.
    Ok(unsafe { std::slice::from_raw_parts(lent.data.cast_const(), lent.len) })
}

/// The spec of output `value`, as the library asks the host for it: a frame's or an image's
/// kind and sizes, whose buffer and stride the host decides; a JPEG image's bytes; a scalar;
/// or a table's JSON, kept in `texts`, which must outlive the call to `output`.
pub(crate) fn ask(value: &Value, texts: &mut Vec<String>) -> Result<Lent, String> {
    let lent = lend(value, texts)?;
    Ok(match lent.kind {
        Kind::SCALAR | Kind::TABLE => lent,
        Kind::JPEG => Lent {
            data: std::ptr::null_mut(),
            ..lent
        },
        _ => Lent {
            stride: 0,
            data: std::ptr::null_mut(),
            len: 0,
            ..lent
        },
    })
}

/// Writes `value` into `made`, the output the host made when asked for `asked`, through a
/// view checked against its layout, which can't write past it.
///
/// # Safety
///
/// `made`'s `len` bytes at `data` must be writable, and no one else's, while it is filled:
/// as the host makes each output's buffer for the call that asks for it, once.
#[allow(unsafe_code)]
pub(crate) unsafe fn fill(made: &Lent, asked: &Lent, value: &Value) -> Result<(), String> {
    let sizes = |v: &Lent| (v.kind, v.channels, v.width, v.height, v.bayer, v.bits);
    if sizes(made) != sizes(asked) || (asked.kind == Kind::JPEG && made.len != asked.len) {
        return Err("the host made it other than asked".into());
    }
    // SAFETY: as the caller promises, for each.
    unsafe {
        match value {
            Value::Raw(mosaic) => match mosaic.sites() {
                Sites::U8(sites) => write(made, sites),
                Sites::U16(sites) => write(made, sites),
            },
            Value::Image(AnyImage::U8(image)) => write(made, image),
            Value::Image(AnyImage::U16(image)) => write(made, image),
            Value::Image(AnyImage::F32(image)) => write(made, image),
            Value::Mask(mask) => write(made, mask.image()),
            Value::Encoded(encoded) => {
                let bytes = encoded.bytes();
                if !bytes.is_empty() {
                    if made.data.is_null() {
                        return Err("its bytes aren't where it says".into());
                    }
                    // SAFETY: as the caller promises: `len` writable bytes at `data`, as
                    // many as asked for, checked non-null.
                    let out = std::slice::from_raw_parts_mut(made.data, made.len);
                    out.copy_from_slice(bytes);
                }
                Ok(())
            }
            // A scalar or a table: the host took it, as it was asked.
            _ => Ok(()),
        }
    }
}

/// Writes `image`'s rows into `made`'s.
///
/// # Safety
///
/// As for [`fill`].
#[allow(unsafe_code)]
unsafe fn write<T: Sample>(made: &Lent, image: &Image<T>) -> Result<(), String> {
    let (n, stride) = layout_of(made, size_of::<T>())?;
    // SAFETY: as the caller promises, `len` writable bytes at `data`, no one else's; and
    // `layout_of` found `data` non-null and aligned for `T`, and `n` samples within them.
    let samples = unsafe { std::slice::from_raw_parts_mut(made.data.cast::<T>(), n) };
    for (y, row) in image.rows().enumerate() {
        let start = y * stride;
        // Within the view: `layout_of` found every row within its bytes.
        samples[start..start + row.len()].copy_from_slice(row);
    }
    Ok(())
}
