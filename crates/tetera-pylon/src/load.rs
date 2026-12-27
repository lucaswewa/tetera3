//! Loading pylon's C library, and reading its version: the half of P0.05's loader that
//! holds unsafe code. `tetera-genicam`'s [`Search`](tetera_genicam::Search) finds the
//! library; [`open`] loads it by its full path, so that Windows finds the DLLs it needs in
//! pylon's own folder, and never in the current folder.

#![allow(unsafe_code)]

use libloading::Library;
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use tetera_genicam::{Loaded, SdkError};

/// Loads the library at `path`, a full path, searching its own folder for the libraries it
/// needs; or Windows' reason it can't.
pub(crate) fn open(path: &Path) -> Result<Library, String> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library as Windows};
    // SAFETY: loading runs the library's initialisers. It's the SDK's own library, where
    // its installer put it, where PATH has it or where the user said, and it's made to be
    // loaded by programs this way. The path is absolute, as the flag needs.
    let loaded =
        unsafe { Windows::load_with_flags(path.as_os_str(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    loaded.map(Into::into).map_err(|error| reason(&error))
}

/// What libloading's `error` says: the call, then Windows' reason.
fn reason(error: &libloading::Error) -> String {
    match std::error::Error::source(error) {
        Some(source) => format!("{error}: {source}"),
        None => error.to_string(),
    }
}

/// The function `name` of `loaded`'s library.
///
/// # Safety
///
/// `F` must be the function's type, as the SDK's header declares it.
pub(crate) unsafe fn function<F: Copy>(
    loaded: &Loaded<Library>,
    name: &'static str,
) -> Result<F, SdkError> {
    // SAFETY: the caller gives the function's type. The pointer copied out stays valid while
    // the library is loaded, and `Pylon` keeps its library with its functions.
    let function = unsafe { loaded.library.get::<F>(name) };
    function
        .map(|function| *function)
        .map_err(|error| SdkError::Unusable {
            sdk: loaded.sdk,
            path: loaded.path.clone(),
            reason: format!("it has no `{name}`: {}", reason(&error)),
        })
}

/// `text` as a wide string, ended by a null, for Windows' functions.
fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// `VS_FIXEDFILEINFO`'s first four fields, as `version.dll` gives them.
#[repr(C)]
struct FixedFileInfo {
    signature: u32,
    struct_version: u32,
    file_version_ms: u32,
    file_version_ls: u32,
}

type SizeFn = unsafe extern "system" fn(*const u16, *mut u32) -> u32;
type InfoFn = unsafe extern "system" fn(*const u16, u32, u32, *mut c_void) -> i32;
type QueryFn =
    unsafe extern "system" fn(*const c_void, *const u16, *mut *mut c_void, *mut u32) -> i32;

/// The file version a DLL's version resource gives, such as `10.1.4.1565`, where it has one.
/// pylon's C API has no function that gives its version, so this is its version.
pub fn file_version(path: &Path) -> Option<String> {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library as Windows};
    // SAFETY: version.dll is Windows' own, loaded from System32 alone.
    let library = unsafe { Windows::load_with_flags("version.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) };
    let library = library.ok()?;
    // SAFETY: the three types are the functions' in Windows' `winver.h`, with DWORD a u32,
    // BOOL an i32 and the strings wide.
    let size: SizeFn = *unsafe { library.get::<SizeFn>("GetFileVersionInfoSizeW") }.ok()?;
    // SAFETY: as above.
    let info: InfoFn = *unsafe { library.get::<InfoFn>("GetFileVersionInfoW") }.ok()?;
    // SAFETY: as above.
    let query: QueryFn = *unsafe { library.get::<QueryFn>("VerQueryValueW") }.ok()?;
    let name = wide(path.as_os_str());
    let mut handle = 0;
    // SAFETY: `name` is a wide string ended by a null; `handle` a DWORD to write.
    let length = unsafe { size(name.as_ptr(), &mut handle) };
    if length == 0 {
        return None;
    }
    let mut data = vec![0u8; length as usize];
    // SAFETY: `data` holds `length` bytes, as the size asked for.
    let read = unsafe { info(name.as_ptr(), 0, length, data.as_mut_ptr().cast()) };
    if read == 0 {
        return None;
    }
    let (root, mut fixed, mut fixed_length) = (wide(OsStr::new("\\")), std::ptr::null_mut(), 0);
    // SAFETY: `data` is the version information just read; the root block is its
    // VS_FIXEDFILEINFO, which the query points into `data` for.
    let found = unsafe {
        query(
            data.as_ptr().cast(),
            root.as_ptr(),
            &mut fixed,
            &mut fixed_length,
        )
    };
    if found == 0 || (fixed_length as usize) < size_of::<FixedFileInfo>() || fixed.is_null() {
        return None;
    }
    // SAFETY: the query found the block, inside `data`, of at least the struct's size; it's
    // read unaligned, as a resource's alignment isn't promised.
    let fixed = unsafe { fixed.cast::<FixedFileInfo>().read_unaligned() };
    if fixed.signature != 0xFEEF_04BD {
        return None;
    }
    let (ms, ls) = (fixed.file_version_ms, fixed.file_version_ls);
    let _ = fixed.struct_version;
    Some(format!(
        "{}.{}.{}.{}",
        ms >> 16,
        ms & 0xffff,
        ls >> 16,
        ls & 0xffff
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_isnt_a_library_is_refused_with_windows_reason() {
        let folder = std::env::temp_dir().join(format!("tetera-pylon-load-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("PylonC_v10.dll");
        std::fs::write(&path, "not a library").unwrap();
        let refused = open(&path).err();
        let _ = std::fs::remove_dir_all(&folder);
        let reason = refused.expect("refused");
        assert!(reason.contains("LoadLibraryExW"), "{reason}");
    }

    #[test]
    fn windows_own_library_gives_its_version_and_a_file_without_one_none() {
        let system = std::env::var_os("SystemRoot").map(std::path::PathBuf::from);
        let kernel = system.map(|root| root.join("System32").join("kernel32.dll"));
        let version = kernel.as_deref().and_then(file_version);
        let version = version.expect("kernel32.dll has a version");
        assert_eq!(version.split('.').count(), 4, "{version}");
        assert!(version.split('.').all(|part| part.parse::<u32>().is_ok()));
        assert_eq!(file_version(Path::new(r"C:\no\such\library.dll")), None);
    }
}
