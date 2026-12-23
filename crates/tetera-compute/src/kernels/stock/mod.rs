//! The stock nodes' kernels (P1.14, ADR-0017): binning and the superpixel, demosaicing,
//! resizing and the display transform, of rasters of bytes or words on pitched rows. Ported
//! from Tetera's `bayer.cu`, `demosaic.cu`, `display.cu` and `resize.cu`.
//!
//! Each is the twin of `tetera-imaging`'s algorithm of the same name, and does the same
//! integer arithmetic, so the two agree bit for bit. The stock nodes' twin tests hold them to
//! it (`tetera-nodes-stock`, which depends on both crates), and [`Stock::broken`] builds each
//! with a fault of its own, for those tests to see caught.
//!
//! - [`Stock`], from [`CudaBackend::stock`], runs them on a device. Each takes a raster's
//!   [`Rows`] there and gives a new buffer, its rows packed, its work queued on the device's
//!   default stream.
//! - [`DisplayTables`] and [`ResizeTables`] are what the display transform and a resize look
//!   up: tables made on the host, by `tetera-imaging`, and uploaded once.

use crate::cuda::hardware;
use crate::kernels::{Header, KernelSource};
use crate::{CudaBackend, CudaBuffer};
use cudarc::driver::{DeviceRepr, DriverError, LaunchConfig, PushKernelArg, ValidAsZeroBits};
use std::fmt;
use tetera_core::frame::BayerPattern;
use tetera_core::{Error, Result};
use tetera_node_api::{DeviceValue, Sample};

/// The header every module includes.
const HEADERS: &[Header] = &[Header {
    name: "stock.cuh",
    source: include_str!("stock.cuh"),
}];

/// NVRTC's options for the build broken on purpose: each kernel's `TETERA_BROKEN` fault.
const FAULTS: &[&str] = &["-DTETERA_BROKEN"];

/// A module of the stock kernels, as they are, or broken on purpose.
const fn module(
    name: &'static str,
    source: &'static str,
    options: &'static [&'static str],
) -> KernelSource {
    KernelSource {
        name,
        source,
        headers: HEADERS,
        options,
    }
}

/// A build of the stock kernels: their four modules.
#[derive(Debug)]
struct Build {
    bayer: KernelSource,
    demosaic: KernelSource,
    display: KernelSource,
    resize: KernelSource,
}

/// The stock kernels, as they are.
static SOUND: Build = Build {
    bayer: module("stock-bayer", include_str!("bayer.cu"), &[]),
    demosaic: module("stock-demosaic", include_str!("demosaic.cu"), &[]),
    display: module("stock-display", include_str!("display.cu"), &[]),
    resize: module("stock-resize", include_str!("resize.cu"), &[]),
};

/// The stock kernels, each with the fault its source marks `TETERA_BROKEN`.
static BROKEN: Build = Build {
    bayer: module("stock-bayer-broken", include_str!("bayer.cu"), FAULTS),
    demosaic: module("stock-demosaic-broken", include_str!("demosaic.cu"), FAULTS),
    display: module("stock-display-broken", include_str!("display.cu"), FAULTS),
    resize: module("stock-resize-broken", include_str!("resize.cu"), FAULTS),
};

mod sealed {
    pub trait Sealed {}
    impl Sealed for u8 {}
    impl Sealed for u16 {}
}

/// What the stock kernels read and write: bytes, or 16-bit words.
pub trait Word: Sample + DeviceRepr + ValidAsZeroBits + sealed::Sealed {
    /// The suffix of its kernels' names: `u8` or `u16`.
    const SUFFIX: &'static str;
    /// Its bits.
    const BITS: u8;
}

impl Word for u8 {
    const SUFFIX: &'static str = "u8";
    const BITS: u8 = 8;
}

impl Word for u16 {
    const SUFFIX: &'static str = "u16";
    const BITS: u8 = 16;
}

/// A raster's rows on a CUDA device, to read: `width × height` pixels of `channels`
/// interleaved samples, each row `stride` samples after the one above, as a
/// [`DeviceValue`] holds them. It is made checked, so that a kernel reads only what its
/// buffer holds.
#[derive(Debug, Clone, Copy)]
pub struct Rows<'a, T> {
    buffer: &'a CudaBuffer<T>,
    width: u32,
    height: u32,
    channels: u32,
    stride: u32,
}

impl<'a, T: Word> Rows<'a, T> {
    /// `buffer` read as `width × height` pixels of `channels` samples, their rows `stride`
    /// samples apart, checked: a pixel at least, 1 to 4 channels, a stride that holds a row
    /// and is below 2^32, and a buffer that holds every row, the last one's padding
    /// optional.
    pub fn new(
        buffer: &'a CudaBuffer<T>,
        width: u32,
        height: u32,
        channels: u32,
        stride: usize,
    ) -> Result<Self> {
        if width == 0 || height == 0 {
            return Err(Error::invalid_argument(format!(
                "a raster needs pixels, not {width} × {height}"
            )));
        }
        if !(1..=4).contains(&channels) {
            return Err(Error::invalid_argument(format!(
                "a raster has 1 to 4 channels, not {channels}"
            )));
        }
        let row = u64::from(width) * u64::from(channels);
        if (stride as u64) < row {
            return Err(Error::invalid_argument(format!(
                "a stride of {stride} samples is shorter than a row of {row}"
            )));
        }
        let stride = u32::try_from(stride).map_err(|_| {
            Error::invalid_argument(format!("a stride of {stride} samples is past 2^32"))
        })?;
        let needed = u64::from(stride) * u64::from(height - 1) + row;
        if (buffer.len() as u64) < needed {
            return Err(Error::invalid_argument(format!(
                "a buffer of {} samples can't hold {width} × {height} pixels of {channels}, \
                 their rows {stride} samples apart",
                buffer.len()
            )));
        }
        Ok(Self {
            buffer,
            width,
            height,
            channels,
            stride,
        })
    }

    /// The rows of `value`, a raster of `T`s on a CUDA device.
    pub fn of(value: &'a DeviceValue) -> Result<Self> {
        let raster = value.raster();
        let channels = raster.channels().count() as u32;
        let stride = value.pitch() / size_of::<T>();
        Self::new(
            CudaBuffer::of(value)?,
            raster.width,
            raster.height,
            channels,
            stride,
        )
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
    pub fn channels(&self) -> u32 {
        self.channels
    }

    /// Samples from one row's start to the next's.
    pub fn stride(&self) -> u32 {
        self.stride
    }

    /// Checks it is a mosaic's sites, one channel, for `what`.
    fn one_channel(&self, what: &str) -> Result<()> {
        if self.channels != 1 {
            return Err(Error::invalid_argument(format!(
                "{what} takes a mosaic's sites, one channel, not {}",
                self.channels
            )));
        }
        Ok(())
    }
}

/// How [`Stock::demosaic`] demosaics, as `tetera-imaging`'s `Demosaic` names its methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Method {
    /// Bilinear: each missing colour the mean of its nearest sites of that colour, in
    /// quarters.
    Bilinear,
    /// Malvar, He and Cutler's: bilinear, corrected by the second difference of the site's
    /// own colour, in sixteenths.
    MalvarHeCutler,
}

impl Method {
    /// The smallest mosaic it takes, across and down: one more than its filters' reach.
    pub fn min_size(self) -> u32 {
        match self {
            Self::Bilinear => 2,
            Self::MalvarHeCutler => 3,
        }
    }

    /// Its kernels' names, before the sites' type.
    fn kernel(self) -> &'static str {
        match self {
            Self::Bilinear => "demosaic_bilinear",
            Self::MalvarHeCutler => "demosaic_mhc",
        }
    }
}

/// Where `pattern`'s first site falls in an RGGB tile, as the kernels take a pattern.
fn offset(pattern: BayerPattern) -> (i32, i32) {
    match pattern {
        BayerPattern::Rggb => (0, 0),
        BayerPattern::Grbg => (1, 0),
        BayerPattern::Gbrg => (0, 1),
        BayerPattern::Bggr => (1, 1),
    }
}

/// Threads in a block of the stock kernels: 32 across, 8 down.
const BLOCK: (u32, u32) = (32, 8);

/// A launch of a thread for each of `width × height` elements, in blocks of [`BLOCK`].
fn grid(width: u32, height: u32) -> Result<LaunchConfig> {
    let rows = height.div_ceil(BLOCK.1);
    if rows > 65_535 {
        return Err(Error::invalid_argument(format!(
            "{height} rows are more than one launch takes"
        )));
    }
    Ok(LaunchConfig {
        grid_dim: (width.div_ceil(BLOCK.0), rows, 1),
        block_dim: (BLOCK.0, BLOCK.1, 1),
        shared_mem_bytes: 0,
    })
}

/// A launch's result, its failure said as the kernel `name`'s.
fn launched(name: &str, result: std::result::Result<(), DriverError>) -> Result<()> {
    result.map_err(|e| hardware(&format!("the {name} kernel's launch"), e))
}

/// The stock kernels on a CUDA device: from [`CudaBackend::stock`], or [`Stock::broken`].
/// Each queues its work on the device's default stream and returns without waiting: a
/// download, or [`CudaBackend::synchronize`], waits.
#[derive(Clone, Copy)]
pub struct Stock<'a> {
    gpu: &'a CudaBackend,
    build: &'static Build,
}

impl fmt::Debug for Stock<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stock")
            .field("gpu", &self.gpu.name())
            .field("broken", &std::ptr::eq(self.build, &BROKEN))
            .finish()
    }
}

impl CudaBackend {
    /// The stock kernels, on this device.
    pub fn stock(&self) -> Stock<'_> {
        Stock {
            gpu: self,
            build: &SOUND,
        }
    }
}

impl<'a> Stock<'a> {
    /// The stock kernels on `gpu`, each built with a fault of its own: binning's mean and the
    /// superpixel's green rounded down, demosaicing's edges mirrored with the edge repeated,
    /// a resize's sums cut and not rounded, and every channel of the display transform
    /// looked up in the first one's table. For the twin tests alone, to see each fault caught
    /// (CLAUDE.md, "Tests"); never for a node.
    pub fn broken(gpu: &'a CudaBackend) -> Self {
        Self {
            gpu,
            build: &BROKEN,
        }
    }

    /// The device they run on.
    pub fn gpu(&self) -> &'a CudaBackend {
        self.gpu
    }

    /// `mosaic` binned by `factor`, 1 to 4, keeping its pattern, as `tetera-imaging`'s
    /// `bin_into` bins it: each site of the result sums, or averages rounding halves up, the
    /// `factor × factor` sites of its colour in the block of tiles it stands for. The result
    /// is `2 × (width / 2 / factor)` by `2 × (height / 2 / factor)` sites, packed, and comes
    /// with its size. A sum saturates at the sites' largest value: whether it fits their
    /// significant bits is `MosaicLayout::binned`'s to say.
    #[allow(unsafe_code)]
    pub fn bin<S: Word>(
        &self,
        mosaic: Rows<'_, S>,
        factor: u32,
        mean: bool,
    ) -> Result<(CudaBuffer<S>, (u32, u32))> {
        mosaic.one_channel("binning")?;
        if !(1..=4).contains(&factor) {
            return Err(Error::invalid_argument(format!(
                "binning takes a factor of 1 to 4, not {factor}"
            )));
        }
        let (w, h) = (
            2 * (mosaic.width / 2 / factor),
            2 * (mosaic.height / 2 / factor),
        );
        if w == 0 || h == 0 {
            return Err(Error::invalid_argument(format!(
                "a {} × {} mosaic has no block of {factor} × {factor} tiles to bin",
                mosaic.width, mosaic.height
            )));
        }
        let config = grid(w, h)?;
        let mut out = self.gpu.zeros::<S>(w as usize * h as usize)?;
        let name = format!("bin_{}", S::SUFFIX);
        let function = self.gpu.function(&self.build.bayer, &name)?;
        let mean = u32::from(mean);
        let mut launch = self.gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(mosaic.buffer.slice()))
            .arg(&mosaic.stride)
            .arg(&w)
            .arg(&h)
            .arg(&factor)
            .arg(&mean);
        // SAFETY: the kernel's parameters are (S*, const S*, u32, u32, u32, u32, u32), and the
        // arguments match them in order and type. A thread writes site (x, y) of the w × h
        // result, which `out` holds, only for x < w and y < h. It reads rows up to
        // 2 (h / 2 × factor − 1) + 1 = 2 (height / 2 / factor) × factor − 1, below `height`,
        // and columns likewise below `width`: inside the rows `Rows` checked its buffer holds.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok((out, (w, h)))
    }

    /// `mosaic` at half its size, an RGB pixel of words for each whole 2 × 2 tile, packed,
    /// as `tetera-imaging`'s `superpixel_into` makes it: the tile's red, the mean of its two
    /// greens rounding halves up, and its blue. It comes with its size, `width / 2` by
    /// `height / 2`.
    #[allow(unsafe_code)]
    pub fn superpixel<S: Word>(
        &self,
        mosaic: Rows<'_, S>,
        pattern: BayerPattern,
    ) -> Result<(CudaBuffer<u16>, (u32, u32))> {
        mosaic.one_channel("the superpixel")?;
        let (w, h) = (mosaic.width / 2, mosaic.height / 2);
        if w == 0 || h == 0 {
            return Err(Error::invalid_argument(format!(
                "a {} × {} mosaic has no whole tile",
                mosaic.width, mosaic.height
            )));
        }
        let config = grid(w, h)?;
        let mut out = self.gpu.zeros::<u16>(w as usize * h as usize * 3)?;
        let name = format!("superpixel_{}", S::SUFFIX);
        let function = self.gpu.function(&self.build.bayer, &name)?;
        let (ox, oy) = offset(pattern);
        let mut launch = self.gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(mosaic.buffer.slice()))
            .arg(&mosaic.stride)
            .arg(&w)
            .arg(&h)
            .arg(&ox)
            .arg(&oy);
        // SAFETY: the kernel's parameters are (unsigned short*, const S*, u32, u32, u32, int,
        // int), and the arguments match them in order and type. A thread writes pixel (x, y)
        // of the w × h result, three words that `out` holds, only for x < w and y < h. It
        // reads rows 2y and 2y + 1, below 2h ≤ `height`, and columns 2x and 2x + 1, below
        // 2w ≤ `width`: inside the rows `Rows` checked its buffer holds.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok((out, (w, h)))
    }

    /// `mosaic` demosaiced by `method` to interleaved RGB of words, its size, packed, in its
    /// own scale, as `tetera-imaging`'s `demosaic_into` makes it: each value an integer sum
    /// over the method's filters, the mosaic mirrored at its edges without repeating them,
    /// rounded halves up and clamped to its full scale, `2^significant_bits − 1`.
    #[allow(unsafe_code)]
    pub fn demosaic<S: Word>(
        &self,
        mosaic: Rows<'_, S>,
        pattern: BayerPattern,
        significant_bits: u8,
        method: Method,
    ) -> Result<CudaBuffer<u16>> {
        mosaic.one_channel("demosaicing")?;
        let (w, h) = (mosaic.width, mosaic.height);
        let min = method.min_size();
        if w < min || h < min {
            return Err(Error::invalid_argument(format!(
                "{method:?} needs a mosaic of at least {min} × {min}, not {w} × {h}"
            )));
        }
        if !(1..=S::BITS).contains(&significant_bits) {
            return Err(Error::invalid_argument(format!(
                "a mosaic of {}-bit sites has 1 to {} significant bits, not {significant_bits}",
                S::BITS,
                S::BITS
            )));
        }
        let (width, height) = (i32::try_from(w), i32::try_from(h));
        let (Ok(width), Ok(height)) = (width, height) else {
            return Err(Error::invalid_argument(format!(
                "a {w} × {h} mosaic is larger than demosaicing takes"
            )));
        };
        let config = grid(w, h)?;
        let mut out = self.gpu.zeros::<u16>(w as usize * h as usize * 3)?;
        let name = format!("{}_{}", method.kernel(), S::SUFFIX);
        let function = self.gpu.function(&self.build.demosaic, &name)?;
        let (ox, oy) = offset(pattern);
        let most = (1i32 << significant_bits) - 1;
        let mut launch = self.gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(mosaic.buffer.slice()))
            .arg(&mosaic.stride)
            .arg(&width)
            .arg(&height)
            .arg(&ox)
            .arg(&oy)
            .arg(&most);
        // SAFETY: the kernel's parameters are (unsigned short*, const S*, u32, int, int, int,
        // int, int), and the arguments match them in order and type. A thread writes pixel
        // (x, y), three words that `out` holds, only for x < w and y < h. It reads sites
        // within the method's reach, 1 or 2, mirrored into 0..w and 0..h, which a mosaic of
        // at least `min_size` each way, as checked, keeps inside: rows `Rows` checked its
        // buffer holds.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok(out)
    }

    /// `image` through `tables`, each sample looked up in its channel's table, to bytes, its
    /// size and channels, packed, as `tetera-imaging`'s `display_into` does it.
    #[allow(unsafe_code)]
    pub fn display<T: Word>(
        &self,
        image: Rows<'_, T>,
        tables: &DisplayTables,
    ) -> Result<CudaBuffer<u8>> {
        if tables.channels != image.channels {
            return Err(Error::invalid_argument(format!(
                "a display transform of {} channels can't take an image of {}",
                tables.channels, image.channels
            )));
        }
        let samples = image.width * image.channels;
        let config = grid(samples, image.height)?;
        let mut out = self
            .gpu
            .zeros::<u8>(samples as usize * image.height as usize)?;
        let name = format!("display_{}", T::SUFFIX);
        let function = self.gpu.function(&self.build.display, &name)?;
        let mut launch = self.gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(image.buffer.slice()))
            .arg(&image.stride)
            .arg(&samples)
            .arg(&image.height)
            .arg(&image.channels)
            .arg(tables.tables.slice());
        // SAFETY: the kernel's parameters are (unsigned char*, const T*, u32, u32, u32, u32,
        // const unsigned char*), and the arguments match them in order and type. A thread
        // writes sample s of row y, which `out` holds, only for s < samples, a row's, and
        // y < height; it reads the same sample of the image's rows, which `Rows` checked its
        // buffer holds, and entry v of table s % channels, below channels × 65,536, which
        // `DisplayTables` checked it holds, as v is a byte or a word.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok(out)
    }

    /// `image` resized by `tables`, keeping its channels, packed, as `tetera-imaging`'s
    /// `resize_into` resizes it: area averaging to shrink, bilinear to enlarge, each output
    /// sample rounded once.
    #[allow(unsafe_code)]
    pub fn resize<T: Word>(
        &self,
        image: Rows<'_, T>,
        tables: &ResizeTables,
    ) -> Result<CudaBuffer<T>> {
        let size = (image.width, image.height);
        if size != tables.input {
            return Err(Error::invalid_argument(format!(
                "a resize from {} × {} can't take a {} × {} image",
                tables.input.0, tables.input.1, size.0, size.1
            )));
        }
        let (w, h) = tables.output;
        let config = grid(w, h)?;
        let n = w as usize * h as usize * image.channels as usize;
        let mut out = self.gpu.zeros::<T>(n)?;
        let name = format!("resize_{}", T::SUFFIX);
        let function = self.gpu.function(&self.build.resize, &name)?;
        let mut launch = self.gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(image.buffer.slice()))
            .arg(&image.stride)
            .arg(&image.channels)
            .arg(&w)
            .arg(&h)
            .arg(tables.x_start.slice())
            .arg(tables.x_weights.slice())
            .arg(&tables.taps.0)
            .arg(tables.y_start.slice())
            .arg(tables.y_weights.slice())
            .arg(&tables.taps.1);
        // SAFETY: the kernel's parameters are (T*, const T*, u32, u32, u32, u32, const u32*,
        // const unsigned short*, u32, const u32*, const unsigned short*, u32), and the
        // arguments match them in order and type. A thread writes pixel (x, y), `channels`
        // samples that `out` holds, only for x < w and y < h. It reads entry x of the starts
        // across and x × taps to (x + 1) × taps − 1 of the weights, which `ResizeTables`
        // checked hold w and w × taps; and the same of those down. Each window, as it checked,
        // lies inside the input's columns and rows, which `Rows` checked its buffer holds.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok(out)
    }
}

/// A display transform's tables on a CUDA device, [`DisplayTables::SIZE`] bytes a channel,
/// one channel after another, as `tetera-imaging`'s `DisplayTransform::tables` gives them.
#[derive(Debug)]
pub struct DisplayTables {
    channels: u32,
    tables: CudaBuffer<u8>,
}

impl DisplayTables {
    /// Entries in each channel's table: one for every 16-bit value.
    pub const SIZE: usize = 1 << 16;

    /// `tables` for `channels` channels, copied to `gpu`, checked: 1 to 4 channels, each
    /// with a table of [`SIZE`](DisplayTables::SIZE) entries.
    pub fn upload(gpu: &CudaBackend, channels: u32, tables: &[u8]) -> Result<Self> {
        if !(1..=4).contains(&channels) || tables.len() != channels as usize * Self::SIZE {
            return Err(Error::invalid_argument(format!(
                "a display transform has a table of {} entries for each of 1 to 4 channels, \
                 not {} entries for {channels}",
                Self::SIZE,
                tables.len()
            )));
        }
        Ok(Self {
            channels,
            tables: gpu.upload(tables)?,
        })
    }

    /// The channels it transforms.
    pub fn channels(&self) -> u32 {
        self.channels
    }
}

/// One axis of a resize, as `tetera-imaging`'s `ResizeAxis` gives it: for each of its
/// `output` columns (or rows), the first of the `input` it reads, and `taps` weights in
/// 1/16384ths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Axis<'a> {
    /// Columns or rows read.
    pub input: u32,
    /// Columns or rows written.
    pub output: u32,
    /// Weights for each output: its window's length.
    pub taps: u32,
    /// Each output's first input.
    pub start: &'a [u32],
    /// Each output's `taps` weights, one output after another.
    pub weights: &'a [u16],
}

impl Axis<'_> {
    /// Checks every window it reads lies inside its input, and that it has a start and
    /// `taps` weights for each output: what the kernel takes on trust.
    fn check(&self, which: &str) -> Result<()> {
        let fault = |why: String| {
            Err(Error::invalid_argument(format!(
                "a resize's {which}: {why}"
            )))
        };
        if self.input == 0 || self.output == 0 {
            return fault(format!("{} to {} is no resize", self.input, self.output));
        }
        if !(1..=self.input).contains(&self.taps) {
            return fault(format!(
                "a window of {} for {} inputs",
                self.taps, self.input
            ));
        }
        let outputs = self.output as usize;
        if self.start.len() != outputs || self.weights.len() != outputs * self.taps as usize {
            return fault(format!(
                "{} starts and {} weights for {} outputs of {} taps",
                self.start.len(),
                self.weights.len(),
                self.output,
                self.taps
            ));
        }
        if let Some(j) = (self.start.iter()).position(|&s| s > self.input - self.taps) {
            return fault(format!(
                "output {j}'s window, from {}, runs past {} inputs",
                self.start[j], self.input
            ));
        }
        Ok(())
    }
}

/// A resize's tables on a CUDA device: an [`Axis`] across and one down.
#[derive(Debug)]
pub struct ResizeTables {
    input: (u32, u32),
    output: (u32, u32),
    taps: (u32, u32),
    x_start: CudaBuffer<u32>,
    x_weights: CudaBuffer<u16>,
    y_start: CudaBuffer<u32>,
    y_weights: CudaBuffer<u16>,
}

impl ResizeTables {
    /// The axes `across` and `down`, copied to `gpu`, checked: each window lies inside the
    /// input, and each output has its start and weights.
    pub fn upload(gpu: &CudaBackend, across: Axis<'_>, down: Axis<'_>) -> Result<Self> {
        across.check("axis across")?;
        down.check("axis down")?;
        Ok(Self {
            input: (across.input, down.input),
            output: (across.output, down.output),
            taps: (across.taps, down.taps),
            x_start: gpu.upload(across.start)?,
            x_weights: gpu.upload(across.weights)?,
            y_start: gpu.upload(down.start)?,
            y_weights: gpu.upload(down.weights)?,
        })
    }

    /// The size it reads.
    pub fn input(&self) -> (u32, u32) {
        self.input
    }

    /// The size it writes.
    pub fn output(&self) -> (u32, u32) {
        self.output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cuda_or_skip;

    #[test]
    fn a_pattern_is_its_first_sites_place_in_an_rggb_tile() {
        use tetera_core::frame::Channel;
        for pattern in [
            BayerPattern::Rggb,
            BayerPattern::Grbg,
            BayerPattern::Gbrg,
            BayerPattern::Bggr,
        ] {
            let (ox, oy) = offset(pattern);
            for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1), (5, 2)] {
                // The kernels' channel: ((y + oy) & 1) × 2 + ((x + ox) & 1).
                let kernel = ((y + oy) & 1) * 2 + ((x + ox) & 1);
                let channel = match pattern.channel_at(x as u32, y as u32) {
                    Channel::Red => 0,
                    Channel::GreenOnRed => 1,
                    Channel::GreenOnBlue => 2,
                    Channel::Blue => 3,
                };
                assert_eq!(kernel, channel, "{pattern:?} at ({x}, {y})");
            }
        }
    }

    #[test]
    fn a_launch_covers_its_elements_in_blocks() {
        let config = grid(1600, 1200).unwrap();
        assert_eq!(config.grid_dim, (50, 150, 1));
        assert_eq!(config.block_dim, (32, 8, 1));
        assert_eq!(grid(33, 9).unwrap().grid_dim, (2, 2, 1));
        assert!(grid(16, 65_535 * 8 + 1).is_err(), "past the grid's rows");
    }

    #[test]
    fn an_axis_whose_windows_leave_its_input_is_refused() {
        let start = [0u32, 2];
        let weights = [8_192u16, 8_192, 8_192, 8_192];
        let axis = Axis {
            input: 4,
            output: 2,
            taps: 2,
            start: &start,
            weights: &weights,
        };
        axis.check("axis").unwrap();
        let past = Axis {
            start: &[0, 3],
            ..axis
        };
        let e = past.check("axis across").unwrap_err();
        assert!(
            e.to_string()
                .contains("output 1's window, from 3, runs past 4"),
            "{e}"
        );
        let short = Axis {
            weights: &weights[..3],
            ..axis
        };
        assert!(short.check("axis").is_err(), "a weight short");
        let wide = Axis { taps: 5, ..axis };
        assert!(wide.check("axis").is_err(), "a window wider than the input");
    }

    #[test]
    fn rows_are_checked_against_their_buffer() {
        let gpu = cuda_or_skip!();
        let buffer = gpu.zeros::<u16>(10 * 3 + 8).unwrap();
        // 8 × 4 pixels, their rows 10 apart, the last row's padding left out: 38 samples.
        let rows = Rows::new(&buffer, 8, 4, 1, 10).unwrap();
        assert_eq!((rows.width(), rows.height(), rows.stride()), (8, 4, 10));
        let e = Rows::new(&buffer, 8, 5, 1, 10).unwrap_err();
        assert!(e.to_string().contains("can't hold 8 × 5"), "{e}");
        assert!(
            Rows::new(&buffer, 8, 4, 1, 7).is_err(),
            "a stride short of a row"
        );
        assert!(Rows::new(&buffer, 8, 4, 5, 40).is_err(), "five channels");
        assert!(Rows::new(&buffer, 0, 4, 1, 10).is_err(), "no pixels");
    }

    #[test]
    fn the_kernels_compile_as_they_are_and_broken() {
        let gpu = cuda_or_skip!();
        for build in [&SOUND, &BROKEN] {
            for (module, kernels) in [
                (
                    &build.bayer,
                    &["bin_u8", "bin_u16", "superpixel_u8", "superpixel_u16"][..],
                ),
                (
                    &build.demosaic,
                    &[
                        "demosaic_bilinear_u8",
                        "demosaic_bilinear_u16",
                        "demosaic_mhc_u8",
                        "demosaic_mhc_u16",
                    ][..],
                ),
                (&build.display, &["display_u8", "display_u16"][..]),
                (&build.resize, &["resize_u8", "resize_u16"][..]),
            ] {
                for name in kernels {
                    gpu.function(module, name).unwrap();
                }
            }
        }
    }

    #[test]
    fn binning_averages_each_colour_on_the_device() {
        let gpu = cuda_or_skip!();
        // A 4 × 4 mosaic whose sites are numbered row by row, binned by 2: each site of the
        // 2 × 2 result is the mean of the four of its colour.
        let sites: Vec<u16> = (0..16).collect();
        let buffer = gpu.upload(&sites).unwrap();
        let rows = Rows::new(&buffer, 4, 4, 1, 4).unwrap();
        let (out, size) = gpu.stock().bin(rows, 2, true).unwrap();
        assert_eq!(size, (2, 2));
        // Red: sites 0, 2, 8, 10, a mean of 5; and the others likewise, halves rounded up.
        assert_eq!(gpu.download(&out).unwrap(), [5, 6, 9, 10]);
        let (sum, _) = gpu.stock().bin(rows, 2, false).unwrap();
        assert_eq!(gpu.download(&sum).unwrap(), [20, 24, 36, 40]);
        assert!(
            gpu.stock().bin(rows, 3, true).is_err(),
            "no block of 3 × 3 tiles"
        );
    }
}
