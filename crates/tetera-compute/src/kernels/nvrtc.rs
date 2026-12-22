//! NVRTC, called directly (ADR-0017): `cudarc`'s compile gives PTX alone, and Tetera
//! compiles a cubin for the device's own architecture, with the kernel's headers given to
//! NVRTC by name, for it to resolve each `#include`.

use super::{KernelSource, Target};
use crate::cuda::library::Nvrtc;
use cudarc::nvrtc::sys as rtc;
use std::ffi::{CString, c_char, c_int};
use tetera_core::{Error, Result};

/// Tetera's own options, before a kernel's. `--fmad=false`: a multiply and an add are
/// rounded each, as the source writes them and as a CPU twin computes them, unless the source
/// writes `fmaf`, and its twin `mul_add`. A kernel's own `--fmad` takes its place.
pub const DEFAULT_OPTIONS: &[&str] = &["--fmad=false"];

/// The options NVRTC is given for `source` and `target`: the architecture, Tetera's own and
/// the kernel's.
pub(crate) fn options(source: &KernelSource, target: Target) -> Vec<String> {
    let own_fmad = (source.options.iter()).any(|o| o.trim_start_matches('-').starts_with("fmad"));
    let defaults = (DEFAULT_OPTIONS.iter()).filter(|o| !(own_fmad && o.starts_with("--fmad")));
    std::iter::once(format!("--gpu-architecture={}", target.architecture()))
        .chain(defaults.map(|o| (*o).to_owned()))
        .chain(source.options.iter().map(|o| (*o).to_owned()))
        .collect()
}

/// `text` as a C string, for NVRTC, if it holds no NUL.
fn c_string(what: &str, text: &str) -> Result<CString> {
    CString::new(text).map_err(|_| Error::invalid_argument(format!("{what} holds a NUL byte")))
}

/// An NVRTC program, destroyed when it drops.
struct Program(rtc::nvrtcProgram);

impl Drop for Program {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the program is NVRTC's, made by nvrtcCreateProgram, and destroyed here once.
        let _ = unsafe { rtc::nvrtcDestroyProgram(&mut self.0) };
    }
}

impl Program {
    /// Its log: the compiler's errors and warnings.
    #[allow(unsafe_code)]
    fn log(&self) -> String {
        let mut size = 0usize;
        // SAFETY: the program is alive; NVRTC writes one size through the pointer.
        if unsafe { rtc::nvrtcGetProgramLogSize(self.0, &mut size) }
            != rtc::nvrtcResult::NVRTC_SUCCESS
        {
            return String::new();
        }
        let mut log = vec![0u8; size.max(1)];
        // SAFETY: the program is alive, and `log` has room for the `size` bytes it writes.
        if unsafe { rtc::nvrtcGetProgramLog(self.0, log.as_mut_ptr().cast()) }
            != rtc::nvrtcResult::NVRTC_SUCCESS
        {
            return String::new();
        }
        let text = log.split(|&b| b == 0).next().unwrap_or_default();
        String::from_utf8_lossy(text).trim().to_owned()
    }

    /// What it compiled to, by NVRTC's two calls for it: its size, then its bytes.
    #[allow(unsafe_code)]
    fn output(
        &self,
        what: &str,
        size_of: unsafe fn(rtc::nvrtcProgram, *mut usize) -> rtc::nvrtcResult,
        copy: unsafe fn(rtc::nvrtcProgram, *mut c_char) -> rtc::nvrtcResult,
    ) -> Result<Vec<u8>> {
        let mut size = 0usize;
        // SAFETY: the program is alive and compiled; NVRTC writes one size through the
        // pointer.
        let status = unsafe { size_of(self.0, &mut size) };
        check(status, what)?;
        let mut bytes = vec![0u8; size];
        if size > 0 {
            // SAFETY: as above, and `bytes` has room for the `size` bytes it writes.
            check(unsafe { copy(self.0, bytes.as_mut_ptr().cast()) }, what)?;
        }
        Ok(bytes)
    }
}

/// `status`, if it isn't NVRTC's success, as an error of `call`.
fn check(status: rtc::nvrtcResult, call: &str) -> Result<()> {
    match status {
        rtc::nvrtcResult::NVRTC_SUCCESS => Ok(()),
        other => Err(Error::internal(format!("NVRTC's {call}: {other:?}"))),
    }
}

/// `source` compiled by NVRTC for `target`, with `options`: a cubin, or PTX ending in a
/// NUL. A source that doesn't compile is an error with NVRTC's log.
#[allow(unsafe_code)]
pub(crate) fn compile(
    nvrtc: &Nvrtc,
    source: &KernelSource,
    target: Target,
    options: &[String],
) -> Result<Vec<u8>> {
    let name = source.name;
    let text = c_string(&format!("the {name} kernels' source"), source.source)?;
    let file = c_string(&format!("the {name} kernels' name"), &format!("{name}.cu"))?;
    let header = |h: &super::Header| {
        let what = format!("the {name} kernels' header {}", h.name);
        Ok((c_string(&what, h.source)?, c_string(&what, h.name)?))
    };
    let headers: Vec<(CString, CString)> =
        source.headers.iter().map(header).collect::<Result<_>>()?;
    let options: Vec<CString> = (options.iter())
        .map(|o| c_string(&format!("the {name} kernels' option {o:?}"), o))
        .collect::<Result<_>>()?;
    let header_texts: Vec<*const c_char> = headers.iter().map(|(t, _)| t.as_ptr()).collect();
    let header_names: Vec<*const c_char> = headers.iter().map(|(_, n)| n.as_ptr()).collect();
    let option_ptrs: Vec<*const c_char> = options.iter().map(|o| o.as_ptr()).collect();
    let count = |n: usize| c_int::try_from(n).map_err(|_| Error::invalid_argument("too many"));
    // NVRTC is loaded, and checked for every function called here, as `nvrtc` shows: so
    // `cudarc`'s load of each by name can't panic.
    let version = crate::select::version(nvrtc.version);

    let mut program: rtc::nvrtcProgram = std::ptr::null_mut();
    // SAFETY: each pointer is to a C string alive until the call returns; the two arrays of
    // headers are `headers.len()` long, as the count says; NVRTC writes the program through
    // `program`, and copies all it is given.
    let status = unsafe {
        rtc::nvrtcCreateProgram(
            &mut program,
            text.as_ptr(),
            file.as_ptr(),
            count(headers.len())?,
            header_texts.as_ptr(),
            header_names.as_ptr(),
        )
    };
    check(status, "nvrtcCreateProgram")?;
    let program = Program(program);
    // SAFETY: the program is alive; the options are `options.len()` C strings, alive until
    // the call returns.
    let status = unsafe {
        rtc::nvrtcCompileProgram(program.0, count(option_ptrs.len())?, option_ptrs.as_ptr())
    };
    if status != rtc::nvrtcResult::NVRTC_SUCCESS {
        return Err(Error::internal(format!(
            "NVRTC {version} couldn't compile the {name} kernels for {target} ({status:?}): {}",
            program.log()
        )));
    }
    let log = program.log();
    if !log.is_empty() {
        tracing::debug!(kernels = name, %target, %log, "NVRTC's warnings");
    }
    match target {
        Target::Cubin(_) => program.output("cubin", rtc::nvrtcGetCUBINSize, rtc::nvrtcGetCUBIN),
        Target::Ptx(_) => program.output("PTX", rtc::nvrtcGetPTXSize, rtc::nvrtcGetPTX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernels::KernelSource;

    #[test]
    fn the_architecture_comes_first_then_teteras_options_then_the_kernels() {
        let plain = KernelSource::new("plain", "");
        assert_eq!(
            options(&plain, Target::Cubin(86)),
            ["--gpu-architecture=sm_86", "--fmad=false"]
        );
        let own = KernelSource {
            options: &["-DTILE=16", "--fmad=true"],
            ..plain
        };
        assert_eq!(
            options(&own, Target::Ptx(90)),
            ["--gpu-architecture=compute_90", "-DTILE=16", "--fmad=true"],
            "the kernel's own --fmad takes Tetera's place"
        );
        let short = KernelSource {
            options: &["-fmad=true"],
            ..plain
        };
        assert_eq!(options(&short, Target::Cubin(75)).len(), 2);
    }

    #[test]
    fn text_with_a_nul_is_refused_before_nvrtc_sees_it() {
        let err = c_string("the source", "a\0b").unwrap_err();
        assert_eq!(err.to_string(), "the source holds a NUL byte");
        assert_eq!(err.kind(), tetera_core::ErrorKind::InvalidArgument);
        assert!(check(rtc::nvrtcResult::NVRTC_SUCCESS, "x").is_ok());
        let err = check(
            rtc::nvrtcResult::NVRTC_ERROR_COMPILATION,
            "nvrtcCompileProgram",
        );
        assert!(
            err.unwrap_err()
                .to_string()
                .contains("NVRTC_ERROR_COMPILATION")
        );
    }
}
