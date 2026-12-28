//! Kernels (ADR-0017): CUDA C, compiled by NVRTC at first use for the device's own
//! architecture, and kept in the kernel cache under the data root, so that later starts load
//! them without compiling them again, and without NVRTC. Each [`KernelSource`] is one module:
//! its source, the headers it includes and its options, all `'static`, so that a kernel is a
//! `const`. A backend loads each module once, and keeps it.
//!
//! The modules other phases fill are declared here, empty, so that each phase owns only its
//! own folder (plan §7.3): [`stock`], P1.14's, and [`sim`], P1.22's; in M3, [`correct`],
//! P3.06's, and [`isp`], P3.07's.

mod cache;
pub mod correct;
pub mod isp;
mod nvrtc;
pub mod sim;
pub mod stock;

pub use cache::KernelCache;
pub use nvrtc::DEFAULT_OPTIONS;

use crate::cuda::library::{self, Nvrtc};
use crate::select::DeviceInfo;
use cudarc::driver::{CudaContext, CudaFunction, CudaModule};
use cudarc::nvrtc::Ptx;
use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use tetera_core::{Error, Result};

/// A header a kernel includes, by the name it includes it by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Header {
    /// The name the source includes it by: `noise.cuh` for `#include "noise.cuh"`.
    pub name: &'static str,
    /// Its text.
    pub source: &'static str,
}

/// A module's CUDA C: its name, its source, the headers it includes and NVRTC's options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KernelSource {
    /// Its name, which names its file in the cache: `scale`.
    pub name: &'static str,
    /// Its CUDA C. NVRTC compiles it without the host's headers: it includes only its own
    /// [`Header`]s, and defines itself what it would take from another, such as math.h's
    /// `INFINITY`. Its kernels are `extern "C"`, so that they are found by their names.
    pub source: &'static str,
    /// The headers it includes.
    pub headers: &'static [Header],
    /// NVRTC's options, after Tetera's own, [`DEFAULT_OPTIONS`]: `-DTILE=16`, say.
    pub options: &'static [&'static str],
}

impl KernelSource {
    /// The module `name` of `source` alone, with no headers and Tetera's options.
    pub const fn new(name: &'static str, source: &'static str) -> Self {
        Self {
            name,
            source,
            headers: &[],
            options: &[],
        }
    }
}

/// What NVRTC compiles a module to, for a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// Machine code for an architecture, `sm_86` for 8.6, which runs as it is on its devices,
    /// and on those of the same major version and a later minor.
    Cubin(u32),
    /// PTX for an architecture, `compute_90` for 9.0, which the driver compiles when it
    /// loads the module: for a device newer than NVRTC knows.
    Ptx(u32),
}

impl Target {
    /// Its architecture, as NVRTC names it: `sm_86` or `compute_90`.
    pub fn architecture(&self) -> String {
        match self {
            Self::Cubin(arch) => format!("sm_{arch}"),
            Self::Ptx(arch) => format!("compute_{arch}"),
        }
    }

    /// The extension of its file in the cache: `cubin` or `ptx`.
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Cubin(_) => "cubin",
            Self::Ptx(_) => "ptx",
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.architecture())
    }
}

/// A compute capability as NVRTC numbers architectures: `86` for 8.6.
pub fn architecture((major, minor): (u32, u32)) -> u32 {
    major * 10 + minor
}

/// What NVRTC compiles for a device of `compute_capability`, given `architectures`, those it
/// knows, numbered as [`architecture`] numbers them:
///
/// 1. a cubin for the device's own architecture, if NVRTC knows it;
/// 2. else a cubin for the newest it knows of the same major version and an earlier minor,
///    which the device runs as it is;
/// 3. else PTX for the newest it knows before the device's, which the driver compiles for it;
/// 4. else nothing: NVRTC knows only later architectures.
pub fn target_for(
    compute_capability: (u32, u32),
    architectures: &[u32],
) -> std::result::Result<Target, String> {
    let own = architecture(compute_capability);
    if architectures.contains(&own) {
        return Ok(Target::Cubin(own));
    }
    let major = compute_capability.0;
    let earlier = (architectures.iter().copied()).filter(|&arch| arch < own);
    if let Some(arch) = earlier.clone().filter(|&arch| arch / 10 == major).max() {
        return Ok(Target::Cubin(arch));
    }
    match earlier.max() {
        Some(arch) => Ok(Target::Ptx(arch)),
        None => {
            let known: Vec<String> = architectures.iter().map(|a| format!("sm_{a}")).collect();
            Err(format!(
                "compiles for no architecture up to the device's, sm_{own}: it knows {}",
                if known.is_empty() {
                    "none".to_owned()
                } else {
                    known.join(", ")
                }
            ))
        }
    }
}

/// Where a loaded module's code came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// NVRTC compiled it, for this load.
    Compiled,
    /// The kernel cache held it, from an earlier compile.
    Cached,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Compiled => "compiled by NVRTC",
            Self::Cached => "read from the kernel cache",
        })
    }
}

/// A module loaded on a device's context: its kernels, found by name.
pub struct Module {
    name: &'static str,
    module: Arc<CudaModule>,
    origin: Origin,
    target: Target,
}

impl fmt::Debug for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Module")
            .field("name", &self.name)
            .field("origin", &self.origin)
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

impl Module {
    /// Its source's name.
    pub fn name(&self) -> &str {
        self.name
    }

    /// Where its code came from.
    pub fn origin(&self) -> Origin {
        self.origin
    }

    /// What it was compiled to.
    pub fn target(&self) -> Target {
        self.target
    }

    /// The kernel called `name` in it.
    pub fn function(&self, name: &str) -> Result<CudaFunction> {
        if name.contains('\0') {
            return Err(Error::invalid_argument(format!(
                "a kernel's name holds a NUL byte: {name:?}"
            )));
        }
        self.module.load_function(name).map_err(|e| {
            Error::invalid_argument(format!(
                "no kernel `{name}` in the {} kernels: {}",
                self.name,
                crate::cuda::describe(e)
            ))
        })
    }
}

/// `image`, a cubin or PTX as `target` says, loaded on `ctx`.
fn load(ctx: &Arc<CudaContext>, target: Target, mut image: Vec<u8>) -> Result<Arc<CudaModule>> {
    if matches!(target, Target::Ptx(_)) && image.last() != Some(&0) {
        // The driver reads PTX as a C string.
        image.push(0);
    }
    (ctx.load_module(Ptx::from_binary(image)))
        .map_err(|e| Error::hardware(crate::cuda::describe(e)))
}

/// A device's kernels: NVRTC, what it compiles to, the cache, and the modules loaded.
pub(crate) struct Kernels {
    nvrtc: std::result::Result<Nvrtc, String>,
    target: std::result::Result<Target, String>,
    cache: KernelCache,
    modules: Mutex<HashMap<[u8; 32], Arc<Module>>>,
}

impl Kernels {
    /// The kernels of `device`, kept in the folder `cache`. Without NVRTC, kernels are
    /// looked for in the cache as cubins for the device's own architecture, as NVRTC 13
    /// compiles them.
    pub(crate) fn new(cache: &Path, device: &DeviceInfo) -> Self {
        let nvrtc = library::nvrtc();
        let target = match &nvrtc {
            Ok(nvrtc) => target_for(device.compute_capability, &nvrtc.architectures)
                .map_err(|why| format!("NVRTC {} {why}", crate::select::version(nvrtc.version))),
            Err(_) => Ok(Target::Cubin(architecture(device.compute_capability))),
        };
        Self {
            nvrtc,
            target,
            cache: KernelCache::new(cache),
            modules: Mutex::default(),
        }
    }

    /// NVRTC, or why there is none.
    pub(crate) fn nvrtc(&self) -> std::result::Result<&Nvrtc, &str> {
        self.nvrtc.as_ref().map_err(String::as_str)
    }

    /// What modules are compiled to, or why nothing can be.
    pub(crate) fn target(&self) -> std::result::Result<Target, &str> {
        self.target.as_ref().copied().map_err(String::as_str)
    }

    /// The cache.
    pub(crate) fn cache(&self) -> &KernelCache {
        &self.cache
    }

    /// The module of `source` on `ctx`: loaded already; or from the cache; or compiled by
    /// NVRTC, and put in the cache. A cached module the driver won't load is removed, and
    /// compiled again. A cache that can't be written is warned of, and the module is loaded
    /// all the same.
    pub(crate) fn module(
        &self,
        ctx: &Arc<CudaContext>,
        source: &KernelSource,
    ) -> Result<Arc<Module>> {
        let target = self.target().map_err(Error::hardware)?;
        let options = nvrtc::options(source, target);
        let key = cache::key(source, target, &options);
        let mut modules = self.modules.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(module) = modules.get(&key) {
            return Ok(module.clone());
        }
        let module = self.load_or_compile(ctx, source, target, &options, &key)?;
        modules.insert(key, module.clone());
        Ok(module)
    }

    fn load_or_compile(
        &self,
        ctx: &Arc<CudaContext>,
        source: &KernelSource,
        target: Target,
        options: &[String],
        key: &[u8; 32],
    ) -> Result<Arc<Module>> {
        let module = |module, origin| {
            Arc::new(Module {
                name: source.name,
                module,
                origin,
                target,
            })
        };
        if let Some(image) = self.cache.load(source.name, target, key) {
            match load(ctx, target, image) {
                Ok(loaded) => return Ok(module(loaded, Origin::Cached)),
                Err(e) => {
                    let path = self.cache.path(source.name, target, key);
                    tracing::warn!(
                        kernels = source.name, path = %path.display(), error = %e,
                        "the driver won't load the cached kernels: compiling them again"
                    );
                    self.cache.remove(source.name, target, key);
                }
            }
        }
        let nvrtc = self.nvrtc().map_err(|why| {
            Error::hardware(format!(
                "the {} kernels for {target} aren't in the kernel cache, and NVRTC can't \
                 compile them: {why}",
                source.name
            ))
        })?;
        let image = nvrtc::compile(nvrtc, source, target, options)?;
        if let Err(why) = self.cache.store(source.name, target, key, &image) {
            tracing::warn!(
                kernels = source.name, folder = %self.cache.folder().display(), error = %why,
                "the kernel cache can't be written: the kernels will be compiled at each start"
            );
        }
        let loaded = load(ctx, target, image).map_err(|e| {
            Error::hardware(format!(
                "CUDA won't load the {} kernels NVRTC compiled for {target}: {e}",
                source.name
            ))
        })?;
        Ok(module(loaded, Origin::Compiled))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cuda_or_skip;
    use crate::ops::SCALE;
    use std::path::PathBuf;

    #[test]
    fn a_device_gets_a_cubin_of_its_own_architecture_where_nvrtc_knows_it() {
        let cuda_13 = [75, 80, 86, 87, 89, 90, 100, 103, 110, 120, 121];
        assert_eq!(target_for((8, 6), &cuda_13), Ok(Target::Cubin(86)));
        assert_eq!(target_for((7, 5), &cuda_13), Ok(Target::Cubin(75)));
        assert_eq!(target_for((12, 1), &cuda_13), Ok(Target::Cubin(121)));
    }

    #[test]
    fn else_a_cubin_of_its_major_version_or_ptx_from_before_it() {
        assert_eq!(
            target_for((8, 9), &[75, 80, 86, 90]),
            Ok(Target::Cubin(86)),
            "8.6's machine code runs on 8.9"
        );
        assert_eq!(
            target_for((12, 0), &[75, 86, 90, 100]),
            Ok(Target::Ptx(100)),
            "a device newer than NVRTC knows"
        );
        assert_eq!(
            target_for((9, 0), &[86, 120]),
            Ok(Target::Ptx(86)),
            "not 12.0's"
        );
        let err = target_for((7, 5), &[80, 86]).unwrap_err();
        assert_eq!(
            err,
            "compiles for no architecture up to the device's, sm_75: it knows sm_80, sm_86"
        );
        assert!(
            target_for((8, 6), &[])
                .unwrap_err()
                .ends_with("it knows none")
        );
    }

    #[test]
    fn targets_name_their_architectures_as_nvrtc_does() {
        assert_eq!(Target::Cubin(86).to_string(), "sm_86");
        assert_eq!(Target::Ptx(90).to_string(), "compute_90");
        assert_eq!(
            (Target::Cubin(86).extension(), Target::Ptx(90).extension()),
            ("cubin", "ptx")
        );
        assert_eq!(architecture((12, 1)), 121);
        assert_eq!(Origin::Compiled.to_string(), "compiled by NVRTC");
        assert_eq!(Origin::Cached.to_string(), "read from the kernel cache");
    }

    /// A kernel cache of a test's own, emptied first and removed after.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join("tetera-compute-tests")
                .join(format!("{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            Self(path)
        }

        fn files(&self) -> Vec<PathBuf> {
            let Ok(entries) = std::fs::read_dir(&self.0) else {
                return Vec::new();
            };
            let mut files: Vec<PathBuf> = entries.map(|e| e.unwrap().path()).collect();
            files.sort();
            files
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn backend(cache: &Folder) -> crate::CudaBackend {
        crate::CudaBackend::new(0, &cache.0).unwrap()
    }

    #[test]
    fn a_kernel_is_compiled_once_then_read_from_the_cache() {
        let _gpu = cuda_or_skip!();
        let folder = Folder::new("compiled-once");
        let first = backend(&folder).module(&SCALE).unwrap();
        assert_eq!(first.origin(), Origin::Compiled);
        assert_eq!(first.name(), "scale");
        let files = folder.files();
        assert_eq!(files.len(), 1, "{files:?}");
        let file = files[0].file_name().unwrap().to_string_lossy().into_owned();
        let target = first.target();
        assert!(file.starts_with(&format!("scale-{target}-")), "{file}");
        assert!(
            file.ends_with(&format!(".{}", target.extension())),
            "{file}"
        );
        // A second start, as the service's next, finds it there.
        let again = backend(&folder).module(&SCALE).unwrap();
        assert_eq!(again.origin(), Origin::Cached);
        assert!(again.function("scale_offset_u16_f32").is_ok());
        assert!(format!("{again:?}").contains("Cached"));
    }

    #[test]
    fn a_damaged_cache_entry_is_removed_and_compiled_again() {
        let _gpu = cuda_or_skip!();
        let folder = Folder::new("damaged");
        backend(&folder).module(&SCALE).unwrap();
        let file = folder.files().remove(0);
        let mut bytes = std::fs::read(&file).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        std::fs::write(&file, &bytes).unwrap();
        let module = backend(&folder).module(&SCALE).unwrap();
        assert_eq!(module.origin(), Origin::Compiled, "its digest gave it away");
        assert_eq!(
            std::fs::read(&file).unwrap().len(),
            bytes.len(),
            "written again"
        );
        assert_ne!(std::fs::read(&file).unwrap(), bytes);
        std::fs::write(&file, b"TTRKRNL1").unwrap();
        assert_eq!(
            backend(&folder).module(&SCALE).unwrap().origin(),
            Origin::Compiled
        );
        assert_eq!(
            backend(&folder).module(&SCALE).unwrap().origin(),
            Origin::Cached
        );
    }

    #[test]
    fn a_cached_module_the_driver_refuses_is_removed_and_compiled_again() {
        let _gpu = cuda_or_skip!();
        let folder = Folder::new("refused");
        let gpu = backend(&folder);
        let target = gpu.target().unwrap();
        let key = cache::key(&SCALE, target, &nvrtc::options(&SCALE, target));
        let path = KernelCache::new(&folder.0).path(SCALE.name, target, &key);
        // Sound as an entry, its digest right, but no module: NUL-ended, so that the driver
        // reads it as PTX text, and refuses it.
        std::fs::create_dir_all(&folder.0).unwrap();
        std::fs::write(&path, cache::pack(target, b"not a module\0")).unwrap();
        let module = gpu.module(&SCALE).unwrap();
        assert_eq!(module.origin(), Origin::Compiled);
        let entry = std::fs::read(&path).unwrap();
        let code = cache::unpack(target, &entry).unwrap();
        assert!(code.starts_with(b"\x7fELF"), "the entry is the cubin now");
    }

    #[test]
    fn a_cache_that_cant_be_written_only_costs_a_compile_each_start() {
        let _gpu = cuda_or_skip!();
        let folder = Folder::new("unwritable");
        // A file where the folder should be: nothing can be written under it.
        std::fs::create_dir_all(folder.0.parent().unwrap()).unwrap();
        std::fs::write(&folder.0, b"in the way").unwrap();
        let module = backend(&folder).module(&SCALE).unwrap();
        assert_eq!(module.origin(), Origin::Compiled);
        assert_eq!(
            backend(&folder).module(&SCALE).unwrap().origin(),
            Origin::Compiled
        );
        std::fs::remove_file(&folder.0).unwrap();
    }

    #[test]
    fn a_change_to_a_source_a_header_or_an_option_compiles_it_anew() {
        let _gpu = cuda_or_skip!();
        let folder = Folder::new("changes");
        const SQUARE: &str = "#include \"square.cuh\"\n\
            extern \"C\" __global__ void square(float* x, unsigned int n) {\n\
                unsigned int i = blockIdx.x * blockDim.x + threadIdx.x;\n\
                if (i < n) x[i] = SQUARE(x[i]);\n\
            }\n";
        const HEADERS: &[Header] = &[Header {
            name: "square.cuh",
            source: "#define SQUARE(v) ((v) * (v))\n",
        }];
        const WITH_HEADER: KernelSource = KernelSource {
            name: "square",
            source: SQUARE,
            headers: HEADERS,
            options: &[],
        };
        let gpu = backend(&folder);
        let first = gpu.module(&WITH_HEADER).unwrap();
        assert_eq!(
            first.origin(),
            Origin::Compiled,
            "its header resolved by NVRTC"
        );
        assert!(first.function("square").is_ok());
        let other_header = KernelSource {
            headers: &[Header {
                name: "square.cuh",
                source: "#define SQUARE(v) ((v) * (v) * 1.0f)\n",
            }],
            ..WITH_HEADER
        };
        let with_option = KernelSource {
            options: &["-DUNUSED=1"],
            ..WITH_HEADER
        };
        for changed in [other_header, with_option] {
            let module = gpu.module(&changed).unwrap();
            assert_eq!(module.origin(), Origin::Compiled, "{changed:?}");
        }
        assert_eq!(folder.files().len(), 3);
        assert!(
            Arc::ptr_eq(&first, &gpu.module(&WITH_HEADER).unwrap()),
            "kept loaded"
        );
    }

    #[test]
    fn a_kernel_that_doesnt_compile_says_why_and_isnt_cached() {
        let _gpu = cuda_or_skip!();
        let folder = Folder::new("broken");
        let gpu = backend(&folder);
        let broken = KernelSource::new("broken", "extern \"C\" __global__ void f() { nonsense; }");
        let err = gpu.module(&broken).unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("couldn't compile the broken kernels for sm_"),
            "{text}"
        );
        assert!(
            text.contains("nonsense"),
            "the log names the problem: {text}"
        );
        assert_eq!(err.kind(), tetera_core::ErrorKind::Internal);
        assert!(folder.files().is_empty());
        let nul = KernelSource::new("nul", "extern \"C\" __global__ void f() {}\0");
        assert_eq!(
            gpu.module(&nul).unwrap_err().kind(),
            tetera_core::ErrorKind::InvalidArgument
        );
        let module = gpu.module(&SCALE).unwrap();
        let err = module.function("no_such_kernel").unwrap_err();
        assert!(
            err.to_string()
                .contains("no kernel `no_such_kernel` in the scale kernels"),
            "{err}"
        );
        assert!(module.function("bad\0name").is_err());
    }
}
