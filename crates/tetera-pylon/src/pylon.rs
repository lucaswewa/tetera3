//! pylon's C library (PylonC), loaded: its functions, by name, as its headers declare them;
//! pylon initialised and terminated in pairs; its errors, with pylon's own message; and
//! whether its camera emulator is on.
//!
//! - **Where:** pylon's installer puts `PylonC_v10.dll` in `Runtime\x64`, beside the
//!   `Development` folder `PYLON_DEV_DIR` names, under `%ProgramFiles%\Basler\pylon`, and
//!   adds that folder to `PATH`. `TETERA_PYLON_LIBRARY` names the DLL elsewhere.
//! - **The emulator** is a transport layer beside it, `PylonCamEmu_v12_TL.dll`. pylon makes
//!   as many emulated cameras as `PYLON_CAMEMU` says, read when it initialises, so the
//!   variable must be in the process's environment before pylon starts.

#![allow(unsafe_code)]

use libloading::Library;
use std::ffi::{CString, OsString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use tetera_genicam::{SdkError, Search, one_at_a_time};

/// The SDK's name, as its errors say it.
pub(crate) const SDK: &str = "pylon";
/// The variable that says how many emulated cameras pylon makes.
pub const CAMEMU: &str = "PYLON_CAMEMU";
/// The emulator's device class, as pylon lists its cameras.
pub const EMULATOR_CLASS: &str = "BaslerCamEmu";
/// `GENAPI_E_INSUFFICIENT_BUFFER`: a buffer too short for the text, whose length pylon has
/// written back.
const INSUFFICIENT_BUFFER: i32 = 0xC200_0003_u32 as i32;
/// The first buffer a text is read into.
const TEXT: usize = 1024;

/// A handle of pylon's (`PYLON_DEVICE_HANDLE`, `NODE_HANDLE` and the like).
pub(crate) type Handle = *mut c_void;
/// `PylonDeviceRemCb_t`, which pylon calls when a camera has gone.
pub(crate) type RemovalCallback = unsafe extern "system" fn(Handle);

/// `PylonGrabResult_t`, field for field, aligned as pylon packs it (8).
#[repr(C)]
pub(crate) struct GrabResult {
    pub context: *const c_void,
    pub buffer: Handle,
    pub data: *const c_void,
    pub status: i32,
    pub payload_type: i32,
    pub pixel_type: u32,
    pub time_stamp: u64,
    pub size_x: i32,
    pub size_y: i32,
    pub offset_x: i32,
    pub offset_y: i32,
    pub padding_x: i32,
    pub padding_y: i32,
    pub payload_size: u64,
    pub error_code: u32,
    pub block_id: u64,
}

macro_rules! functions {
    ($($field:ident: $name:literal fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        /// pylon's functions, as `PylonC.h` and `GenApiC.h` declare them.
        pub(crate) struct Functions {
            $(pub $field: unsafe extern "system" fn($($arg),*) $(-> $ret)?,)*
        }

        impl Functions {
            fn load(loaded: &tetera_genicam::Loaded<Library>) -> Result<Functions, SdkError> {
                Ok(Functions {
                    // SAFETY: each type is its function's in pylon's headers, with
                    // GENAPIC_RESULT an HRESULT (32 bits), size_t a usize, int64_t an i64,
                    // _Bool a bool, the enums C ints, and handles pointers.
                    // `extern "system"` is PYLONC_CC and GENAPIC_CC, `__stdcall`, which x64
                    // takes as its one calling convention.
                    $($field: unsafe { crate::load::function(loaded, $name) }?,)*
                })
            }
        }
    };
}

functions! {
    initialize: "PylonInitialize" fn() -> i32;
    terminate: "PylonTerminate" fn(bool) -> i32;
    enumerate: "PylonEnumerateDevices" fn(*mut usize) -> i32;
    info: "PylonGetDeviceInfoHandle" fn(usize, *mut Handle) -> i32;
    info_value: "PylonDeviceInfoGetPropertyValueByName" fn(Handle, *const c_char, *mut c_char, *mut usize) -> i32;
    create: "PylonCreateDeviceByIndex" fn(usize, *mut Handle) -> i32;
    open: "PylonDeviceOpen" fn(Handle, i32) -> i32;
    close: "PylonDeviceClose" fn(Handle) -> i32;
    destroy: "PylonDestroyDevice" fn(Handle) -> i32;
    watch_removal: "PylonDeviceRegisterRemovalCallback" fn(Handle, RemovalCallback, *mut Handle) -> i32;
    unwatch_removal: "PylonDeviceDeregisterRemovalCallback" fn(Handle, Handle) -> i32;
    execute: "PylonDeviceExecuteCommandFeature" fn(Handle, *const c_char) -> i32;
    node_map: "PylonDeviceGetNodeMap" fn(Handle, *mut Handle) -> i32;
    node: "GenApiNodeMapGetNode" fn(Handle, *const c_char, *mut Handle) -> i32;
    category_count: "GenApiCategoryGetNumFeatures" fn(Handle, *mut usize) -> i32;
    category_at: "GenApiCategoryGetFeatureByIndex" fn(Handle, usize, *mut Handle) -> i32;
    node_name: "GenApiNodeGetName" fn(Handle, *mut c_char, *mut usize) -> i32;
    node_type: "GenApiNodeGetType" fn(Handle, *mut i32) -> i32;
    node_access: "GenApiNodeGetAccessMode" fn(Handle, *mut i32) -> i32;
    display_name: "GenApiNodeGetDisplayName" fn(Handle, *mut c_char, *mut usize) -> i32;
    tool_tip: "GenApiNodeGetToolTip" fn(Handle, *mut c_char, *mut usize) -> i32;
    description: "GenApiNodeGetDescription" fn(Handle, *mut c_char, *mut usize) -> i32;
    node_text: "GenApiNodeToString" fn(Handle, *mut c_char, *mut usize) -> i32;
    node_from_text: "GenApiNodeFromString" fn(Handle, *const c_char) -> i32;
    int_get: "GenApiIntegerGetValue" fn(Handle, *mut i64) -> i32;
    int_set: "GenApiIntegerSetValue" fn(Handle, i64) -> i32;
    int_min: "GenApiIntegerGetMin" fn(Handle, *mut i64) -> i32;
    int_max: "GenApiIntegerGetMax" fn(Handle, *mut i64) -> i32;
    int_inc: "GenApiIntegerGetInc" fn(Handle, *mut i64) -> i32;
    float_get: "GenApiFloatGetValue" fn(Handle, *mut f64) -> i32;
    float_set: "GenApiFloatSetValue" fn(Handle, f64) -> i32;
    float_min: "GenApiFloatGetMin" fn(Handle, *mut f64) -> i32;
    float_max: "GenApiFloatGetMax" fn(Handle, *mut f64) -> i32;
    float_unit: "GenApiFloatGetUnit" fn(Handle, *mut c_char, *mut usize) -> i32;
    bool_get: "GenApiBooleanGetValue" fn(Handle, *mut bool) -> i32;
    bool_set: "GenApiBooleanSetValue" fn(Handle, bool) -> i32;
    register_length: "GenApiRegisterGetLength" fn(Handle, *mut usize) -> i32;
    entries: "GenApiEnumerationGetNumEntries" fn(Handle, *mut usize) -> i32;
    entry: "GenApiEnumerationGetEntryByIndex" fn(Handle, usize, *mut Handle) -> i32;
    symbolic: "GenApiEnumerationEntryGetSymbolic" fn(Handle, *mut c_char, *mut usize) -> i32;
    node_available: "GenApiNodeIsAvailable" fn(Handle, *mut bool) -> i32;
    last_error: "GenApiGetLastErrorMessage" fn(*mut c_char, *mut usize) -> i32;
    grabber: "PylonDeviceGetStreamGrabber" fn(Handle, usize, *mut Handle) -> i32;
    grabber_open: "PylonStreamGrabberOpen" fn(Handle) -> i32;
    grabber_close: "PylonStreamGrabberClose" fn(Handle) -> i32;
    wait_object: "PylonStreamGrabberGetWaitObject" fn(Handle, *mut Handle) -> i32;
    payload_size: "PylonStreamGrabberGetPayloadSize" fn(Handle, Handle, *mut usize) -> i32;
    max_buffers: "PylonStreamGrabberSetMaxNumBuffer" fn(Handle, usize) -> i32;
    max_buffer_size: "PylonStreamGrabberSetMaxBufferSize" fn(Handle, usize) -> i32;
    prepare: "PylonStreamGrabberPrepareGrab" fn(Handle) -> i32;
    register: "PylonStreamGrabberRegisterBuffer" fn(Handle, *mut c_void, usize, *mut Handle) -> i32;
    deregister: "PylonStreamGrabberDeregisterBuffer" fn(Handle, Handle) -> i32;
    queue: "PylonStreamGrabberQueueBuffer" fn(Handle, Handle, *const c_void) -> i32;
    start_streaming: "PylonStreamGrabberStartStreamingIfMandatory" fn(Handle) -> i32;
    stop_streaming: "PylonStreamGrabberStopStreamingIfMandatory" fn(Handle) -> i32;
    retrieve: "PylonStreamGrabberRetrieveResult" fn(Handle, *mut GrabResult, *mut bool) -> i32;
    cancel: "PylonStreamGrabberCancelGrab" fn(Handle) -> i32;
    finish: "PylonStreamGrabberFinishGrab" fn(Handle) -> i32;
    wait: "PylonWaitObjectWait" fn(Handle, u32, *mut bool) -> i32;
}

/// pylon's C library, loaded.
pub struct Pylon {
    pub(crate) f: Functions,
    path: PathBuf,
    // Kept loaded while its functions are.
    _library: Library,
}

impl std::fmt::Debug for Pylon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pylon").field("path", &self.path).finish()
    }
}

/// pylon, once loaded in this process: it is never unloaded.
static LOADED: Mutex<Option<Arc<Pylon>>> = Mutex::new(None);

impl Pylon {
    /// pylon's C library, found as this process's environment says, loaded once in this
    /// process and kept: [`SdkError::NotInstalled`], saying where it looked, if it's in none
    /// of P0.05's places; [`SdkError::Unusable`] if the file there won't load.
    pub fn load() -> Result<Arc<Pylon>, SdkError> {
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(pylon) = loaded.as_ref() {
            return Ok(pylon.clone());
        }
        let pylon = Arc::new(Pylon::load_from(&tetera_genicam::env)?);
        *loaded = Some(pylon.clone());
        Ok(pylon)
    }

    /// pylon's C library, found as `var` says.
    pub(crate) fn load_from(var: &impl Fn(&str) -> Option<OsString>) -> Result<Pylon, SdkError> {
        let loaded = Search::pylon(var).load(var, crate::load::open)?;
        let f = Functions::load(&loaded)?;
        let (path, _library) = (loaded.path, loaded.library);
        Ok(Pylon { f, path, _library })
    }

    /// The library loaded.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Its version, from the DLL's version resource, as PylonC has no function for it.
    pub fn version(&self) -> Option<String> {
        crate::load::file_version(&self.path)
    }

    /// How many emulated cameras pylon makes in this process, as `PYLON_CAMEMU` says, or why
    /// it makes none: [`SdkError::NoSimulator`], saying how to turn the emulator on.
    pub fn emulator(&self) -> Result<u32, SdkError> {
        let folder = self.path.parent().unwrap_or(Path::new(""));
        emulator(&tetera_genicam::env, folder)
    }

    /// `Ok` if `code`, from `function`, is 0, or else an error with pylon's own message.
    pub(crate) fn check(&self, function: &'static str, code: i32) -> Result<(), SdkError> {
        match code {
            0 => Ok(()),
            code => Err(self.failed(function, code)),
        }
    }

    /// `function`'s failure with `code`, and pylon's own message of it.
    fn failed(&self, function: &'static str, code: i32) -> SdkError {
        // SAFETY: the message is written into the buffer, at most its length.
        let detail =
            self.read_text(|buffer, length| unsafe { (self.f.last_error)(buffer, length) });
        SdkError::Failed {
            sdk: SDK,
            function,
            code,
            detail: detail.unwrap_or_default().trim().to_owned(),
        }
    }

    /// The text `get` writes, given a buffer and its length, as `function` gives it.
    pub(crate) fn text(
        &self,
        function: &'static str,
        get: impl Fn(*mut c_char, *mut usize) -> i32,
    ) -> Result<String, SdkError> {
        self.read_text(get)
            .map_err(|code| self.failed(function, code))
    }

    /// The text `get` writes, or its error code: into a buffer long enough, the longer one
    /// pylon asks for if the first is too short.
    fn read_text(&self, get: impl Fn(*mut c_char, *mut usize) -> i32) -> Result<String, i32> {
        let mut size = TEXT;
        for _ in 0..2 {
            let mut buffer = vec![0 as c_char; size];
            let mut length = buffer.len();
            match get(buffer.as_mut_ptr(), &mut length) {
                0 => return Ok(from_buffer(&buffer)),
                INSUFFICIENT_BUFFER if length > size => size = length,
                code => return Err(code),
            }
        }
        Err(INSUFFICIENT_BUFFER)
    }
}

/// The text in `buffer`, up to its first null, or all of it if it has none.
fn from_buffer(buffer: &[c_char]) -> String {
    let bytes: Vec<u8> = buffer
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `text` as a C string, for pylon: `None` if it holds a null, which C can't say.
pub(crate) fn c(text: &str) -> Option<CString> {
    CString::new(text).ok()
}

/// `name`, a feature's or a property's, as a C string: names are pylon's own, and hold no
/// null.
pub(crate) fn name(name: &str) -> CString {
    CString::new(name.replace('\0', "")).unwrap_or_default()
}

/// How many emulated cameras `PYLON_CAMEMU` asks for, or how to turn the emulator on, with
/// pylon's library in `folder`.
pub(crate) fn emulator(
    var: &impl Fn(&str) -> Option<OsString>,
    folder: &Path,
) -> Result<u32, SdkError> {
    let transport = std::fs::read_dir(folder).ok().and_then(|entries| {
        let names = entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok());
        names
            .into_iter()
            .find(|name| name.starts_with("PylonCamEmu"))
    });
    let how = match (transport, var(CAMEMU)) {
        (None, _) => format!(
            "its transport layer, PylonCamEmu_*_TL.dll, isn't in {}: install pylon with its \
             camera emulator",
            folder.display()
        ),
        (Some(_), None) => format!(
            "{CAMEMU} isn't set. Set it to how many cameras to emulate, such as \
             `$env:{CAMEMU} = '2'` in PowerShell, before the process starts: pylon reads it \
             when it initialises"
        ),
        (Some(_), Some(value)) => match value.to_string_lossy().trim().parse::<u32>() {
            Ok(count) if count > 0 => return Ok(count),
            _ => format!(
                "{CAMEMU} is {}, not a count of cameras: set it to one, such as 2",
                value.to_string_lossy()
            ),
        },
    };
    Err(SdkError::NoSimulator { sdk: SDK, how })
}

/// pylon initialised, until it's dropped: pylon counts its starts and stops, so sessions
/// overlap.
pub(crate) struct Session(Arc<Pylon>);

impl Session {
    /// Initialises pylon, one SDK starting at a time ([`one_at_a_time`]).
    pub fn start(pylon: &Arc<Pylon>) -> Result<Session, SdkError> {
        let _starting = one_at_a_time();
        // SAFETY: it takes no arguments; the session's drop matches it with PylonTerminate,
        // as pylon counts them.
        pylon.check("PylonInitialize", unsafe { (pylon.f.initialize)() })?;
        Ok(Session(Arc::clone(pylon)))
    }

    /// pylon's library.
    pub fn pylon(&self) -> &Arc<Pylon> {
        &self.0
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _stopping = one_at_a_time();
        // SAFETY: it matches the session's PylonInitialize; logging stays up, for the next
        // session.
        let _ = unsafe { (self.0.f.terminate)(false) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own under the system's temporary folder, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path =
                std::env::temp_dir().join(format!("tetera-pylon-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).expect("a scratch folder");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            let found = pairs.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn without_pylon_the_error_says_where_it_looked_and_how_to_get_it() {
        let scratch = Scratch::new("no-pylon");
        let (dev, programs) = (scratch.0.join("pylon").join("Development"), &scratch.0);
        let (dev, programs) = (dev.display().to_string(), programs.display().to_string());
        let pairs = [
            ("PYLON_DEV_DIR", dev.as_str()),
            ("ProgramW6432", programs.as_str()),
            ("PATH", programs.as_str()),
        ];
        let var = env(&pairs);
        let message = Pylon::load_from(&var).expect_err("not loaded").to_string();
        let runtime = scratch.0.join(r"pylon\Runtime\x64\PylonC_v10.dll");
        let looked = format!("isn't at {} (PYLON_DEV_DIR)", runtime.display());
        let program_files = scratch.0.join(r"Basler\pylon\Runtime\x64\PylonC_v10.dll");
        let looked_too = format!("nor at {} (ProgramW6432)", program_files.display());
        assert!(message.starts_with("pylon isn't installed"), "{message}");
        assert!(message.contains(&looked), "{message}");
        assert!(message.contains(&looked_too), "{message}");
        assert!(message.contains("1 folders on PATH"), "{message}");
        assert!(
            message.contains("https://www.baslerweb.com/pylon"),
            "{message}"
        );
        assert!(message.contains("set TETERA_PYLON_LIBRARY"), "{message}");
    }

    #[test]
    fn a_library_that_wont_load_is_unusable_and_says_why() {
        let scratch = Scratch::new("unusable");
        let path = scratch.0.join("PylonC_v10.dll");
        std::fs::write(&path, "not a library").expect("written");
        let given = path.display().to_string();
        let pairs = [("TETERA_PYLON_LIBRARY", given.as_str())];
        let var = env(&pairs);
        let error = Pylon::load_from(&var).expect_err("not loaded");
        assert!(
            matches!(&error, SdkError::Unusable { path: at, .. } if *at == path),
            "{error}"
        );
        let message = error.to_string();
        assert!(message.starts_with("pylon at "), "{message}");
        assert!(message.contains("LoadLibraryExW"), "{message}");
    }

    #[test]
    fn without_pylon_camemu_the_error_says_how_to_turn_the_emulator_on() {
        let scratch = Scratch::new("camemu");
        std::fs::write(scratch.0.join("PylonCamEmu_v12_TL.dll"), "").expect("written");
        let off = emulator(&env(&[]), &scratch.0).expect_err("off");
        let message = off.to_string();
        assert!(
            message.starts_with("pylon's simulated cameras are off"),
            "{message}"
        );
        assert!(message.contains("PYLON_CAMEMU isn't set"), "{message}");
        assert!(message.contains("$env:PYLON_CAMEMU = '2'"), "{message}");
        let wrong = emulator(&env(&[("PYLON_CAMEMU", "yes")]), &scratch.0);
        let wrong = wrong.expect_err("not a count").to_string();
        assert!(
            wrong.contains("PYLON_CAMEMU is yes, not a count"),
            "{wrong}"
        );
        let none = emulator(&env(&[("PYLON_CAMEMU", "0")]), &scratch.0);
        assert!(none.is_err(), "0 cameras is the emulator off");
        assert_eq!(emulator(&env(&[("PYLON_CAMEMU", "3")]), &scratch.0), Ok(3));
    }

    #[test]
    fn without_its_transport_layer_the_emulator_says_to_install_it() {
        let scratch = Scratch::new("no-camemu");
        let off = emulator(&env(&[("PYLON_CAMEMU", "1")]), &scratch.0).expect_err("off");
        let message = off.to_string();
        assert!(
            message.contains("PylonCamEmu_*_TL.dll, isn't in"),
            "{message}"
        );
        assert!(
            message.contains("install pylon with its camera emulator"),
            "{message}"
        );
    }

    #[test]
    fn text_ends_at_its_null_and_names_are_c_strings() {
        let buffer: Vec<c_char> = b"Mono8\0junk".iter().map(|&b| b as c_char).collect();
        assert_eq!(from_buffer(&buffer), "Mono8");
        let full: Vec<c_char> = b"no null".iter().map(|&b| b as c_char).collect();
        assert_eq!(from_buffer(&full), "no null");
        assert_eq!(c("a\0b"), None);
        assert_eq!(c("Width").unwrap().as_bytes(), b"Width");
        assert_eq!(name("Wid\0th").as_bytes(), b"Width");
    }
}
