//! The CUDA backend (ADR-0017), through `cudarc`, its DLLs loaded at run time by their
//! Windows names ([`library`]): the workspace builds without the toolkit, and a machine
//! without a driver computes on the CPU.
//!
//! A [`CudaBackend`] is one device: its primary context, its default stream, the kernels
//! loaded on it and the budgets of its memory. Its buffers, [`CudaBuffer`], are
//! `tetera-node-api`'s device buffers, and it is the nodes' [`Gpu`](tetera_node_api::Gpu);
//! pinned host memory, from [`PinnedAllocator`], holds frames that copy to and from it at the
//! bus's full speed.
//!
//! Every copy returns once it is done, so the host memory it reads or writes is the caller's
//! again at once, pinned or not. Kernels are queued on a stream and run after their call
//! returns; a copy on the same stream, or [`CudaBackend::synchronize`], waits for them.

pub mod library;

mod buffer;
mod gpu;
mod pinned;

pub use buffer::CudaBuffer;
pub use library::Nvrtc;
pub use pinned::PinnedAllocator;

use crate::budget::VramBudgets;
use crate::kernels::{KernelSource, Kernels, Module, Target};
use crate::select::{DeviceInfo, Driver};
use cudarc::driver::sys::{self, CUdevice_attribute};
use cudarc::driver::{
    CudaContext, CudaFunction, CudaStream, DeviceRepr, DriverError, ValidAsZeroBits, result,
};
use std::ffi::c_int;
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use tetera_core::{Error, Result};

/// The share of the device's memory free when the backend starts that its budgets leave out:
/// for the driver, the display and other programs.
pub const KEEP_FREE: f64 = 0.10;

/// A CUDA error, in words: "out of memory (CUDA_ERROR_OUT_OF_MEMORY)".
pub(crate) fn describe(e: DriverError) -> String {
    match e.error_string() {
        Ok(text) => format!("{} ({:?})", text.to_string_lossy(), e.0),
        Err(_) => format!("{:?}", e.0),
    }
}

/// A CUDA call that failed, as an error of the hardware: "CUDA upload: out of memory (…)".
pub(crate) fn hardware(what: &str, e: DriverError) -> Error {
    Error::hardware(format!("CUDA {what}: {}", describe(e)))
}

/// Every CUDA device, from the driver alone, without a context on any; or why they can't be
/// listed. An error, never a panic, without a driver.
pub fn devices() -> std::result::Result<Vec<DeviceInfo>, String> {
    library::usable_driver()?;
    result::init().map_err(|e| format!("cuInit: {}", describe(e)))?;
    let count =
        result::device::get_count().map_err(|e| format!("cuDeviceGetCount: {}", describe(e)))?;
    (0..count).map(device_info).collect()
}

/// Device `ordinal`, as the driver describes it. The driver must be initialised.
#[allow(unsafe_code)]
fn device_info(ordinal: c_int) -> std::result::Result<DeviceInfo, String> {
    let failed = |call: &str, e: DriverError| format!("device {ordinal}: {call}: {}", describe(e));
    let device = result::device::get(ordinal).map_err(|e| failed("cuDeviceGet", e))?;
    let attribute = |a: CUdevice_attribute| {
        // SAFETY: `device` is the driver's own, from cuDeviceGet just above.
        let value = unsafe { result::device::get_attribute(device, a) };
        (value.map(|v| u32::try_from(v).unwrap_or(0)))
            .map_err(|e| failed("cuDeviceGetAttribute", e))
    };
    // SAFETY: as above.
    let total =
        unsafe { result::device::total_mem(device) }.map_err(|e| failed("cuDeviceTotalMem", e))?;
    Ok(DeviceInfo {
        ordinal: usize::try_from(ordinal).unwrap_or(0),
        name: result::device::get_name(device).map_err(|e| failed("cuDeviceGetName", e))?,
        compute_capability: (
            attribute(CUdevice_attribute::CU_DEVICE_ATTRIBUTE_COMPUTE_CAPABILITY_MAJOR)?,
            attribute(CUdevice_attribute::CU_DEVICE_ATTRIBUTE_COMPUTE_CAPABILITY_MINOR)?,
        ),
        total_memory: total as u64,
    })
}

/// A CUDA device, ready to compute: its primary context, its default stream, the kernels
/// loaded on it and the budgets of its memory. Clones share them all.
#[derive(Clone)]
pub struct CudaBackend {
    inner: Arc<Inner>,
}

struct Inner {
    name: String,
    ctx: Arc<CudaContext>,
    stream: Arc<CudaStream>,
    info: DeviceInfo,
    driver: Driver,
    budgets: VramBudgets,
    kernels: Kernels,
}

impl fmt::Debug for CudaBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CudaBackend")
            .field("name", &self.inner.name)
            .field("device", &self.inner.info.name)
            .field("target", &self.inner.kernels.target())
            .finish_non_exhaustive()
    }
}

impl CudaBackend {
    /// Device `ordinal`, its compiled kernels kept in the folder `cache`. Without a driver, or
    /// without the device, an error of the hardware, never a panic.
    pub fn new(ordinal: usize, cache: &Path) -> Result<Self> {
        let driver = library::usable_driver().map_err(Error::hardware)?;
        result::init().map_err(|e| hardware("cuInit", e))?;
        let index = c_int::try_from(ordinal)
            .map_err(|_| Error::hardware(format!("there is no CUDA device {ordinal}")))?;
        let info = device_info(index).map_err(Error::hardware)?;
        let ctx = CudaContext::new(ordinal)
            .map_err(|e| hardware(&format!("device {ordinal}'s context"), e))?;
        let stream = ctx.default_stream();
        let (free, _total) = ctx.mem_get_info().map_err(|e| hardware("memory", e))?;
        let kernels = Kernels::new(cache, &info);
        Ok(Self {
            inner: Arc::new(Inner {
                name: format!("cuda:{ordinal}"),
                ctx,
                stream,
                budgets: VramBudgets::from_free(free as u64, KEEP_FREE),
                info,
                driver,
                kernels,
            }),
        })
    }

    /// Its name, as values on it give their device: `cuda:0`.
    pub fn name(&self) -> &str {
        &self.inner.name
    }

    /// The device, as it was when the backend started.
    pub fn info(&self) -> &DeviceInfo {
        &self.inner.info
    }

    /// The driver it runs on.
    pub fn driver(&self) -> &Driver {
        &self.inner.driver
    }

    /// NVRTC, which compiles its kernels, or why there is none: then only kernels already in
    /// the cache load.
    pub fn nvrtc(&self) -> std::result::Result<&Nvrtc, &str> {
        self.inner.kernels.nvrtc()
    }

    /// What its kernels are compiled to: a cubin for the device's own architecture, where
    /// NVRTC knows it. Or why nothing can be.
    pub fn target(&self) -> std::result::Result<Target, &str> {
        self.inner.kernels.target()
    }

    /// The folder its compiled kernels are kept in.
    pub fn cache(&self) -> &Path {
        self.inner.kernels.cache().folder()
    }

    /// Its memory now, free and in all, in bytes.
    pub fn memory(&self) -> Result<(u64, u64)> {
        let (free, total) = (self.inner.ctx.mem_get_info()).map_err(|e| hardware("memory", e))?;
        Ok((free as u64, total as u64))
    }

    /// The budgets its memory is shared out by: the memory free when it started, less
    /// [`KEEP_FREE`].
    pub fn budgets(&self) -> &VramBudgets {
        &self.inner.budgets
    }

    /// Its context.
    pub fn context(&self) -> &Arc<CudaContext> {
        &self.inner.ctx
    }

    /// Its default stream: work on it runs in the order it was given.
    pub fn stream(&self) -> &Arc<CudaStream> {
        &self.inner.stream
    }

    /// A new stream, whose work may overlap the default stream's.
    pub fn new_stream(&self) -> Result<Arc<CudaStream>> {
        self.inner
            .ctx
            .new_stream()
            .map_err(|e| hardware("stream", e))
    }

    /// The module of `kernel`: compiled by NVRTC at its first use, or read from the cache if
    /// an earlier compile left it there, and kept after.
    pub fn module(&self, kernel: &KernelSource) -> Result<Arc<Module>> {
        self.inner.kernels.module(&self.inner.ctx, kernel)
    }

    /// The function `name` in `kernel`'s module.
    pub fn function(&self, kernel: &KernelSource, name: &str) -> Result<CudaFunction> {
        self.module(kernel)?.function(name)
    }

    /// `host` copied to the device. It returns once the copy is done.
    pub fn upload<T: DeviceRepr>(&self, host: &[T]) -> Result<CudaBuffer<T>> {
        let slice = (self.inner.stream.clone_htod(host)).map_err(|e| hardware("upload", e))?;
        self.synchronize()?;
        Ok(CudaBuffer::new(slice, &self.inner.name))
    }

    /// `len` elements on the device, zeroed.
    pub fn zeros<T: DeviceRepr + ValidAsZeroBits>(&self, len: usize) -> Result<CudaBuffer<T>> {
        let slice = (self.inner.stream.alloc_zeros(len))
            .map_err(|e| hardware(&format!("{len} elements"), e))?;
        Ok(CudaBuffer::new(slice, &self.inner.name))
    }

    /// The buffer copied to the host, once the default stream's work before it is done.
    pub fn download<T: DeviceRepr + Clone + Default>(
        &self,
        buffer: &CudaBuffer<T>,
    ) -> Result<Vec<T>> {
        let mut host = vec![T::default(); buffer.len()];
        self.download_into(buffer, &mut host)?;
        Ok(host)
    }

    /// The buffer copied into `host`, which must be its length, once the default stream's
    /// work before it is done. It returns once the copy is done.
    pub fn download_into<T: DeviceRepr>(
        &self,
        buffer: &CudaBuffer<T>,
        host: &mut [T],
    ) -> Result<()> {
        if host.len() != buffer.len() {
            return Err(Error::invalid_argument(format!(
                "a device buffer of {} elements can't be copied into {}",
                buffer.len(),
                host.len()
            )));
        }
        self.download_prefix(buffer, host)
    }

    /// The buffer's first `host.len()` elements copied into `host`. It returns once the copy
    /// is done.
    pub(crate) fn download_prefix<T: DeviceRepr>(
        &self,
        buffer: &CudaBuffer<T>,
        host: &mut [T],
    ) -> Result<()> {
        if host.len() > buffer.len() {
            return Err(Error::invalid_argument(format!(
                "a device buffer of {} elements has no {} to copy",
                buffer.len(),
                host.len()
            )));
        }
        if !host.is_empty() {
            let from = buffer.slice().slice(..host.len());
            (self.inner.stream.memcpy_dtoh(&from, host)).map_err(|e| hardware("download", e))?;
        }
        self.synchronize()
    }

    /// `host`'s bytes copied to the device as 16-bit samples, little-endian, as a frame holds
    /// them and as Windows' processors are, with no copy between: from a pinned frame pool, at the bus's full speed. `host`
    /// must be of an even length and start on an even address. It returns once the copy is
    /// done.
    #[allow(unsafe_code)]
    pub fn upload_bytes(&self, host: &[u8]) -> Result<CudaBuffer<u16>> {
        // SAFETY: any two bytes are a valid u16, and `align_to` gives an aligned middle; the
        // empty ends are checked before it is used.
        let (head, samples, tail) = unsafe { host.align_to::<u16>() };
        if !head.is_empty() || !tail.is_empty() {
            return Err(Error::invalid_argument(format!(
                "{} bytes can't be copied to the device as 16-bit samples{}",
                host.len(),
                if head.is_empty() {
                    ""
                } else {
                    " from an odd address"
                }
            )));
        }
        self.upload(samples)
    }

    /// `buffer`'s 16-bit samples copied into `host`'s bytes, little-endian, as a frame holds
    /// them; `host` must be twice its length and start on an even address. It returns once the
    /// copy is done.
    #[allow(unsafe_code)]
    pub fn download_into_bytes(&self, buffer: &CudaBuffer<u16>, host: &mut [u8]) -> Result<()> {
        let len = host.len();
        // SAFETY: any two bytes are a valid u16, and `align_to_mut` gives an aligned middle;
        // the length and the empty ends are checked before it is used.
        let (head, samples, tail) = unsafe { host.align_to_mut::<u16>() };
        if !head.is_empty() || !tail.is_empty() || samples.len() != buffer.len() {
            return Err(Error::invalid_argument(format!(
                "a device buffer of {} samples can't be copied into {len} bytes{}",
                buffer.len(),
                if head.is_empty() {
                    ""
                } else {
                    " at an odd address"
                }
            )));
        }
        self.download_into(buffer, samples)
    }

    /// Waits until the default stream's work is done.
    pub fn synchronize(&self) -> Result<()> {
        (self.inner.stream.synchronize()).map_err(|e| hardware("synchronize", e))
    }

    /// How long the device takes over what `work` queues on the default stream, in
    /// milliseconds, timed by events either side of it. It waits for the work to finish.
    pub fn time_ms(&self, work: impl FnOnce() -> Result<()>) -> Result<f32> {
        let flags = Some(sys::CUevent_flags::CU_EVENT_DEFAULT);
        let stream = &self.inner.stream;
        let start = stream
            .record_event(flags)
            .map_err(|e| hardware("event", e))?;
        work()?;
        let end = stream
            .record_event(flags)
            .map_err(|e| hardware("event", e))?;
        start.elapsed_ms(&end).map_err(|e| hardware("timing", e))
    }

    /// An allocator of pinned host memory on this device's context, for frame pools: copies
    /// between it and the device run at the bus's full speed.
    pub fn pinned_allocator(&self) -> PinnedAllocator {
        PinnedAllocator::new(self.inner.ctx.clone())
    }

    /// The backend behind a [`Gpu`](tetera_node_api::Gpu), if it is this one's type: for a
    /// node's step that runs its own kernels.
    pub fn from_gpu(gpu: &dyn tetera_node_api::Gpu) -> Option<&CudaBackend> {
        let any: &dyn std::any::Any = gpu;
        any.downcast_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cuda_or_skip;
    use crate::kernels::Origin;
    use crate::ops::SCALE;
    use tetera_core::frame::BayerPattern;
    use tetera_core::frame::pool::BUFFER_ALIGN;
    use tetera_core::{ErrorKind, FrameLayout, FramePool, PixelFormat};

    #[test]
    fn errors_say_what_failed_in_cudas_words() {
        let oom = DriverError(sys::CUresult::CUDA_ERROR_OUT_OF_MEMORY);
        let text = hardware("upload", oom).to_string();
        // Without a driver CUDA can't put it in words, and its name alone stands.
        assert!(text.starts_with("CUDA upload: "), "{text}");
        assert!(text.contains("CUDA_ERROR_OUT_OF_MEMORY"), "{text}");
        assert_eq!(hardware("upload", oom).kind(), ErrorKind::Hardware);
    }

    #[test]
    fn a_device_that_isnt_there_is_an_error_of_the_hardware() {
        // Without a driver it fails at the driver; with one, at the ordinal.
        let cache = std::env::temp_dir()
            .join("tetera-compute-tests")
            .join("kernels");
        let err = CudaBackend::new(99, &cache).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Hardware, "{err}");
        let err = CudaBackend::new(usize::MAX, &cache).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Hardware, "{err}");
    }

    #[test]
    fn the_device_describes_itself() {
        let gpu = cuda_or_skip!();
        let info = gpu.info();
        assert_eq!(gpu.name(), "cuda:0");
        assert!(!info.name.is_empty());
        assert!(
            info.compute_capability >= crate::select::MIN_COMPUTE_CAPABILITY,
            "{info:?}"
        );
        assert!(info.total_memory > 1 << 30, "{info:?}");
        assert!(
            gpu.driver().cuda >= crate::select::MIN_DRIVER_CUDA,
            "{:?}",
            gpu.driver()
        );
        let (free, total) = gpu.memory().unwrap();
        assert_eq!(total, info.total_memory);
        assert!(free <= total);
        let budgets = gpu.budgets().capacity();
        assert!(budgets > 0 && budgets < total, "{budgets} of {total}");
        assert_eq!(devices().unwrap()[0], *info, "listed as it started");
        assert!(format!("{gpu:?}").contains(&info.name));
        let nvrtc = gpu.nvrtc().unwrap();
        assert_eq!(nvrtc.version.0, 13, "{nvrtc:?}");
        let (major, minor) = info.compute_capability;
        assert_eq!(
            gpu.target(),
            Ok(Target::Cubin(major * 10 + minor)),
            "its own architecture"
        );
    }

    #[test]
    fn buffers_round_trip_through_the_device() {
        let gpu = cuda_or_skip!();
        let samples: Vec<u16> = (0..1_000_000u32).map(|i| (i % 4_096) as u16).collect();
        let on_device = gpu.upload(&samples).unwrap();
        assert_eq!(on_device.len(), samples.len());
        assert_eq!(gpu.download(&on_device).unwrap(), samples);
        let floats: Vec<f32> = (0..1_000).map(|i| i as f32 * 0.5).collect();
        let mut back = vec![0.0f32; 1_000];
        gpu.download_into(&gpu.upload(&floats).unwrap(), &mut back)
            .unwrap();
        assert_eq!(back, floats);
        let zeros = gpu.zeros::<f32>(4_096).unwrap();
        assert!(gpu.download(&zeros).unwrap().iter().all(|&v| v == 0.0));
        assert!(!zeros.is_empty());
        let empty = gpu.upload::<u8>(&[]).unwrap();
        assert!(empty.is_empty());
        assert!(gpu.download(&empty).unwrap().is_empty());
        let mut short = vec![0.0f32; 10];
        let err = gpu.download_into(&zeros, &mut short).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidArgument, "{err}");
        let mut first = vec![0u16; 3];
        gpu.download_prefix(&on_device, &mut first).unwrap();
        assert_eq!(first, [0, 1, 2]);
        let mut more = vec![0u16; samples.len() + 1];
        assert!(gpu.download_prefix(&on_device, &mut more).is_err());
        let other = gpu.new_stream().unwrap();
        other.synchronize().unwrap();
        gpu.synchronize().unwrap();
    }

    #[test]
    fn a_frames_bytes_upload_as_its_samples_and_download_as_them() {
        let gpu = cuda_or_skip!();
        let bytes = [0u8, 0x02, 0x01, 0xb0, 0xa0, 7, 0, 9];
        let even = usize::from(!(bytes.as_ptr() as usize).is_multiple_of(2));
        let odd = 1 - even;
        let buffer = gpu.upload_bytes(&bytes[even..even + 6]).unwrap();
        let expected = if even == 0 {
            [0x0200u16, 0xb001, 0x07a0]
        } else {
            [0x0102u16, 0xa0b0, 7]
        };
        assert_eq!(gpu.download(&buffer).unwrap(), expected, "little-endian");
        for (from, len, why) in [(odd, 6, "odd"), (even, 5, "an odd length")] {
            assert!(gpu.upload_bytes(&bytes[from..from + len]).is_err(), "{why}");
        }

        let buffer = gpu.upload(&[0x0102u16, 0xa0b0, 7]).unwrap();
        let mut out = [0u8; 10];
        let even = usize::from(!(out.as_ptr() as usize).is_multiple_of(2));
        let odd = 1 - even;
        gpu.download_into_bytes(&buffer, &mut out[even..even + 6])
            .unwrap();
        assert_eq!(
            &out[even..even + 6],
            &[0x02, 0x01, 0xb0, 0xa0, 7, 0],
            "little-endian"
        );
        for (from, len, why) in [
            (even, 4, "too short"),
            (even, 8, "too long"),
            (odd, 6, "odd"),
            (even, 7, "a byte over"),
        ] {
            let err = gpu.download_into_bytes(&buffer, &mut out[from..from + len]);
            assert!(err.is_err(), "{why}");
        }
    }

    #[test]
    fn work_is_timed_on_the_device_and_its_errors_pass_through() {
        let gpu = cuda_or_skip!();
        let samples = vec![7u16; 1 << 24];
        let mut copies = 0;
        let ms = (gpu.time_ms(|| {
            copies += 1;
            gpu.upload(&samples).map(drop)
        }))
        .unwrap();
        assert_eq!(copies, 1);
        assert!(ms > 0.0, "32 MiB uploaded in {ms} ms");
        let err = gpu
            .time_ms(|| Err(Error::invalid_argument("no work")))
            .unwrap_err();
        assert_eq!(err.to_string(), "no work");
    }

    #[test]
    fn a_module_is_loaded_once_and_shared_by_clones() {
        let gpu = cuda_or_skip!();
        let first = gpu.module(&SCALE).unwrap();
        let again = gpu.clone().module(&SCALE).unwrap();
        assert!(
            Arc::ptr_eq(&first, &again),
            "the clone found the loaded module"
        );
        assert!(matches!(first.origin(), Origin::Compiled | Origin::Cached));
        assert!(gpu.function(&SCALE, "scale_offset_u16_f32").is_ok());
        let broken = KernelSource::new("broken", "this isn't CUDA");
        assert!(gpu.module(&broken).is_err());
        assert!(gpu.module(&broken).is_err(), "a failed compile isn't kept");
    }

    #[test]
    fn pinned_buffers_are_aligned_zeroed_and_writable() {
        let gpu = cuda_or_skip!();
        let allocator = gpu.pinned_allocator();
        for len in [1 << 20, 1, 4_097, 0] {
            let mut buffer = tetera_core::frame::Allocator::allocate(&allocator, len).unwrap();
            assert_eq!(buffer.bytes().len(), len);
            assert_eq!(buffer.bytes().as_ptr() as usize % BUFFER_ALIGN, 0, "{len}");
            assert!(buffer.bytes().iter().all(|&b| b == 0), "{len}");
            if len > 0 {
                buffer.bytes_mut()[len - 1] = 7;
                assert_eq!(buffer.bytes()[len - 1], 7);
            }
        }
    }

    #[test]
    fn device_memory_let_go_on_a_thread_that_has_touched_no_cuda_leaves_no_error() {
        let gpu = cuda_or_skip!();
        let buffer = gpu.upload(&[1u16; 1_024]).unwrap();
        std::thread::spawn(move || drop(buffer)).join().unwrap();
        assert!(
            gpu.upload(&[2u16; 16]).is_ok(),
            "the free's error, kept for the context's next call"
        );
    }

    #[test]
    fn copies_with_pinned_memory_are_done_when_they_return() {
        let gpu = cuda_or_skip!();
        let len = 64 << 20;
        let allocator = gpu.pinned_allocator();
        let mut source = tetera_core::frame::Allocator::allocate(&allocator, len).unwrap();
        source.bytes_mut().fill(1);
        let on_device = gpu.upload(source.bytes()).unwrap();
        // A copy reads from the start, so the last byte is read last: change it at once.
        source.bytes_mut()[len - 1] = 2;
        let mut back = tetera_core::frame::Allocator::allocate(&allocator, len).unwrap();
        gpu.download_into(&on_device, back.bytes_mut()).unwrap();
        let last = back.bytes()[len - 1];
        assert_ne!(last, 0, "the download returned before it wrote");
        assert_eq!(last, 1, "the upload returned before it read");
    }

    #[test]
    fn a_frame_pool_lives_in_pinned_memory() {
        let gpu = cuda_or_skip!();
        let format = PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap();
        let layout = FrameLayout::new(format, 5_472, 3_648).unwrap();
        let pool = FramePool::new(layout, 2, &gpu.pinned_allocator()).unwrap();
        let mut frame = pool.take().unwrap();
        for (i, b) in frame.data_mut().iter_mut().enumerate() {
            *b = i as u8;
        }
        let frame = frame.freeze();
        let samples = gpu
            .download(&gpu.upload_bytes(frame.data()).unwrap())
            .unwrap();
        assert_eq!(samples.len() * 2, frame.data().len());
        assert_eq!(samples[..3], [0x0100, 0x0302, 0x0504]);
        let on_device = gpu.upload(frame.data()).unwrap();
        assert_eq!(gpu.download(&on_device).unwrap(), frame.data());
    }
}
