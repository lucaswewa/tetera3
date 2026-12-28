//! The corrections' kernels (P3.06, ADR-0045): a master dark subtracted, and a master flat's
//! gains applied, on rasters of bytes or words on pitched rows. Ported from Tetera's
//! `isp.cu` and `isp.rs`, their dark and their flat.
//!
//! Each is the twin of `tetera-imaging`'s function of the same name in its `correct`
//! module, and does the same integer arithmetic, so the two agree bit for bit. The ISP's
//! twin tests hold them to it (`tetera-nodes-isp`, which depends on both crates), and
//! [`Correct::broken`] builds each with a fault of its own, for those tests to see caught.
//!
//! [`Correct`], from [`CudaBackend::correct`], runs them on a device. Each takes a frame, a
//! value on the device, and a master, another, and gives a new buffer of the frame's size
//! and channels, its rows packed, its work queued on the device's default stream.

use crate::cuda::hardware;
use crate::kernels::KernelSource;
use crate::kernels::stock::{Rows, Word};
use crate::{CudaBackend, CudaBuffer};
use cudarc::driver::{DriverError, LaunchConfig, PushKernelArg};
use std::fmt;
use tetera_core::{Error, Result};
use tetera_node_api::DeviceValue;

/// The kernels, as they are.
static SOUND: KernelSource = KernelSource::new("correct", include_str!("correct.cu"));

/// The kernels, each with the fault its source marks `TETERA_BROKEN`.
static BROKEN: KernelSource = KernelSource {
    name: "correct-broken",
    source: include_str!("correct.cu"),
    headers: &[],
    options: &["-DTETERA_BROKEN"],
};

/// Threads in a block: 32 across, 8 down, as the stock kernels have them.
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

/// A raster on the device, as a kernel reads it: its rows, checked against its buffer, and
/// the buffer.
struct Plane<'a, T> {
    rows: Rows<'a, T>,
    buffer: &'a CudaBuffer<T>,
}

impl<'a, T: Word> Plane<'a, T> {
    /// `value`'s rows, `what` naming it in a refusal: a raster of `T`s on a CUDA device.
    fn of(value: &'a DeviceValue, what: &str) -> Result<Self> {
        let buffer = CudaBuffer::of(value).map_err(|e| e.context(what))?;
        let rows = Rows::of(value).map_err(|e| e.context(what))?;
        Ok(Self { rows, buffer })
    }

    /// Samples a row: its width times its channels.
    fn samples(&self) -> u32 {
        self.rows.width() * self.rows.channels()
    }

    /// Its size and channels.
    fn shape(&self) -> (u32, u32, u32) {
        (self.rows.width(), self.rows.height(), self.rows.channels())
    }

    /// Checks `other`, which `what` names, is this raster's size and channels.
    fn same_shape<U: Word>(&self, other: &Plane<'_, U>, what: &str) -> Result<()> {
        let (a, b) = (self.shape(), other.shape());
        if a != b {
            return Err(Error::invalid_argument(format!(
                "{what} is {} × {} of {} channels, but the frame is {} × {} of {}",
                b.0, b.1, b.2, a.0, a.1, a.2
            )));
        }
        Ok(())
    }
}

/// The corrections' kernels on a CUDA device: from [`CudaBackend::correct`], or
/// [`Correct::broken`]. Each queues its work on the device's default stream and returns
/// without waiting: a download, or [`CudaBackend::synchronize`], waits.
#[derive(Clone, Copy)]
pub struct Correct<'a> {
    gpu: &'a CudaBackend,
    build: &'static KernelSource,
}

impl fmt::Debug for Correct<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Correct")
            .field("gpu", &self.gpu.name())
            .field("broken", &std::ptr::eq(self.build, &BROKEN))
            .finish()
    }
}

impl CudaBackend {
    /// The corrections' kernels, on this device.
    pub fn correct(&self) -> Correct<'_> {
        Correct {
            gpu: self,
            build: &SOUND,
        }
    }
}

impl<'a> Correct<'a> {
    /// The kernels on `gpu`, each built with a fault of its own: dark subtraction not
    /// clamped at zero, so that a dark above the frame wraps around, and the flat field's
    /// products cut and not rounded. For the twin tests alone, to see each fault caught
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

    /// `frame` less `dark`, sample by sample, clamped at zero, as `tetera-imaging`'s
    /// `correct::subtract_into` takes it: both of `T`s on this device, of one size and
    /// channels. The result has the frame's size and channels, its rows packed.
    #[allow(unsafe_code)]
    pub fn subtract<T: Word>(
        &self,
        frame: &DeviceValue,
        dark: &DeviceValue,
    ) -> Result<CudaBuffer<T>> {
        let frame = Plane::<T>::of(frame, "the frame")?;
        let dark = Plane::<T>::of(dark, "the dark")?;
        frame.same_shape(&dark, "the dark")?;
        let (samples, height) = (frame.samples(), frame.rows.height());
        let config = grid(samples, height)?;
        let mut out = self.gpu.zeros::<T>(samples as usize * height as usize)?;
        let name = format!("subtract_{}", T::SUFFIX);
        let function = self.gpu.function(self.build, &name)?;
        let (stride, dark_stride) = (frame.rows.stride(), dark.rows.stride());
        let mut launch = self.gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(frame.buffer.slice()))
            .arg(&stride)
            .arg(dark.buffer.slice())
            .arg(&dark_stride)
            .arg(&samples)
            .arg(&height);
        // SAFETY: the kernel's parameters are (T*, const T*, u32, const T*, u32, u32, u32),
        // and the arguments match them in order and type. A thread writes sample s of row y
        // of the packed result, which `out` holds, only for s < samples and y < height. It
        // reads the same sample of the frame and of the dark, each at its own stride: inside
        // the rows `Rows` checked each buffer holds, as both are `samples` a row and
        // `height` rows.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok(out)
    }

    /// `frame` times `gains`, in 1/4096ths, rounded halves up and clamped to `max`, its full
    /// scale, as `tetera-imaging`'s `correct::flatten_into` takes it: the frame of `T`s and
    /// the gains of words, on this device, of one size and channels. A `max` past the largest
    /// a `T` holds is held there. The result has the frame's size and channels, its rows
    /// packed.
    #[allow(unsafe_code)]
    pub fn flatten<T: Word>(
        &self,
        frame: &DeviceValue,
        gains: &DeviceValue,
        max: u32,
    ) -> Result<CudaBuffer<T>> {
        let frame = Plane::<T>::of(frame, "the frame")?;
        let gains = Plane::<u16>::of(gains, "the flat field")?;
        frame.same_shape(&gains, "the flat field")?;
        let (samples, height) = (frame.samples(), frame.rows.height());
        let config = grid(samples, height)?;
        let mut out = self.gpu.zeros::<T>(samples as usize * height as usize)?;
        let name = format!("flatten_{}", T::SUFFIX);
        let function = self.gpu.function(self.build, &name)?;
        let (stride, gains_stride) = (frame.rows.stride(), gains.rows.stride());
        let max = max.min((1u32 << T::BITS) - 1);
        let mut launch = self.gpu.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(frame.buffer.slice()))
            .arg(&stride)
            .arg(gains.buffer.slice())
            .arg(&gains_stride)
            .arg(&samples)
            .arg(&height)
            .arg(&max);
        // SAFETY: the kernel's parameters are (T*, const T*, u32, const unsigned short*, u32,
        // u32, u32, u32), and the arguments match them in order and type. A thread writes
        // sample s of row y of the packed result, which `out` holds, only for s < samples
        // and y < height. It reads the same sample of the frame and of the gains, each at
        // its own stride: inside the rows `Rows` checked each buffer holds, as both are
        // `samples` a row and `height` rows. `max` is at most the largest a T holds, so the
        // value written fits it.
        launched(&name, unsafe { launch.launch(config) }.map(drop))?;
        Ok(out)
    }
}
