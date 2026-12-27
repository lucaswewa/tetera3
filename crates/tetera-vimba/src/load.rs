//! Loading Vimba X's C library, once `tetera-genicam`'s [`Search`] has found it (P0.05's
//! loader): by its full path, with `LOAD_WITH_ALTERED_SEARCH_PATH`, so that Windows finds the
//! DLLs it needs in its own folder and never in the current one; its functions by name; and
//! a DLL's file version, from its version resource.

#![allow(unsafe_code)]

use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use tetera_genicam::{SdkError, Search};

/// Vimba X's name, as its errors say it.
pub(crate) const SDK: &str = "Vimba X";

/// A library loaded, and where it was loaded from.
pub(crate) struct Library {
    library: libloading::Library,
    path: PathBuf,
}

impl Library {
    /// Finds Vimba X's C library as `var` says, in [`Search::vimba`]'s order, and loads it.
    pub(crate) fn vimba(var: &impl Fn(&str) -> Option<OsString>) -> Result<Library, SdkError> {
        let loaded = Search::vimba(var).load(var, open)?;
        Ok(Library {
            library: loaded.library,
            path: loaded.path,
        })
    }

    /// Where it was loaded from.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The function `name`.
    ///
    /// # Safety
    ///
    /// `F` must be the function's type, as the SDK's header declares it.
    pub(crate) unsafe fn function<F: Copy>(&self, name: &'static str) -> Result<F, SdkError> {
        // SAFETY: the caller gives the function's type. The pointer copied out stays valid
        // while the library is loaded, and `VimbaX` keeps its library with its functions.
        let function = unsafe { self.library.get::<F>(name) };
        function
            .map(|function| *function)
            .map_err(|error| SdkError::Unusable {
                sdk: SDK,
                path: self.path.clone(),
                reason: format!("it has no `{name}`: {error}"),
            })
    }
}

/// Loads the library at `path`, a full path, searching its own folder for the libraries it
/// needs; or says why it can't, as Windows does.
pub(crate) fn open(path: &Path) -> Result<libloading::Library, String> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    // SAFETY: loading runs the library's initialisers. It's the SDK's own library, where its
    // installer put it, where PATH has it or where the user said, and it's made to be loaded
    // by programs this way. The path is absolute, as the flag needs.
    let loaded =
        unsafe { Library::load_with_flags(path.as_os_str(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    loaded.map(Into::into).map_err(|error| {
        // libloading's error names the call; its source, Windows' reason.
        match std::error::Error::source(&error) {
            Some(source) => format!("{error}: {source}"),
            None => error.to_string(),
        }
    })
}

/// `text` as a wide string, ended by a null, for Windows' functions.
pub(crate) fn wide(text: &OsStr) -> Vec<u16> {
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

/// The file version a DLL's version resource gives, such as `1.3.2.11274`, where it has one.
pub fn file_version(path: &Path) -> Option<String> {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
    // SAFETY: version.dll is Windows' own, loaded from System32 alone.
    let library = unsafe { Library::load_with_flags("version.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) };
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

    /// A folder of its own under the system's temporary folder, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path =
                std::env::temp_dir().join(format!("tetera-vimba-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).expect("a scratch folder");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn without_vimba_x_the_error_says_where_it_looked_and_how_to_get_it() {
        let scratch = Scratch::new("no-vimba");
        let home = scratch.0.join("Vimba X");
        let var = |name: &str| (name == "VIMBA_X_HOME").then(|| home.clone().into_os_string());
        let Err(error) = Library::vimba(&var) else {
            panic!("loaded");
        };
        let message = error.to_string();
        let looked = format!(
            "isn't at {} (VIMBA_X_HOME)",
            home.join(r"api\bin\VmbC.dll").display()
        );
        assert!(message.starts_with("Vimba X isn't installed"), "{message}");
        assert!(message.contains(&looked), "{message}");
        assert!(message.contains("set TETERA_VIMBA_LIBRARY"), "{message}");
    }

    #[test]
    fn a_file_that_isnt_a_library_is_unusable_and_windows_says_why() {
        let scratch = Scratch::new("unusable");
        let path = scratch.0.join("VmbC.dll");
        std::fs::write(&path, "not a library").expect("written");
        let var = |name: &str| (name == "TETERA_VIMBA_LIBRARY").then(|| path.clone().into());
        let Err(error) = Library::vimba(&var) else {
            panic!("loaded");
        };
        let SdkError::Unusable {
            sdk,
            path: at,
            reason,
        } = &error
        else {
            panic!("{error}");
        };
        assert_eq!((*sdk, at), (SDK, &path));
        // Windows' own reason comes after libloading's.
        assert!(reason.contains("LoadLibraryExW"), "{reason}");
        assert!(reason.contains(": "), "{reason}");
    }

    #[test]
    fn a_dlls_version_is_its_resources_and_a_file_without_one_has_none() {
        let system = std::env::var_os("SystemRoot").expect("Windows has a SystemRoot");
        let kernel = PathBuf::from(system).join(r"System32\kernel32.dll");
        let version = file_version(&kernel).expect("kernel32.dll has a version");
        assert_eq!(version.split('.').count(), 4, "{version}");
        assert!(
            version.split('.').all(|n| n.parse::<u16>().is_ok()),
            "{version}"
        );
        let scratch = Scratch::new("version");
        let text = scratch.0.join("a.txt");
        std::fs::write(&text, "no resource").expect("written");
        assert_eq!(file_version(&text), None);
        assert_eq!(wide(OsStr::new("ab")), [97, 98, 0]);
    }
}
