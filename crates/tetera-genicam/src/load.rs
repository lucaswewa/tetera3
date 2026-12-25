//! Finding an SDK's C library on Windows, and the errors an SDK gives (P0.05's loader).
//!
//! The variable that names the library, `TETERA_PYLON_LIBRARY` or `TETERA_VIMBA_LIBRARY`,
//! replaces the search. Without it, each SDK looks in its own places, from its own variable
//! and then its folder under `ProgramW6432`, and then in each folder on `PATH`. The library is
//! loaded by its full path, so that Windows finds the DLLs it needs in its own folder, and
//! never from the current folder.
//!
//! This crate holds no unsafe code, so it finds the library and leaves the loading to the
//! vendor's crate: [`Search::load`] calls the `open` it is given with each path that holds
//! a file, which `tetera-pylon` and `tetera-vimba` write with `libloading` and
//! `LOAD_WITH_ALTERED_SEARCH_PATH`.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use tetera_core::{Error, ErrorKind};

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
    /// The variable it comes from: the library's own, the SDK's folder, `ProgramW6432`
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
                if places.is_empty() {
                    write!(
                        f,
                        "{sdk} isn't installed: no variable names a folder to look for \
                         {library} in"
                    )?;
                } else {
                    write!(
                        f,
                        "{sdk} isn't installed: {library} isn't {}",
                        places.join(", nor ")
                    )?;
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
                if detail.is_empty() {
                    Ok(())
                } else {
                    write!(f, ": {detail}")
                }
            }
        }
    }
}

impl std::error::Error for SdkError {}

impl From<SdkError> for Error {
    /// A missing SDK, or one without its simulated cameras, isn't found; an SDK that can't
    /// be used, or a call that failed, is the hardware's fault.
    fn from(error: SdkError) -> Self {
        let kind = match error {
            SdkError::NotInstalled { .. } | SdkError::NoSimulator { .. } => ErrorKind::NotFound,
            SdkError::Unusable { .. } | SdkError::Failed { .. } => ErrorKind::Hardware,
        };
        Error::new(kind, error.to_string()).with_source(error)
    }
}

/// Where an SDK's C library is looked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    /// The SDK, as its errors name it.
    pub sdk: &'static str,
    /// Its file name.
    pub library: &'static str,
    /// The variable that names the library, in place of the search.
    pub variable: &'static str,
    /// Where to get it.
    pub install: &'static str,
    /// The SDK's own places, before `PATH`'s folders.
    pub places: Vec<Place>,
}

/// An SDK's library, loaded, and where it is.
#[derive(Debug)]
pub struct Loaded<L> {
    /// The library, as the vendor's `open` gave it.
    pub library: L,
    /// Where it was loaded from.
    pub path: PathBuf,
    /// The SDK.
    pub sdk: &'static str,
}

/// pylon's C library's file name.
pub const PYLON_LIBRARY: &str = "PylonC_v10.dll";
/// The variable that names pylon's C library, in place of the search.
pub const PYLON_VARIABLE: &str = "TETERA_PYLON_LIBRARY";
/// Vimba X's C library's file name.
pub const VIMBA_LIBRARY: &str = "VmbC.dll";
/// The variable that names Vimba X's C library, in place of the search.
pub const VIMBA_VARIABLE: &str = "TETERA_VIMBA_LIBRARY";

/// The 64-bit programs' folder: `ProgramW6432`, which 32- and 64-bit processes both have,
/// or `ProgramFiles` where it isn't set, and what named it.
fn programs(var: &impl Fn(&str) -> Option<OsString>) -> Option<(PathBuf, &'static str)> {
    (folder(var, "ProgramW6432").map(|path| (path, "ProgramW6432")))
        .or_else(|| folder(var, "ProgramFiles").map(|path| (path, "ProgramFiles")))
}

impl Search {
    /// Where pylon's C library is looked for: `Runtime\x64` in pylon's folder, which
    /// `PYLON_DEV_DIR`'s parent is, then in `Basler\pylon` under the programs' folder.
    pub fn pylon(var: &impl Fn(&str) -> Option<OsString>) -> Search {
        let runtime = |pylon: &Path| pylon.join("Runtime").join("x64").join(PYLON_LIBRARY);
        let mut places = Vec::new();
        // PYLON_DEV_DIR is the `Development` folder in pylon's.
        let development = folder(var, "PYLON_DEV_DIR");
        if let Some(pylon) = development.as_deref().and_then(Path::parent) {
            let path = runtime(pylon);
            places.push(Place {
                path,
                from: "PYLON_DEV_DIR",
            });
        }
        if let Some((programs, from)) = programs(var) {
            let path = runtime(&programs.join("Basler").join("pylon"));
            places.push(Place { path, from });
        }
        Search {
            sdk: "pylon",
            library: PYLON_LIBRARY,
            variable: PYLON_VARIABLE,
            install: "https://www.baslerweb.com/pylon",
            places,
        }
    }

    /// Where Vimba X's C library is looked for: `api\bin` in `VIMBA_X_HOME`, then in
    /// `Allied Vision\Vimba X` under the programs' folder.
    pub fn vimba(var: &impl Fn(&str) -> Option<OsString>) -> Search {
        let bin = |home: &Path| home.join("api").join("bin").join(VIMBA_LIBRARY);
        let mut places = Vec::new();
        if let Some(home) = folder(var, "VIMBA_X_HOME") {
            let path = bin(&home);
            places.push(Place {
                path,
                from: "VIMBA_X_HOME",
            });
        }
        if let Some((programs, from)) = programs(var) {
            let path = bin(&programs.join("Allied Vision").join("Vimba X"));
            places.push(Place { path, from });
        }
        Search {
            sdk: "Vimba X",
            library: VIMBA_LIBRARY,
            variable: VIMBA_VARIABLE,
            install: "https://www.alliedvision.com/en/products/software/vimba-x-sdk/",
            places,
        }
    }

    /// Every place to look, in order: the path `var(variable)` gives alone, or else the
    /// SDK's own places, then each folder on `PATH`. A relative folder on `PATH` is
    /// skipped, as a library is never loaded from the current folder; a place named twice
    /// is looked at once, as Windows' paths ignore case and a trailing `\`.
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

    /// Loads the library from the first place that holds a file, with `open`, which gives
    /// the library or why it can't be loaded: a file that doesn't load is
    /// [`SdkError::Unusable`], and the search ends there. [`SdkError::NotInstalled`],
    /// naming every place, if none holds one.
    pub fn load<L>(
        self,
        var: &impl Fn(&str) -> Option<OsString>,
        open: impl FnOnce(&Path) -> Result<L, String>,
    ) -> Result<Loaded<L>, SdkError> {
        let places = self.places(var);
        if let Some(place) = places.iter().find(|place| place.path.is_file()) {
            let (path, sdk) = (place.path.clone(), self.sdk);
            return match open(&path) {
                Ok(library) => Ok(Loaded { library, path, sdk }),
                Err(reason) => Err(SdkError::Unusable { sdk, path, reason }),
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

/// Held while an SDK starts or stops. Started at the same moment on two threads, pylon
/// and Vimba X can miss each other's cameras, where Vimba X loads pylon's GenTL producers.
pub fn one_at_a_time() -> MutexGuard<'static, ()> {
    static STARTING: Mutex<()> = Mutex::new(());
    STARTING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The folder `var(name)` names, if it's set.
pub fn folder(var: &impl Fn(&str) -> Option<OsString>, name: &str) -> Option<PathBuf> {
    var(name).filter(|path| !path.is_empty()).map(PathBuf::from)
}

/// The process's variable `name`, as [`Search`] reads it.
pub fn env(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own under the system's temporary folder, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path =
                std::env::temp_dir().join(format!("tetera-genicam-{name}-{}", std::process::id()));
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

    fn never(_: &Path) -> Result<(), String> {
        panic!("nothing to load")
    }

    #[test]
    fn a_missing_library_says_where_it_was_looked_for_and_what_to_do() {
        let scratch = Scratch::new("missing");
        let own = scratch.0.join("own").join("an-sdk.dll");
        let (a, b) = (scratch.0.join("a"), scratch.0.join("b"));
        let path = std::env::join_paths([&a, Path::new("relative"), &b]).expect("a PATH");
        let var = |name: &str| (name == "PATH").then(|| path.clone());
        let Err(error) = search(vec![named(&own, "AN_SDK_HOME")]).load(&var, never) else {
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
        let error = Error::from(error);
        assert_eq!(error.kind(), ErrorKind::NotFound, "{error}");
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
        let Err(SdkError::NotInstalled { tried, .. }) = search(own).load(&var, never) else {
            panic!("loaded");
        };
        assert_eq!(tried, [named(&given, "AN_SDK_LIBRARY")]);
    }

    #[test]
    fn a_place_named_twice_is_looked_at_once() {
        let own = vec![
            named(Path::new(r"C:\SDK\bin\an-sdk.dll"), "AN_SDK_HOME"),
            named(Path::new(r"c:\sdk\BIN\an-sdk.dll"), "ProgramW6432"),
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
    fn the_first_file_is_loaded_and_one_that_doesnt_load_is_unusable() {
        let scratch = Scratch::new("found");
        let (missing, there) = (scratch.0.join("a.dll"), scratch.0.join("b.dll"));
        std::fs::write(&there, "not a library").expect("written");
        let places = vec![
            named(&missing, "AN_SDK_HOME"),
            named(&there, "ProgramW6432"),
        ];
        let loaded = search(places.clone())
            .load(&|_: &str| None, |path| Ok(path.to_path_buf()))
            .expect("loaded");
        assert_eq!(
            (loaded.library, loaded.path),
            (there.clone(), there.clone())
        );
        let refused = search(places).load(&|_: &str| None, |_| Err::<(), _>("not a DLL".into()));
        let Err(error) = refused else {
            panic!("loaded");
        };
        assert_eq!(
            error,
            SdkError::Unusable {
                sdk: "an SDK",
                path: there.clone(),
                reason: "not a DLL".into()
            }
        );
        assert!(error.to_string().starts_with("an SDK at "), "{error}");
        assert_eq!(Error::from(error).kind(), ErrorKind::Hardware);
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
        let error = Error::from(error);
        assert_eq!(error.kind(), ErrorKind::Hardware);
    }

    #[test]
    fn each_sdk_looks_in_its_own_folders_in_p0_05s_order() {
        let var = |name: &str| match name {
            "PYLON_DEV_DIR" => Some(OsString::from(r"D:\pylon\Development")),
            "VIMBA_X_HOME" => Some(OsString::from(r"D:\Vimba X")),
            "ProgramW6432" => Some(OsString::from(r"C:\Program Files")),
            "ProgramFiles" => Some(OsString::from(r"C:\Program Files (x86)")),
            "PATH" => Some(OsString::from(r"C:\bin")),
            _ => None,
        };
        let pylon = Search::pylon(&var).places(&var);
        let paths: Vec<_> = pylon.iter().map(|p| (p.path.clone(), p.from)).collect();
        assert_eq!(
            paths,
            [
                (
                    PathBuf::from(r"D:\pylon\Runtime\x64\PylonC_v10.dll"),
                    "PYLON_DEV_DIR"
                ),
                (
                    PathBuf::from(r"C:\Program Files\Basler\pylon\Runtime\x64\PylonC_v10.dll"),
                    "ProgramW6432"
                ),
                (PathBuf::from(r"C:\bin\PylonC_v10.dll"), "PATH"),
            ]
        );
        let vimba = Search::vimba(&var).places(&var);
        assert_eq!(
            vimba[1].path,
            PathBuf::from(r"C:\Program Files\Allied Vision\Vimba X\api\bin\VmbC.dll")
        );
        assert_eq!(vimba[0].from, "VIMBA_X_HOME");
        // Without ProgramW6432, ProgramFiles.
        let older = |name: &str| (name == "ProgramFiles").then(|| OsString::from(r"C:\P"));
        let places = Search::vimba(&older).places(&older);
        assert_eq!(places[0].from, "ProgramFiles");
        let given = |name: &str| (name == VIMBA_VARIABLE).then(|| OsString::from(r"E:\VmbC.dll"));
        let places = Search::vimba(&given).places(&given);
        assert_eq!(places, [named(Path::new(r"E:\VmbC.dll"), VIMBA_VARIABLE)]);
        drop(one_at_a_time());
        assert!(env("TETERA_GENICAM_NO_SUCH_VARIABLE").is_none());
    }
}
