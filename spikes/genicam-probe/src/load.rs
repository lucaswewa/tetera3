//! Finding and loading an SDK's C library on Windows, and the errors an SDK gives.
//!
//! Each SDK looks in its own places first (pylon's `Runtime\x64`, Vimba X's `api\bin`),
//! then in each folder on `PATH`. A variable such as `TETERA_PYLON_LIBRARY` names the
//! library in place of the search. A library is loaded by its full path, so that Windows
//! finds the DLLs it needs in its own folder, and never from the current folder.

#![allow(unsafe_code)]

use std::ffi::{OsStr, OsString, c_void};
use std::fmt;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Why an SDK can't be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SdkError {
    /// It isn't installed: its library is in none of the places looked.
    NotInstalled {
        /// The SDK.
        sdk: &'static str,
        /// Its library's file name, such as `PylonC_v10.dll`.
        library: &'static str,
        /// Where it was looked for, in order.
        tried: Vec<Place>,
        /// The variable that names its library, in place of the search.
        variable: &'static str,
        /// Where to get it.
        install: &'static str,
    },
    /// Its library is there, but can't be loaded, or lacks a function.
    Unusable {
        /// The SDK.
        sdk: &'static str,
        /// Its library.
        path: PathBuf,
        /// Why.
        reason: String,
    },
    /// Its simulated cameras are off.
    NoSimulator {
        /// The SDK.
        sdk: &'static str,
        /// How to turn them on.
        how: String,
    },
    /// One of its functions returned an error.
    Failed {
        /// The SDK.
        sdk: &'static str,
        /// The function.
        function: &'static str,
        /// Its error code.
        code: i32,
        /// What the SDK said of it, if anything.
        detail: String,
    },
}

/// A place a library is looked for, and what named it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The library's full path there.
    pub path: PathBuf,
    /// The variable it comes from: the library's own, the SDK's folder, `ProgramFiles`
    /// or `PATH`.
    pub from: &'static str,
}

impl fmt::Display for SdkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SdkError::NotInstalled {
                sdk,
                library,
                tried,
                variable,
                install,
            } => {
                let mut places: Vec<String> = (tried.iter())
                    .filter(|place| place.from != "PATH")
                    .map(|place| format!("at {} ({})", place.path.display(), place.from))
                    .collect();
                let on_path = tried.iter().filter(|place| place.from == "PATH").count();
                if on_path > 0 {
                    places.push(format!("in any of the {on_path} folders on PATH"));
                }
                match places.is_empty() {
                    true => write!(
                        f,
                        "{sdk} isn't installed: no variable names a folder to look for \
                         {library} in"
                    )?,
                    false => write!(
                        f,
                        "{sdk} isn't installed: {library} isn't {}",
                        places.join(", nor ")
                    )?,
                }
                write!(
                    f,
                    ". Install it from {install}, or set {variable} to the DLL's path"
                )
            }
            SdkError::Unusable { sdk, path, reason } => {
                write!(f, "{sdk} at {} can't be used: {reason}", path.display())
            }
            SdkError::NoSimulator { sdk, how } => {
                write!(f, "{sdk}'s simulated cameras are off: {how}")
            }
            SdkError::Failed {
                sdk,
                function,
                code,
                detail,
            } => {
                write!(
                    f,
                    "{sdk}'s {function} failed with error {code} ({code:#010x})"
                )?;
                match detail.is_empty() {
                    true => Ok(()),
                    false => write!(f, ": {detail}"),
                }
            }
        }
    }
}

impl std::error::Error for SdkError {}

/// Where an SDK's C library is looked for.
pub(crate) struct Search {
    pub sdk: &'static str,
    /// Its file name.
    pub library: &'static str,
    /// The variable that names the library, in place of the search.
    pub variable: &'static str,
    pub install: &'static str,
    /// The SDK's own places, before `PATH`'s folders.
    pub places: Vec<Place>,
}

/// An SDK's loaded library, and where it is.
pub(crate) struct Loaded {
    pub library: libloading::Library,
    pub path: PathBuf,
    pub sdk: &'static str,
}

impl Search {
    /// Every place to look, in order: the path `var(variable)` gives alone, or else the
    /// SDK's own places, then each folder on `PATH`. A relative folder on `PATH` is
    /// skipped, as a library is never loaded from the current folder; a place named twice
    /// is looked at once.
    pub fn places(&self, var: &impl Fn(&str) -> Option<OsString>) -> Vec<Place> {
        if let Some(path) = var(self.variable).filter(|path| !path.is_empty()) {
            let path = PathBuf::from(path);
            return vec![Place {
                path,
                from: self.variable,
            }];
        }
        let path = var("PATH").unwrap_or_default();
        let on_path = std::env::split_paths(&path)
            .filter(|folder| folder.is_absolute())
            .map(|folder| Place {
                path: folder.join(self.library),
                from: "PATH",
            });
        let mut places: Vec<Place> = Vec::new();
        for place in self.places.iter().cloned().chain(on_path) {
            let key = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
            if !places
                .iter()
                .any(|seen| key(&seen.path) == key(&place.path))
            {
                places.push(place);
            }
        }
        places
    }

    /// Loads the library from the first place that has it.
    pub fn load(self, var: &impl Fn(&str) -> Option<OsString>) -> Result<Loaded, SdkError> {
        let places = self.places(var);
        for place in &places {
            if !place.path.is_file() {
                continue;
            }
            let path = place.path.clone();
            let sdk = self.sdk;
            return match open(&path) {
                Ok(library) => Ok(Loaded { library, path, sdk }),
                Err(error) => {
                    // libloading's error names the call; its source, Windows' reason.
                    let reason = match std::error::Error::source(&error) {
                        Some(source) => format!("{error}: {source}"),
                        None => error.to_string(),
                    };
                    Err(SdkError::Unusable { sdk, path, reason })
                }
            };
        }
        Err(SdkError::NotInstalled {
            sdk: self.sdk,
            library: self.library,
            tried: places,
            variable: self.variable,
            install: self.install,
        })
    }
}

/// Loads the library at `path`, a full path, searching its own folder for the libraries
/// it needs.
fn open(path: &Path) -> Result<libloading::Library, libloading::Error> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    // SAFETY: loading runs the library's initialisers. It's the SDK's own library, where
    // its installer put it, where PATH has it or where the user said, and it's made to be
    // loaded by programs this way. The path is absolute, as the flag needs.
    unsafe { Library::load_with_flags(path.as_os_str(), LOAD_WITH_ALTERED_SEARCH_PATH) }
        .map(Into::into)
}

impl Loaded {
    /// The function `name`.
    ///
    /// # Safety
    ///
    /// `F` must be the function's type, as the SDK's header declares it.
    pub unsafe fn function<F: Copy>(&self, name: &'static str) -> Result<F, SdkError> {
        // SAFETY: the caller gives the function's type. The pointer copied out stays
        // valid while the library is loaded, and each SDK's struct keeps its library with
        // its functions.
        let function = unsafe { self.library.get::<F>(name) };
        function
            .map(|function| *function)
            .map_err(|error| SdkError::Unusable {
                sdk: self.sdk,
                path: self.path.clone(),
                reason: format!("it has no `{name}`: {error}"),
            })
    }
}

/// Held while an SDK starts or stops. Started at the same moment on two threads, pylon
/// and Vimba X can miss each other's cameras, where Vimba X loads pylon's GenTL producers.
pub(crate) fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    STARTING.lock().unwrap_or_else(|error| error.into_inner())
}

/// The folder `var(name)` names, if it's set.
pub(crate) fn folder(var: &impl Fn(&str) -> Option<OsString>, name: &str) -> Option<PathBuf> {
    var(name).filter(|path| !path.is_empty()).map(PathBuf::from)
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

/// The file version a DLL's version resource gives, such as `10.1.4.1565`, where it has
/// one. pylon's C API has no function that gives its version, so this is its version.
pub fn file_version(path: &Path) -> Option<String> {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
    // SAFETY: version.dll is Windows' own, loaded from System32 alone.
    let library = unsafe { Library::load_with_flags("version.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) };
    let library = library.ok()?;
    // SAFETY: the three types are the functions' in Windows' `winver.h`, with DWORD a
    // u32, BOOL an i32 and the strings wide.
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
    // SAFETY: the query found the block, inside `data`, of at least the struct's size;
    // it's read unaligned, as a resource's alignment isn't promised.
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
pub(crate) use tests::Scratch;

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own under the system's temporary folder, removed when dropped.
    pub(crate) struct Scratch(pub PathBuf);

    impl Scratch {
        pub fn new(name: &str) -> Scratch {
            let path =
                std::env::temp_dir().join(format!("genicam-probe-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).expect("a scratch folder");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn search(places: Vec<Place>) -> Search {
        Search {
            sdk: "an SDK",
            library: "an-sdk.dll",
            variable: "AN_SDK_LIBRARY",
            install: "its maker",
            places,
        }
    }

    fn named(path: &Path, from: &'static str) -> Place {
        let path = path.to_path_buf();
        Place { path, from }
    }

    #[test]
    fn a_missing_library_says_where_it_was_looked_for_and_what_to_do() {
        let scratch = Scratch::new("missing");
        let own = scratch.0.join("own").join("an-sdk.dll");
        let (a, b) = (scratch.0.join("a"), scratch.0.join("b"));
        let path = std::env::join_paths([&a, Path::new("relative"), &b]).expect("a PATH");
        let var = |name: &str| (name == "PATH").then(|| path.clone());
        let Err(error) = search(vec![named(&own, "AN_SDK_HOME")]).load(&var) else {
            panic!("loaded");
        };
        let tried = vec![
            named(&own, "AN_SDK_HOME"),
            named(&a.join("an-sdk.dll"), "PATH"),
            named(&b.join("an-sdk.dll"), "PATH"),
        ];
        assert_eq!(
            error,
            SdkError::NotInstalled {
                sdk: "an SDK",
                library: "an-sdk.dll",
                tried,
                variable: "AN_SDK_LIBRARY",
                install: "its maker",
            }
        );
        let message = error.to_string();
        let at = format!("an-sdk.dll isn't at {} (AN_SDK_HOME)", own.display());
        assert!(message.starts_with("an SDK isn't installed: "), "{message}");
        assert!(message.contains(&at), "{message}");
        assert!(
            message.contains("nor in any of the 2 folders on PATH"),
            "{message}"
        );
        assert!(message.contains("Install it from its maker"), "{message}");
        assert!(
            message.ends_with("set AN_SDK_LIBRARY to the DLL's path"),
            "{message}"
        );
    }

    #[test]
    fn the_variable_replaces_the_search() {
        let scratch = Scratch::new("given");
        let given = scratch.0.join("given.dll");
        let var = |name: &str| match name {
            "AN_SDK_LIBRARY" => Some(given.clone().into_os_string()),
            "PATH" => Some(OsString::from(r"C:\Windows")),
            _ => None,
        };
        let own = vec![named(Path::new(r"C:\own\an-sdk.dll"), "AN_SDK_HOME")];
        let Err(SdkError::NotInstalled { tried, .. }) = search(own).load(&var) else {
            panic!("loaded");
        };
        assert_eq!(tried, [named(&given, "AN_SDK_LIBRARY")]);
    }

    #[test]
    fn a_place_named_twice_is_looked_at_once() {
        let own = vec![
            named(Path::new(r"C:\SDK\bin\an-sdk.dll"), "AN_SDK_HOME"),
            named(Path::new(r"c:\sdk\BIN\an-sdk.dll"), "ProgramFiles"),
        ];
        let var = |name: &str| (name == "PATH").then(|| OsString::from(r"C:\SDK\bin\;D:\x"));
        let places = search(own).places(&var);
        let paths: Vec<_> = places.iter().map(|p| (p.path.clone(), p.from)).collect();
        assert_eq!(
            paths,
            [
                (PathBuf::from(r"C:\SDK\bin\an-sdk.dll"), "AN_SDK_HOME"),
                (PathBuf::from(r"D:\x\an-sdk.dll"), "PATH"),
            ]
        );
    }

    #[test]
    fn a_file_that_isnt_a_library_is_unusable() {
        let scratch = Scratch::new("unusable");
        let path = scratch.0.join("an-sdk.dll");
        std::fs::write(&path, "not a library").expect("written");
        let place = named(&path, "AN_SDK_HOME");
        let Err(error) = search(vec![place]).load(&|_: &str| None) else {
            panic!("loaded");
        };
        assert!(
            matches!(&error, SdkError::Unusable { path: at, .. } if *at == path),
            "{error}"
        );
        assert!(error.to_string().starts_with("an SDK at "), "{error}");
    }

    #[test]
    fn a_failed_call_gives_its_code_and_what_the_sdk_said() {
        let error = SdkError::Failed {
            sdk: "pylon",
            function: "PylonInitialize",
            code: 0xC200_0001_u32 as i32,
            detail: "it said no".into(),
        };
        assert_eq!(
            error.to_string(),
            "pylon's PylonInitialize failed with error -1040187391 (0xc2000001): it said no"
        );
    }
}
