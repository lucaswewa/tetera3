//! The ISP's colour and denoising on a CUDA device (P3.07, ADR-0046): a white balance, a
//! colour matrix, the temporal mean and the bilateral filter, on rasters of bytes or words on
//! pitched rows. Ported from Tetera's `isp.cu` and `isp.rs`, their colour, and `denoise.cu`
//! and `denoise.rs`.
//!
//! Each is the twin of `tetera-imaging`'s function of the same name in its `colour` or
//! `denoise` module, and does the same integer arithmetic, so the two agree bit for bit. The
//! ISP's twin tests hold them to it (`tetera-nodes-isp`, which depends on both crates), and
//! [`IspKernels::broken`] builds each with a fault of its own, for those tests to see caught.
//!
//! [`IspKernels`], from [`CudaBackend::isp`], runs them on a device. Each takes a frame, a
//! value on the device, and what it applies, prepared on the host and copied there once: a
//! white balance's gains, a colour matrix, the bilateral filter's tables, or the temporal
//! mean's window, [`DeviceTemporal`]. Each gives a new buffer of the frame's size and
//! channels, its rows packed, its work queued on the device's default stream.

use crate::cuda::hardware;
use crate::kernels::KernelSource;
use crate::kernels::stock::{Rows, Word};
use crate::{CudaBackend, CudaBuffer};
use cudarc::driver::{DriverError, LaunchConfig, PushKernelArg};
use std::fmt;
use tetera_core::frame::Channel;
use tetera_core::{Error, Result};
use tetera_node_api::{DeviceValue, RasterKind, Sample};

/// The kernels, as they are.
static SOUND: KernelSource = KernelSource::new("isp", include_str!("isp.cu"));

/// The kernels, each with the fault its source marks `TETERA_BROKEN`.
static BROKEN: KernelSource = KernelSource {
    name: "isp-broken",
    source: include_str!("isp.cu"),
    headers: &[],
    options: &["-DTETERA_BROKEN"],
};

/// Threads in a block: 32 across, 8 down, as the stock kernels have them.
const BLOCK: (u32, u32) = (32, 8);

/// The bilateral filter's largest radius, as `tetera-imaging`'s `denoise` has it.
pub const MAX_RADIUS: u32 = 7;

/// The bilateral filter's range table's entries: one for each difference of 16-bit samples.
pub const RANGE_ENTRIES: usize = 65_536;

/// The most frames the temporal mean's window holds: their sum fits 32 bits.
pub const MAX_WINDOW: u32 = 64;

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

/// A frame on the device, as a kernel reads it: its rows, checked against its buffer.
fn rows<'a, T: Word>(value: &'a DeviceValue, what: &str) -> Result<Rows<'a, T>> {
    Rows::of(value).map_err(|e| e.context(what))
}

/// The `n` samples of `value`, a small table on the device, checked to hold them: a white
/// balance's gains, or a colour matrix's entries.
fn table<'a, T: Sample>(value: &'a DeviceValue, n: usize, what: &str) -> Result<&'a CudaBuffer<T>> {
    let buffer = CudaBuffer::<T>::of(value).map_err(|e| e.context(what))?;
    if buffer.len() < n {
        return Err(Error::invalid_argument(format!(
            "{what} holds {} values, not {n}",
            buffer.len()
        )));
    }
    Ok(buffer)
}

/// The ISP's kernels on a CUDA device: from [`CudaBackend::isp`], or [`IspKernels::broken`].
/// Each queues its work on the device's default stream and returns without waiting: a
/// download, or [`CudaBackend::synchronize`], waits.
#[derive(Clone, Copy)]
pub struct IspKernels<'a> {
    gpu: &'a CudaBackend,
    build: &'static KernelSource,
}

impl fmt::Debug for IspKernels<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IspKernels")
            .field("gpu", &self.gpu.name())
            .field("broken", &std::ptr::eq(self.build, &BROKEN))
            .finish()
    }
}

impl CudaBackend {
    /// The ISP's colour and denoising kernels, on this device.
    pub fn isp(&self) -> IspKernels<'_> {
        IspKernels {
            gpu: self,
            build: &SOUND,
        }
    }
}

impl<'a> IspKernels<'a> {
    /// The kernels on `gpu`, each built with a fault of its own: the white balance colouring
    /// every row of a mosaic as its first, the colour matrix's and the temporal mean's
    /// results cut and not rounded, and the bilateral filter repeating the image's edge
    /// where it should mirror it. For the twin tests alone, to see each fault caught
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

    /// `frame` white-balanced: each sample times its colour's gain of `gains`, three words in
    /// 1/4096ths, red's, green's and blue's, rounded halves up and clamped to `max`, as
    /// `tetera-imaging`'s `colour::balance_into` takes it. The frame is a raw mosaic, its
    /// sites coloured by its pattern, or an RGB image, of `T`s on this device. A `max` past
    /// the largest a `T` holds is held there. The result has the frame's size and channels,
    /// its rows packed.
    #[allow(unsafe_code)]
    pub fn balance<T: Word>(
        &self,
        frame: &DeviceValue,
        gains: &DeviceValue,
        max: u32,
    ) -> Result<CudaBuffer<T>> {
        let (rgb, (red_x, red_y)) = match frame.raster().kind {
            RasterKind::Raw { pattern, .. } => {
                let tile = [(0u32, 0u32), (1, 0), (0, 1), (1, 1)];
                let red = tile
                    .into_iter()
                    .find(|&(x, y)| pattern.channel_at(x, y) == Channel::Red);
                (0u32, red.unwrap_or((0, 0)))
            }
            RasterKind::Image { channels, .. } if channels.count() == 3 => (1, (0, 0)),
            _ => {
                return Err(Error::invalid_argument(format!(
                    "a white balance takes a raw mosaic or an RGB image, not {}",
                    frame.raster().port_type()
                )));
            }
        };
        let rows = rows::<T>(frame, "the frame")?;
        let gains = table::<u16>(gains, 3, "the white balance's gains")?;
        let (samples, height) = (rows.width() * rows.channels(), rows.height());
        let config = grid(samples, height)?;
        let mut out = self.gpu.zeros::<T>(samples as usize * height as usize)?;
        let name = format!("balance_{}", T::SUFFIX);
        let function = self.gpu.function(self.build, &name)?;
        let stride = rows.stride();
        let max = max.min((1u32 << T::BITS) - 1);
        let input = CudaBuffer::<T>::of(frame)?;
        let mut launch = self.gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(input.slice()))
            .arg(&stride)
            .arg(gains.slice())
            .arg(&samples)
            .arg(&height)
            .arg(&max)
            .arg(&rgb)
            .arg(&red_x)
            .arg(&red_y);
        // SAFETY: the kernel's parameters are (T*, const T*, u32, const unsigned short*, u32,
        // u32, u32, u32, u32, u32), and the arguments match them in order and type. A thread
        // writes sample s of row y of the packed result, which `out` holds, only for
        // s < samples and y < height, and reads the same sample of the frame at its stride:
        // inside the rows `Rows` checked its buffer holds. It reads gains[0..3], which the
        // table was checked to hold. `max` is at most the largest a T holds.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok(out)
    }

    /// `frame`, an RGB image of `T`s on this device, each pixel through `matrix`, nine
    /// floats on this device, row by row, each an entry in 1/16384ths, an integer within
    /// ±2²⁰, which a float holds exactly: rounded halves up and clamped to `0..=max`, as
    /// `tetera-imaging`'s `colour::colour_matrix_into` takes it. The result has the frame's
    /// size, its rows packed.
    #[allow(unsafe_code)]
    pub fn colour_matrix<T: Word>(
        &self,
        frame: &DeviceValue,
        matrix: &DeviceValue,
        max: u32,
    ) -> Result<CudaBuffer<T>> {
        let rows = rows::<T>(frame, "the frame")?;
        if rows.channels() != 3 {
            return Err(Error::invalid_argument(format!(
                "a colour matrix takes RGB, not {} channels",
                rows.channels()
            )));
        }
        let matrix = table::<f32>(matrix, 9, "the colour matrix")?;
        let (width, height) = (rows.width(), rows.height());
        let config = grid(width, height)?;
        let mut out = self.gpu.zeros::<T>(3 * width as usize * height as usize)?;
        let name = format!("colour_matrix_{}", T::SUFFIX);
        let function = self.gpu.function(self.build, &name)?;
        let stride = rows.stride();
        let max = max.min((1u32 << T::BITS) - 1);
        let input = CudaBuffer::<T>::of(frame)?;
        let mut launch = self.gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(input.slice()))
            .arg(&stride)
            .arg(matrix.slice())
            .arg(&width)
            .arg(&height)
            .arg(&max);
        // SAFETY: the kernel's parameters are (T*, const T*, u32, const float*, u32, u32,
        // u32), and the arguments match them in order and type. A thread writes pixel x of
        // row y of the packed result, three samples, which `out` holds, only for x < width
        // and y < height, and reads the same pixel of the frame at its stride: inside the
        // rows `Rows` checked its buffer holds, three channels. It reads m[0..9], which the
        // table was checked to hold. `max` is at most the largest a T holds.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok(out)
    }

    /// The bilateral filter's tables, copied to this device: `spatial`, `(2 × radius + 1)²`
    /// weights row by row, and `range`, [`RANGE_ENTRIES`], one for each difference, as
    /// `tetera-imaging`'s `denoise::Bilateral` makes them. The centre's spatial weight and
    /// the range weight of no difference must be above 0, so that no pixel's weights sum to
    /// none.
    pub fn upload_bilateral(
        &self,
        radius: u32,
        spatial: &[u16],
        range: &[u16],
    ) -> Result<BilateralTables> {
        let side = (2 * radius + 1) as usize;
        if radius > MAX_RADIUS || spatial.len() != side * side || range.len() != RANGE_ENTRIES {
            return Err(Error::invalid_argument(format!(
                "a bilateral filter of radius {radius}, at most {MAX_RADIUS}, takes {} spatial \
                 weights and {RANGE_ENTRIES} range weights, not {} and {}",
                side * side,
                spatial.len(),
                range.len()
            )));
        }
        if spatial[side * side / 2] == 0 || range[0] == 0 {
            return Err(Error::invalid_argument(
                "a bilateral filter's centre must weigh more than nothing",
            ));
        }
        Ok(BilateralTables {
            device: self.gpu.name().to_owned(),
            radius,
            spatial: self.gpu.upload(spatial)?,
            range: self.gpu.upload(range)?,
        })
    }

    /// `frame`, grey or RGB of `T`s on this device, through the bilateral filter of
    /// `tables`, as `tetera-imaging`'s `denoise::bilateral_into` takes it: its edges
    /// mirrored, so it must be larger than the filter's radius each way. The result has the
    /// frame's size and channels, its rows packed.
    #[allow(unsafe_code)]
    pub fn bilateral<T: Word>(
        &self,
        frame: &DeviceValue,
        tables: &BilateralTables,
    ) -> Result<CudaBuffer<T>> {
        if tables.device != self.gpu.name() {
            return Err(Error::invalid_argument(format!(
                "the bilateral filter's tables are on {}, not {}",
                tables.device,
                self.gpu.name()
            )));
        }
        let rows = rows::<T>(frame, "the frame")?;
        let (width, height, channels) = (rows.width(), rows.height(), rows.channels());
        if !matches!(channels, 1 | 3) {
            return Err(Error::invalid_argument(format!(
                "the bilateral filter takes grey or RGB, not {channels} channels"
            )));
        }
        if width <= tables.radius || height <= tables.radius {
            return Err(Error::invalid_argument(format!(
                "a bilateral filter of radius {} needs an image larger than that, not \
                 {width} × {height}",
                tables.radius
            )));
        }
        if i32::try_from(width).is_err() || i32::try_from(height).is_err() {
            return Err(Error::invalid_argument(format!(
                "a {width} × {height} image is too large for one launch"
            )));
        }
        let config = grid(width, height)?;
        let samples = width as usize * channels as usize;
        let mut out = self.gpu.zeros::<T>(samples * height as usize)?;
        let name = format!("bilateral_{}", T::SUFFIX);
        let function = self.gpu.function(self.build, &name)?;
        let stride = rows.stride();
        let input = CudaBuffer::<T>::of(frame)?;
        let mut launch = self.gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(input.slice()))
            .arg(&stride)
            .arg(&width)
            .arg(&height)
            .arg(&channels)
            .arg(&tables.radius)
            .arg(tables.spatial.slice())
            .arg(tables.range.slice());
        // SAFETY: the kernel's parameters are (T*, const T*, u32, u32, u32, u32, u32, const
        // unsigned short*, const unsigned short*), and the arguments match them in order and
        // type. A thread writes pixel x of row y of the packed result, `channels` samples,
        // which `out` holds, only for x < width and y < height. It reads neighbours mirrored
        // into 0..width and 0..height, which holds as both are larger than the radius
        // (checked), so inside the rows `Rows` checked the frame's buffer holds. It reads
        // spatial[0..(2r + 1)²] and range[d] for d at most 65,535, inside the tables, checked
        // as they were copied; and the weights it sums are at least the centre's, checked
        // above 0, so its division is defined.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok(out)
    }
}

/// The bilateral filter's tables on a device, checked as they were copied there.
pub struct BilateralTables {
    device: String,
    radius: u32,
    spatial: CudaBuffer<u16>,
    range: CudaBuffer<u16>,
}

impl BilateralTables {
    /// The filter's radius.
    pub fn radius(&self) -> u32 {
        self.radius
    }
}

impl fmt::Debug for BilateralTables {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BilateralTables")
            .field("device", &self.device)
            .field("radius", &self.radius)
            .finish_non_exhaustive()
    }
}

/// The temporal mean's window on a device, as `tetera-imaging`'s `denoise::TemporalMean`
/// keeps it on the host: the last frames, a ring of packed copies, and each sample's sum
/// over them. Its frames are of one size and channels, which [`DeviceTemporal::new`] says.
pub struct DeviceTemporal<T> {
    device: String,
    window: u32,
    shape: (u32, u32, u32),
    sums: CudaBuffer<u32>,
    ring: Vec<CudaBuffer<T>>,
    oldest: usize,
}

impl<T: Word> DeviceTemporal<T> {
    /// An empty window on `gpu` of up to `window` frames, 1 to [`MAX_WINDOW`], each
    /// `width × height` of `channels`.
    pub fn new(
        gpu: &CudaBackend,
        window: u32,
        (width, height, channels): (u32, u32, u32),
    ) -> Result<Self> {
        if !(1..=MAX_WINDOW).contains(&window) {
            return Err(Error::invalid_argument(format!(
                "a temporal mean's window holds 1 to {MAX_WINDOW} frames, not {window}"
            )));
        }
        let samples = width as usize * height as usize * channels as usize;
        Ok(Self {
            device: gpu.name().to_owned(),
            window,
            shape: (width, height, channels),
            sums: gpu.zeros(samples.max(1))?,
            ring: Vec::new(),
            oldest: 0,
        })
    }

    /// The most frames it holds.
    pub fn window(&self) -> u32 {
        self.window
    }

    /// The frames it holds now.
    pub fn len(&self) -> usize {
        self.ring.len()
    }

    /// Whether it holds none.
    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }

    /// Its frames' size and channels.
    pub fn shape(&self) -> (u32, u32, u32) {
        self.shape
    }

    /// The device it is on.
    pub fn device(&self) -> &str {
        &self.device
    }

    /// `frame` into the window by `kernels`, the oldest frame out if it was full, and the
    /// window's mean, rounded halves up: a new buffer of the frame's size and channels, its
    /// rows packed. A frame of another size or channels than the window's is refused: a
    /// caller starts a window of its own for it.
    #[allow(unsafe_code)]
    pub fn push(&mut self, kernels: IspKernels<'_>, frame: &DeviceValue) -> Result<CudaBuffer<T>> {
        let gpu = kernels.gpu;
        if gpu.name() != self.device {
            return Err(Error::invalid_argument(format!(
                "a temporal mean's window on {} given a frame on {}",
                self.device,
                gpu.name()
            )));
        }
        let rows = rows::<T>(frame, "the frame")?;
        let shape = (rows.width(), rows.height(), rows.channels());
        if shape != self.shape {
            return Err(Error::invalid_argument(format!(
                "a temporal mean's window of {} × {} of {} channels given a frame of {} × {} of {}",
                self.shape.0, self.shape.1, self.shape.2, shape.0, shape.1, shape.2
            )));
        }
        let (samples, height) = (shape.0 * shape.2, shape.1);
        let packed = samples as usize * height as usize;
        let full = self.ring.len() == self.window as usize;
        let index = match full {
            true => {
                let i = self.oldest;
                self.oldest = (self.oldest + 1) % self.window as usize;
                i
            }
            false => {
                self.ring.push(gpu.zeros(packed)?);
                self.ring.len() - 1
            }
        };
        let n = self.ring.len() as u32;
        let config = grid(samples, height)?;
        let mut out = gpu.zeros::<T>(packed)?;
        let name = format!("temporal_{}", T::SUFFIX);
        let function = gpu.function(kernels.build, &name)?;
        let (stride, full) = (rows.stride(), u32::from(full));
        let input = CudaBuffer::<T>::of(frame)?;
        let slot = &mut self.ring[index];
        let mut launch = gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(self.sums.slice_mut()))
            .arg(slot.slice_mut())
            .arg(input.slice())
            .arg(&stride)
            .arg(&samples)
            .arg(&height)
            .arg(&full)
            .arg(&n);
        // SAFETY: the kernel's parameters are (T*, unsigned int*, T*, const T*, u32, u32, u32,
        // u32, u32), and the arguments match them in order and type. A thread reads and writes
        // sample s of row y of the packed sums, slot and result, each made to hold
        // samples × height, only for s < samples and y < height, and reads the same sample of
        // the frame at its stride: inside the rows `Rows` checked its buffer holds, as the
        // frame was checked to be the window's shape. n is at least 1, so the division is
        // defined; and a sum of at most 64 samples of 16 bits fits 32 bits.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok(out)
    }
}

impl<T> fmt::Debug for DeviceTemporal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceTemporal")
            .field("device", &self.device)
            .field("window", &self.window)
            .field("shape", &self.shape)
            .field("frames", &self.ring.len())
            .finish_non_exhaustive()
    }
}
