//! CUDA's DLLs, by their Windows names (ADR-0017): the driver, `nvcuda.dll`, which the
//! NVIDIA driver puts in `System32`; and NVRTC, `nvrtc64_130_0.dll`, which the CUDA
//! toolkit puts in its `bin\x64`, on the PATH.
//!
//! `cudarc` loads each by name at its first call into it, and panics if none of the names it
//! tries loads, or if a function is missing from the one that did. So each is loaded here
//! first, by the same names in the same order, and checked for the functions `cudarc` will
//! call first: a missing or wrong DLL is then an error that says so, never a panic. Each
//! stays loaded for the life of the process, as `cudarc` keeps its own.
//!
//! NVRTC not on the PATH is looked for in `CUDA_PATH`'s `bin\x64`, then its `bin`, and kept
//! loaded from there: Windows then gives `cudarc`'s load by name the DLL already loaded. Its
//! built-ins, `nvrtc-builtins64_135.dll` for 13.5, which it loads by name as it compiles,
//! are loaded from the same folder first, for the same reason: Windows would look for them on
//! the PATH, and not beside it.

use crate::select::{Driver, MIN_DRIVER_CUDA, version};
use cudarc::driver::sys as cu;
use cudarc::nvrtc::sys as rtc;
use libloading::Library;
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// NVRTC, as it loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nvrtc {
    /// The DLL that loaded, by name, or by its path when it was found in `CUDA_PATH`.
    pub library: String,
    /// Its version, major and minor: the toolkit's.
    pub version: (u32, u32),
    /// The architectures it compiles for, as compute capabilities written `86` for 8.6.
    pub architectures: Vec<u32>,
}

/// A DLL loaded, and the name or path it loaded by.
struct Loaded {
    library: Library,
    name: String,
    /// DLLs it loads by name itself, loaded first from its own folder, and kept with it.
    companions: Vec<Library>,
}

/// The names `cudarc` tries for the driver, in its order: `cuda`'s then `nvcuda`'s.
pub fn driver_names() -> Vec<String> {
    ["cuda", "nvcuda"]
        .iter()
        .flat_map(|stem| cudarc::get_lib_name_candidates(stem))
        .collect()
}

/// The names `cudarc` tries for NVRTC, in its order.
pub fn nvrtc_names() -> Vec<String> {
    cudarc::get_lib_name_candidates("nvrtc")
}

/// The first of `names` that loads, with the error of the last that didn't if none did.
#[allow(unsafe_code)]
fn first_that_loads(names: &[String]) -> Result<Loaded, String> {
    let mut last = String::from("no names to try");
    for name in names {
        // SAFETY: loading a DLL runs its initialisers. These are NVIDIA's, made to be loaded
        // this way, and `cudarc` loads them by the same names in the same way.
        match unsafe { Library::new(name) } {
            Ok(library) => {
                return Ok(Loaded {
                    library,
                    name: name.clone(),
                    companions: Vec::new(),
                });
            }
            Err(e) => last = format!("{name}: {e}"),
        }
    }
    Err(format!(
        "none of {} loads (the last, {last})",
        names.join(", ")
    ))
}

/// Whether `loaded` has each of `symbols`.
#[allow(unsafe_code)]
fn has_symbols(loaded: &Loaded, symbols: &[&str]) -> Result<(), String> {
    for symbol in symbols {
        // SAFETY: the symbol is only looked up, as an untyped pointer, and never called.
        let found = unsafe { loaded.library.get::<*const ()>(symbol.as_bytes()) };
        if found.is_err() {
            return Err(format!(
                "{} loads, but has no `{symbol}`: it isn't the DLL CUDA's is",
                loaded.name
            ));
        }
    }
    Ok(())
}

/// The driver's DLL, loaded once and kept, or why it won't load.
fn driver_library() -> Result<&'static Loaded, String> {
    static DRIVER: OnceLock<Result<Loaded, String>> = OnceLock::new();
    let loaded = DRIVER.get_or_init(|| {
        let loaded = first_that_loads(&driver_names())?;
        has_symbols(
            &loaded,
            &[
                "cuInit",
                "cuDriverGetVersion",
                "cuGetErrorString",
                "cuDeviceGetCount",
                "cuDeviceGet",
                "cuDeviceGetName",
                "cuDeviceTotalMem_v2",
                "cuDeviceGetAttribute",
                "cuDevicePrimaryCtxRetain",
                "cuCtxSetCurrent",
                "cuMemGetInfo_v2",
            ],
        )?;
        Ok(loaded)
    });
    loaded.as_ref().map_err(Clone::clone)
}

/// CUDA's driver: the DLL that loads, and the newest CUDA it runs. An error, never a
/// panic, without one.
#[allow(unsafe_code)]
pub fn driver() -> Result<Driver, String> {
    let loaded = driver_library()?;
    let mut encoded: c_int = 0;
    // SAFETY: the driver's DLL is loaded and has the function, as checked above, so
    // `cudarc`'s load of it can't panic; it writes one int through the pointer, which
    // points at `encoded`, alive for the whole call.
    let status = unsafe { cu::cuDriverGetVersion(&mut encoded) };
    if status != cu::CUresult::CUDA_SUCCESS {
        return Err(format!("{}: cuDriverGetVersion: {status:?}", loaded.name));
    }
    Ok(Driver {
        library: loaded.name.clone(),
        cuda: cuda_version(encoded),
    })
}

/// The driver, if it loads and runs CUDA 13 or later: what every other call into CUDA needs
/// first.
pub fn usable_driver() -> Result<Driver, String> {
    let driver = driver()?;
    if driver.cuda < MIN_DRIVER_CUDA {
        return Err(format!(
            "the driver runs CUDA up to {}, and Tetera needs {} or later",
            version(driver.cuda),
            version(MIN_DRIVER_CUDA)
        ));
    }
    Ok(driver)
}

/// A CUDA version as the driver gives it, `1000 × major + 10 × minor`, as major and minor.
pub fn cuda_version(encoded: c_int) -> (u32, u32) {
    let v = u32::try_from(encoded).unwrap_or(0);
    (v / 1_000, v % 1_000 / 10)
}

/// Where NVRTC may be, beyond the names Windows finds itself: `CUDA_PATH`'s `bin\x64`,
/// where CUDA 13 puts its DLLs, then its `bin`.
pub fn nvrtc_paths(cuda_path: Option<&Path>, names: &[String]) -> Vec<String> {
    let Some(root) = cuda_path else {
        return Vec::new();
    };
    let folders = [root.join("bin").join("x64"), root.join("bin")];
    (folders.iter())
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .map(|path: PathBuf| path.display().to_string())
        .collect()
}

/// NVRTC's DLL, loaded once and kept, or why it won't load.
fn nvrtc_library() -> Result<&'static Loaded, String> {
    static NVRTC: OnceLock<Result<Loaded, String>> = OnceLock::new();
    let loaded = NVRTC.get_or_init(|| {
        let names = nvrtc_names();
        let mut loaded = first_that_loads(&names).or_else(|by_name| {
            let cuda_path = std::env::var_os("CUDA_PATH").map(PathBuf::from);
            let paths = nvrtc_paths(cuda_path.as_deref(), &names);
            if paths.is_empty() {
                return Err(format!("{by_name}; and CUDA_PATH isn't set"));
            }
            // Loaded by its path, it is the DLL `cudarc`'s load by name is then given.
            first_that_loads(&paths)
                .map_err(|_| format!("{by_name}; nor is it in CUDA_PATH's bin\\x64 or bin"))
        })?;
        has_symbols(
            &loaded,
            &[
                "nvrtcVersion",
                "nvrtcGetNumSupportedArchs",
                "nvrtcGetSupportedArchs",
                "nvrtcCreateProgram",
                "nvrtcCompileProgram",
                "nvrtcDestroyProgram",
                "nvrtcGetProgramLogSize",
                "nvrtcGetProgramLog",
                "nvrtcGetCUBINSize",
                "nvrtcGetCUBIN",
                "nvrtcGetPTXSize",
                "nvrtcGetPTX",
            ],
        )?;
        if let Some(folder) = Path::new(&loaded.name).parent()
            && !folder.as_os_str().is_empty()
        {
            // Loaded by its path: its built-ins too, from its folder.
            let builtins = folder.join(builtins_name(own_version(&loaded)?));
            let builtins = first_that_loads(&[builtins.display().to_string()])?;
            loaded.companions.push(builtins.library);
        }
        Ok(loaded)
    });
    loaded.as_ref().map_err(Clone::clone)
}

/// The name of NVRTC's built-ins for its version: `nvrtc-builtins64_135.dll` for 13.5.
pub fn builtins_name((major, minor): (u32, u32)) -> String {
    format!("nvrtc-builtins64_{major}{minor}.dll")
}

/// The version of the NVRTC `loaded` is, asked of it directly, before `cudarc` has it.
#[allow(unsafe_code)]
fn own_version(loaded: &Loaded) -> Result<(u32, u32), String> {
    type Version = unsafe extern "C" fn(*mut c_int, *mut c_int) -> c_int;
    // SAFETY: `nvrtcVersion` is NVRTC's, of this signature: two pointers to ints it writes,
    // and a status, 0 for success.
    let function = unsafe { loaded.library.get::<Version>(b"nvrtcVersion") }
        .map_err(|e| format!("{}: nvrtcVersion: {e}", loaded.name))?;
    let (mut major, mut minor): (c_int, c_int) = (0, 0);
    // SAFETY: as above; both pointers are to ints alive for the call.
    let status = unsafe { function(&mut major, &mut minor) };
    if status != 0 {
        return Err(format!("{}: nvrtcVersion: status {status}", loaded.name));
    }
    let unsigned = |n: c_int| u32::try_from(n).unwrap_or(0);
    Ok((unsigned(major), unsigned(minor)))
}

/// NVRTC: the DLL that loads, its version and the architectures it compiles for. An error,
/// never a panic, without one.
#[allow(unsafe_code)]
pub fn nvrtc() -> Result<Nvrtc, String> {
    let loaded = nvrtc_library()?;
    let failed =
        |call: &str, status: rtc::nvrtcResult| format!("{}: {call}: {status:?}", loaded.name);
    let (mut major, mut minor): (c_int, c_int) = (0, 0);
    // SAFETY: NVRTC's DLL is loaded and has the function, as checked above; it writes two
    // ints through the pointers, which point at `major` and `minor`, alive for the call.
    let status = unsafe { rtc::nvrtcVersion(&mut major, &mut minor) };
    if status != rtc::nvrtcResult::NVRTC_SUCCESS {
        return Err(failed("nvrtcVersion", status));
    }
    let mut count: c_int = 0;
    // SAFETY: as above; it writes one int, through a pointer to `count`.
    let status = unsafe { rtc::nvrtcGetNumSupportedArchs(&mut count) };
    if status != rtc::nvrtcResult::NVRTC_SUCCESS {
        return Err(failed("nvrtcGetNumSupportedArchs", status));
    }
    let mut architectures: Vec<c_int> = vec![0; usize::try_from(count).unwrap_or(0)];
    if !architectures.is_empty() {
        // SAFETY: as above; it writes `count` ints, which `architectures` has room for.
        let status = unsafe { rtc::nvrtcGetSupportedArchs(architectures.as_mut_ptr()) };
        if status != rtc::nvrtcResult::NVRTC_SUCCESS {
            return Err(failed("nvrtcGetSupportedArchs", status));
        }
    }
    let unsigned = |n: c_int| u32::try_from(n).unwrap_or(0);
    let mut architectures: Vec<u32> = architectures.into_iter().map(unsigned).collect();
    architectures.sort_unstable();
    architectures.dedup();
    Ok(Nvrtc {
        library: loaded.name.clone(),
        version: (unsigned(major), unsigned(minor)),
        architectures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_are_windows_own_and_cudarcs_order() {
        let driver = driver_names();
        assert_eq!(
            driver[0], "cuda.dll",
            "`cuda`'s names come first, as cudarc has them"
        );
        assert!(driver.contains(&"nvcuda.dll".to_owned()), "{driver:?}");
        let nvrtc = nvrtc_names();
        assert!(
            nvrtc.contains(&"nvrtc64_130_0.dll".to_owned()),
            "CUDA 13's name for NVRTC: {nvrtc:?}"
        );
        assert!(
            nvrtc
                .iter()
                .all(|n| n.ends_with(".dll") || n.contains(".dll.")),
            "{nvrtc:?}"
        );
    }

    #[test]
    fn nvrtc_is_looked_for_in_cuda_paths_bin_x64_then_bin() {
        let names = ["nvrtc64_130_0.dll".to_owned()];
        let root = Path::new(r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v13.5");
        assert_eq!(
            nvrtc_paths(Some(root), &names),
            [
                r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v13.5\bin\x64\nvrtc64_130_0.dll",
                r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v13.5\bin\nvrtc64_130_0.dll",
            ]
        );
        assert!(nvrtc_paths(None, &names).is_empty());
        assert_eq!(builtins_name((13, 5)), "nvrtc-builtins64_135.dll");
    }

    #[test]
    fn a_missing_library_is_an_error_not_a_panic() {
        let err = first_that_loads(&["tetera-no-such-library.dll".to_owned()])
            .err()
            .unwrap();
        assert!(
            err.starts_with("none of tetera-no-such-library.dll loads"),
            "{err}"
        );
        assert!(first_that_loads(&[]).is_err());
    }

    #[test]
    fn a_dll_without_cudas_functions_is_refused() {
        // Windows' own kernel32.dll is always there, and is no CUDA driver.
        let loaded = first_that_loads(&["kernel32.dll".to_owned()]).unwrap();
        assert!(has_symbols(&loaded, &["GetTickCount64"]).is_ok());
        let err = has_symbols(&loaded, &["GetTickCount64", "cuInit"]).unwrap_err();
        assert_eq!(
            err,
            "kernel32.dll loads, but has no `cuInit`: it isn't the DLL CUDA's is"
        );
    }

    #[test]
    fn driver_versions_decode_as_cuda_writes_them() {
        assert_eq!(cuda_version(13_050), (13, 5));
        assert_eq!(cuda_version(12_040), (12, 4));
        assert_eq!(cuda_version(9_020), (9, 2));
        assert_eq!(cuda_version(13_000), (13, 0));
        assert_eq!(cuda_version(-1), (0, 0), "nonsense reads as no version");
    }

    #[test]
    fn the_driver_and_nvrtc_are_found_on_this_machine() {
        if !crate::select::cuda_tests_enabled() {
            eprintln!("skipped: set TETERA_CUDA=1 to run CUDA tests");
            return;
        }
        let driver = driver().unwrap();
        assert_eq!(driver.library, "nvcuda.dll");
        assert!(driver.cuda >= MIN_DRIVER_CUDA, "{driver:?}");
        assert_eq!(usable_driver().unwrap(), driver);
        let nvrtc = nvrtc().unwrap();
        assert!(nvrtc.library.ends_with("nvrtc64_130_0.dll"), "{nvrtc:?}");
        assert_eq!(nvrtc.version.0, 13, "{nvrtc:?}");
        assert!(nvrtc.architectures.contains(&86), "{nvrtc:?}");
        assert!(nvrtc.architectures.windows(2).all(|w| w[0] < w[1]));
    }
}
