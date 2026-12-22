//! Compute backends (plan §4.6, ADR-0017): CUDA when a driver and a device are there, the CPU
//! otherwise; device buffers, pinned memory and streams; kernels compiled by NVRTC at first
//! use and cached under the data root; and the twin harness, a kernel against its CPU twin.
//!
//! [`Compute::detect`] chooses, once, at start (ADR-0015): CUDA when a driver that runs CUDA
//! 13 loads and a device of compute capability 7.5 or later is there; the CPU otherwise, or
//! when `TETERA_FORCE_CPU=1`. Either way it says why. CUDA's DLLs are loaded at run time by
//! their Windows names, `nvcuda.dll` and `nvrtc64_130_0.dll`, so the workspace builds without
//! the toolkit, and a machine without them computes on the CPU.
//!
//! - [`cpu`]: the CPU backend, a rayon pool: the reference, and the fallback.
//! - [`cuda`]: the CUDA backend: a device, its buffers, which are the nodes' device buffers,
//!   its streams, and pinned host memory for frame pools. It is the nodes' `Gpu`.
//! - [`kernels`]: CUDA C, compiled by NVRTC at first use for the device's own architecture,
//!   and kept in the kernel cache. P1.14 fills [`kernels::stock`], P1.22 [`kernels::sim`].
//! - [`ops`]: operations with a twin on each backend. The first, [`ops::scale_offset`], is the
//!   sample kernel.
//! - [`twin`]: the twin harness, which compares a kernel with its CPU twin, bit for bit or
//!   within a stated bound.
//! - [`budget`]: the GPU's memory, shared out between its users.
//! - [`select`](mod@select): the choice of a backend, from what a [`Probe`] reports.

pub mod budget;
pub mod cpu;
pub mod cuda;
pub mod kernels;
pub mod ops;
pub mod select;
pub mod twin;

pub use budget::{Budget, Grant, VramBudgets};
pub use cpu::CpuBackend;
pub use cuda::{CudaBackend, CudaBuffer, PinnedAllocator};
pub use kernels::{Header, KernelSource, Module, Origin, Target};
pub use select::{BackendKind, DeviceInfo, Driver, Probe, Selection, SystemProbe, select};
pub use twin::{Comparison, Tolerance, compare};

use select::version;
use std::fmt;
use std::path::{Path, PathBuf};
use tetera_core::Result;
use tetera_node_api::Gpu;

/// What the instrument computes on, found once at start, and shared: the CPU, always, and a
/// CUDA device when one was chosen.
pub struct Compute {
    cpu: CpuBackend,
    cuda: Option<CudaBackend>,
    why: String,
    cache: PathBuf,
}

impl Compute {
    /// The backend this machine has, its kernels kept in the folder `cache` once compiled:
    /// the assembly's entry point (ADR-0015), called once, at start. CUDA when a driver and a
    /// device are there, the CPU otherwise or with `TETERA_FORCE_CPU=1`;
    /// [`why`](Compute::why) says which, and why.
    pub fn detect(cache: &Path) -> Result<Compute> {
        Self::from_probe(&SystemProbe::new(), cache)
    }

    /// The backend `probe` reports, its kernels kept in `cache`. A device chosen that then
    /// won't start, or that NVRTC compiles for nothing, leaves the CPU, saying why.
    pub fn from_probe(probe: &dyn Probe, cache: &Path) -> Result<Compute> {
        let cpu = CpuBackend::new(0)?;
        let (cuda, why) = match select(probe) {
            Selection::Cpu { reason } => (None, reason),
            Selection::Cuda { device, .. } => started(
                &device,
                CudaBackend::new(device.ordinal, cache),
                |gpu| gpu.target().map(|_| ()).map_err(str::to_owned),
                cuda_why,
            ),
        };
        Ok(Compute {
            cpu,
            cuda,
            why,
            cache: cache.to_path_buf(),
        })
    }

    /// The CPU alone, whatever this machine has: for tests, and tools that need no GPU. It
    /// compiles no kernels, so it has no cache: [`cache`](Compute::cache) is empty.
    pub fn cpu_only() -> Result<Compute> {
        Ok(Compute {
            cpu: CpuBackend::new(0)?,
            cuda: None,
            why: "the CPU, as asked for alone".to_owned(),
            cache: PathBuf::new(),
        })
    }

    /// The kind of backend that does the work.
    pub fn kind(&self) -> BackendKind {
        match self.cuda {
            Some(_) => BackendKind::Cuda,
            None => BackendKind::Cpu,
        }
    }

    /// Why it was chosen, for the log and the `system` Thing: "CUDA on the NVIDIA GeForce
    /// RTX 3070 Ti Laptop GPU, device 0: …", or "the CPU, as …".
    pub fn why(&self) -> &str {
        &self.why
    }

    /// The folder its compiled kernels are kept in.
    pub fn cache(&self) -> &Path {
        &self.cache
    }

    /// The CPU, always there: the reference, and the fallback.
    pub fn cpu(&self) -> &CpuBackend {
        &self.cpu
    }

    /// The CUDA device, when it was chosen.
    pub fn cuda(&self) -> Option<&CudaBackend> {
        self.cuda.as_ref()
    }

    /// The CUDA device as the nodes' GPU, when it was chosen.
    pub fn gpu(&self) -> Option<&dyn Gpu> {
        self.cuda.as_ref().map(|gpu| gpu as &dyn Gpu)
    }

    /// The device chosen, as detection found it.
    pub fn device(&self) -> Option<&DeviceInfo> {
        self.cuda.as_ref().map(CudaBackend::info)
    }
}

/// What a device chosen comes to: its backend, and why, when it started and its kernels
/// compile for something; the CPU, and why not, otherwise.
fn started<G>(
    device: &DeviceInfo,
    backend: Result<G>,
    target: impl FnOnce(&G) -> std::result::Result<(), String>,
    why: impl FnOnce(&G) -> String,
) -> (Option<G>, String) {
    match backend {
        Ok(gpu) => match target(&gpu) {
            Ok(()) => {
                let why = why(&gpu);
                (Some(gpu), why)
            }
            Err(why) => (None, format!("the CPU, as {why}")),
        },
        Err(e) => {
            let why = format!("the CPU, as CUDA on the {} won't start: {e}", device.name);
            (None, why)
        }
    }
}

/// Why CUDA, in words: the device, its driver, and what compiles its kernels.
fn cuda_why(gpu: &CudaBackend) -> String {
    let info = gpu.info();
    let device = format!(
        "CUDA on the {}, device {}: compute capability {}, {}, a driver of CUDA {}",
        info.name,
        info.ordinal,
        version(info.compute_capability),
        info.memory(),
        version(gpu.driver().cuda)
    );
    match (gpu.nvrtc(), gpu.target()) {
        (Ok(nvrtc), Ok(target)) => {
            format!(
                "{device}, NVRTC {} compiling for {target}",
                version(nvrtc.version)
            )
        }
        (Err(why), _) | (_, Err(why)) => {
            format!("{device}; without NVRTC, only kernels already in the cache run: {why}")
        }
    }
}

impl fmt::Debug for Compute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Compute")
            .field("kind", &self.kind())
            .field("why", &self.why)
            .field("cache", &self.cache)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::select::{FakeProbe, fake_device};

    fn cache() -> PathBuf {
        std::env::temp_dir()
            .join("tetera-compute-tests")
            .join("kernels")
    }

    #[test]
    fn forcing_the_cpu_is_obeyed_and_explained() {
        let probe = FakeProbe {
            force_cpu: true,
            ..FakeProbe::with(Ok(vec![fake_device(0, 8)]))
        };
        let compute = Compute::from_probe(&probe, &cache()).unwrap();
        assert_eq!(compute.kind(), BackendKind::Cpu);
        assert_eq!(compute.why(), "the CPU, as TETERA_FORCE_CPU asks");
        assert!(compute.cpu().threads() >= 1);
        assert!(compute.cuda().is_none() && compute.gpu().is_none() && compute.device().is_none());
        assert_eq!(compute.cache(), cache());
        assert!(format!("{compute:?}").contains("Cpu"));
    }

    #[test]
    fn the_cpu_is_chosen_when_the_environment_forces_it() {
        let forced = SystemProbe::from_env(|name| (name == "TETERA_FORCE_CPU").then(|| "1".into()));
        let compute = Compute::from_probe(&forced, &cache()).unwrap();
        assert_eq!(compute.kind(), BackendKind::Cpu);
        assert_eq!(compute.why(), "the CPU, as TETERA_FORCE_CPU asks");
    }

    #[test]
    fn a_missing_driver_falls_back_to_the_cpu() {
        let probe = FakeProbe {
            driver: Err("none of cuda.dll, nvcuda.dll loads".into()),
            ..FakeProbe::with(Ok(vec![fake_device(0, 8)]))
        };
        let compute = Compute::from_probe(&probe, &cache()).unwrap();
        assert_eq!(compute.kind(), BackendKind::Cpu);
        assert_eq!(
            compute.why(),
            "the CPU, as no CUDA driver loads: none of cuda.dll, nvcuda.dll loads"
        );
    }

    #[test]
    fn a_chosen_device_that_wont_start_leaves_the_cpu() {
        let probe = FakeProbe::with(Ok(vec![fake_device(99, 8)]));
        let compute = Compute::from_probe(&probe, &cache()).unwrap();
        assert_eq!(compute.kind(), BackendKind::Cpu);
        let why = compute.why();
        assert!(
            why.starts_with("the CPU, as CUDA on the GPU 99 won't start: "),
            "{why}"
        );
    }

    #[test]
    fn a_device_its_kernels_compile_for_nothing_on_leaves_the_cpu() {
        let device = fake_device(0, 8);
        let compiles = |_: &()| Ok(());
        let nothing = |_: &()| Err("NVRTC 14.0 compiles for nothing before sm_90".to_owned());
        let why = |_: &()| "CUDA on the GPU 0".to_owned();
        assert_eq!(
            started(&device, Ok(()), compiles, why),
            (Some(()), "CUDA on the GPU 0".to_owned())
        );
        assert_eq!(
            started(&device, Ok(()), nothing, why),
            (
                None,
                "the CPU, as NVRTC 14.0 compiles for nothing before sm_90".to_owned()
            )
        );
        let failed: Result<()> = Err(tetera_core::Error::hardware("CUDA context: out of memory"));
        assert_eq!(
            started(&device, failed, compiles, why),
            (
                None,
                "the CPU, as CUDA on the GPU 0 won't start: CUDA context: out of memory".to_owned()
            )
        );
    }

    #[test]
    fn asking_for_the_cpu_alone_gets_it() {
        let compute = Compute::cpu_only().unwrap();
        assert_eq!(
            (compute.kind(), compute.why()),
            (BackendKind::Cpu, "the CPU, as asked for alone")
        );
        assert_eq!(compute.cache(), Path::new(""));
    }

    #[test]
    fn compute_is_a_service_the_server_can_hold() {
        fn service<T: std::any::Any + Send + Sync>() {}
        service::<Compute>();
        service::<CudaBackend>();
    }

    #[test]
    fn detection_finds_cuda_on_a_machine_that_has_it() {
        if !crate::select::cuda_tests_enabled() {
            eprintln!("skipped: set TETERA_CUDA=1 to run CUDA tests");
            return;
        }
        let compute = Compute::from_probe(&SystemProbe::from_env(|_| None), &cache()).unwrap();
        assert_eq!(compute.kind(), BackendKind::Cuda, "{}", compute.why());
        let why = compute.why();
        assert!(why.starts_with("CUDA on the "), "{why}");
        assert!(
            why.contains("compute capability") && why.contains("NVRTC 13."),
            "{why}"
        );
        assert_eq!(compute.gpu().unwrap().name(), "cuda:0");
        assert_eq!(compute.device().unwrap().ordinal, 0);
        assert_eq!(compute.cuda().unwrap().cache(), cache());
        if !SystemProbe::new().force_cpu() {
            assert_eq!(Compute::detect(&cache()).unwrap().kind(), BackendKind::Cuda);
        }
    }
}
