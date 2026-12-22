//! Allied Vision's Vimba X, through its C API (VmbC), and its Camera Simulator TL.
//!
//! - **Where:** Vimba X keeps `VmbC.dll` in its `api\bin` folder, where `VIMBA_X_HOME`
//!   says it's installed, under `%ProgramFiles%\Allied Vision\Vimba X`. Its installer
//!   doesn't add it to `PATH`. `TETERA_VIMBA_LIBRARY` names the DLL elsewhere.
//! - **The simulator** is a transport layer, `VimbaCameraSimulatorTL.cti`, in Vimba X's
//!   `cti` folder. VmbC loads the transport layers `VmbC.xml`'s `CtiPaths` name, which
//!   the installer points at that folder, or those named to [`VimbaX::start`] instead.
//!   Its cameras are those `VimbaCameraSimulatorTL.xml`, beside it, defines.
//! - **[`Session::cameras`]** lists the cameras; **[`Session::open`]** opens one, as a
//!   [`VimbaCamera`]: its features by name, and its frames, which VmbC delivers to a
//!   callback on a thread of its own.
//! - **One session a process:** VmbStartup and VmbShutdown are paired, and shutting down
//!   closes every camera, so a [`Session`] is shared while anything holds it.

#![allow(unsafe_code)]

use std::ffi::{CStr, CString, OsString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use crate::camera::{self, Camera, CameraInfo, Deliver, Feature, Grabbed, Grabbing, Kind};
use crate::load::{Loaded, Place, Search, folder, one_at_a_time, wide};
use crate::{SdkError, file_version};

const SDK: &str = "Vimba X";
/// The DLL's name.
pub const LIBRARY: &str = "VmbC.dll";
/// The variable that names the DLL in place of the search.
pub const VARIABLE: &str = "TETERA_VIMBA_LIBRARY";
/// The Camera Simulator TL's file, in Vimba X's `cti` folder.
pub const SIMULATOR: &str = "VimbaCameraSimulatorTL.cti";
/// `VmbAccessModeFull`.
const FULL: u32 = 1;
/// `VmbErrorNotFound`.
const NOT_FOUND: i32 = -3;
/// `VmbFrameFlagsFrameID` and `VmbFrameFlagsTimestamp`.
const HAS_FRAME_ID: u32 = 4;
const HAS_TIMESTAMP: u32 = 8;

/// A handle of VmbC's (`VmbHandle_t`).
type Handle = *mut c_void;

/// `VmbVersionInfo_t`.
#[repr(C)]
#[derive(Default)]
struct VersionInfo {
    major: u32,
    minor: u32,
    patch: u32,
}

/// `VmbTransportLayerInfo_t`.
#[repr(C)]
struct TransportInfoRaw {
    id: *const c_char,
    name: *const c_char,
    model: *const c_char,
    vendor: *const c_char,
    version: *const c_char,
    path: *const c_char,
    handle: Handle,
    kind: u32,
}

/// `VmbCameraInfo_t`.
#[repr(C)]
struct CameraInfoRaw {
    id: *const c_char,
    id_extended: *const c_char,
    name: *const c_char,
    model: *const c_char,
    serial: *const c_char,
    transport: Handle,
    interface: Handle,
    local_device: Handle,
    streams: *const Handle,
    stream_count: u32,
    permitted_access: u32,
}

/// `VmbFeatureInfo_t`.
#[repr(C)]
struct FeatureInfoRaw {
    name: *const c_char,
    category: *const c_char,
    display_name: *const c_char,
    tooltip: *const c_char,
    description: *const c_char,
    sfnc_namespace: *const c_char,
    unit: *const c_char,
    representation: *const c_char,
    data_type: u32,
    flags: u32,
    polling_time: u32,
    visibility: u32,
    streamable: u8,
    has_selected: u8,
}

/// `VmbFrame_t`.
#[repr(C)]
struct Frame {
    buffer: *mut c_void,
    buffer_size: u32,
    context: [*mut c_void; 4],
    receive_status: i32,
    frame_id: u64,
    timestamp: u64,
    image_data: *mut u8,
    receive_flags: u32,
    pixel_format: u32,
    width: u32,
    height: u32,
    offset_x: u32,
    offset_y: u32,
    payload_type: u32,
    chunk_data_present: u8,
}

/// `VmbFrameCallback`.
type FrameCallback = unsafe extern "system" fn(Handle, Handle, *mut Frame);

macro_rules! functions {
    ($($field:ident: $name:literal fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        /// Vimba X's functions, as `VmbC.h` declares them.
        struct Functions {
            $($field: unsafe extern "system" fn($($arg),*) $(-> $ret)?,)*
        }

        impl Functions {
            fn load(loaded: &Loaded) -> Result<Functions, SdkError> {
                Ok(Functions {
                    // SAFETY: each type is its function's in `VmbC.h`, with VmbError_t an
                    // int32, VmbUint32_t a u32, VmbBool_t a char (u8), the paths wide on
                    // Windows, and pointers for its pointers. `extern "system"` is
                    // VMB_CALL, `__stdcall`, which x64 takes as its one convention.
                    $($field: unsafe { loaded.function($name) }?,)*
                })
            }
        }
    };
}

functions! {
    version_query: "VmbVersionQuery" fn(*mut VersionInfo, u32) -> i32;
    startup: "VmbStartup" fn(*const u16) -> i32;
    shutdown: "VmbShutdown" fn();
    transports: "VmbTransportLayersList" fn(*mut TransportInfoRaw, u32, *mut u32, u32) -> i32;
    cameras: "VmbCamerasList" fn(*mut CameraInfoRaw, u32, *mut u32, u32) -> i32;
    open: "VmbCameraOpen" fn(*const c_char, u32, *mut Handle) -> i32;
    close: "VmbCameraClose" fn(Handle) -> i32;
    features: "VmbFeaturesList" fn(Handle, *mut FeatureInfoRaw, u32, *mut u32, u32) -> i32;
    feature_info: "VmbFeatureInfoQuery" fn(Handle, *const c_char, *mut FeatureInfoRaw, u32) -> i32;
    access: "VmbFeatureAccessQuery" fn(Handle, *const c_char, *mut u8, *mut u8) -> i32;
    int_get: "VmbFeatureIntGet" fn(Handle, *const c_char, *mut i64) -> i32;
    int_set: "VmbFeatureIntSet" fn(Handle, *const c_char, i64) -> i32;
    int_range: "VmbFeatureIntRangeQuery" fn(Handle, *const c_char, *mut i64, *mut i64) -> i32;
    int_inc: "VmbFeatureIntIncrementQuery" fn(Handle, *const c_char, *mut i64) -> i32;
    float_get: "VmbFeatureFloatGet" fn(Handle, *const c_char, *mut f64) -> i32;
    float_set: "VmbFeatureFloatSet" fn(Handle, *const c_char, f64) -> i32;
    float_range: "VmbFeatureFloatRangeQuery" fn(Handle, *const c_char, *mut f64, *mut f64) -> i32;
    float_inc: "VmbFeatureFloatIncrementQuery" fn(Handle, *const c_char, *mut u8, *mut f64) -> i32;
    enum_get: "VmbFeatureEnumGet" fn(Handle, *const c_char, *mut *const c_char) -> i32;
    enum_set: "VmbFeatureEnumSet" fn(Handle, *const c_char, *const c_char) -> i32;
    enum_range: "VmbFeatureEnumRangeQuery" fn(Handle, *const c_char, *mut *const c_char, u32, *mut u32) -> i32;
    enum_available: "VmbFeatureEnumIsAvailable" fn(Handle, *const c_char, *const c_char, *mut u8) -> i32;
    string_get: "VmbFeatureStringGet" fn(Handle, *const c_char, *mut c_char, u32, *mut u32) -> i32;
    string_set: "VmbFeatureStringSet" fn(Handle, *const c_char, *const c_char) -> i32;
    bool_get: "VmbFeatureBoolGet" fn(Handle, *const c_char, *mut u8) -> i32;
    bool_set: "VmbFeatureBoolSet" fn(Handle, *const c_char, u8) -> i32;
    command_run: "VmbFeatureCommandRun" fn(Handle, *const c_char) -> i32;
    payload_size: "VmbPayloadSizeGet" fn(Handle, *mut u32) -> i32;
    announce: "VmbFrameAnnounce" fn(Handle, *const Frame, u32) -> i32;
    revoke_all: "VmbFrameRevokeAll" fn(Handle) -> i32;
    capture_start: "VmbCaptureStart" fn(Handle) -> i32;
    capture_end: "VmbCaptureEnd" fn(Handle) -> i32;
    queue: "VmbCaptureFrameQueue" fn(Handle, *const Frame, Option<FrameCallback>) -> i32;
    flush: "VmbCaptureQueueFlush" fn(Handle) -> i32;
}

/// Vimba X's C library, loaded.
pub struct VimbaX {
    f: Functions,
    path: PathBuf,
    // Kept loaded while its functions are.
    _library: libloading::Library,
}

/// A transport layer VmbC loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transport {
    /// Its id.
    pub id: String,
    /// Its name, such as `AVT Camera Simulator TL`.
    pub name: String,
    /// Its vendor.
    pub vendor: String,
    /// Its version.
    pub version: String,
    /// Its file.
    pub path: String,
}

impl VimbaX {
    /// Finds and loads Vimba X's C library, as this process's environment says.
    pub fn load() -> Result<Arc<VimbaX>, SdkError> {
        VimbaX::load_from(&|name| std::env::var_os(name)).map(Arc::new)
    }

    fn load_from(var: &impl Fn(&str) -> Option<OsString>) -> Result<VimbaX, SdkError> {
        let loaded = search(var).load(var)?;
        let f = Functions::load(&loaded)?;
        let (path, _library) = (loaded.path, loaded.library);
        Ok(VimbaX { f, path, _library })
    }

    /// The library loaded.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Where Vimba X is installed: the folder above `api\bin`.
    pub fn home(&self) -> PathBuf {
        let bin = self.path.parent().and_then(Path::parent);
        bin.and_then(Path::parent)
            .unwrap_or(Path::new(""))
            .to_path_buf()
    }

    /// Its API's version, such as `1.3.2`, and the DLL's own.
    pub fn version(&self) -> Result<(String, Option<String>), SdkError> {
        let mut info = VersionInfo::default();
        let size = size_of::<VersionInfo>() as u32;
        // SAFETY: `info` is a VmbVersionInfo_t of `size` bytes to write, and the query
        // needs no startup.
        check("VmbVersionQuery", unsafe {
            (self.f.version_query)(&mut info, size)
        })?;
        let api = format!("{}.{}.{}", info.major, info.minor, info.patch);
        Ok((api, file_version(&self.path)))
    }

    /// Starts Vimba X with the transport layers `VmbC.xml` names, or with the file or
    /// folder `transport` names instead; or gives the session already started.
    pub fn start(self: &Arc<Self>, transport: Option<&Path>) -> Result<Arc<Session>, SdkError> {
        static STARTED: Mutex<Option<(Weak<Session>, Option<PathBuf>)>> = Mutex::new(None);
        let mut started = STARTED.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((session, with)) = started.as_ref()
            && let Some(session) = session.upgrade()
        {
            if with.as_deref() == transport {
                return Ok(session);
            }
            let detail = "Vimba X is started already, with other transport layers".into();
            let (sdk, function, code) = (SDK, "VmbStartup", 0);
            return Err(SdkError::Failed {
                sdk,
                function,
                code,
                detail,
            });
        }
        let _starting = one_at_a_time();
        let path = transport.map(|path| wide(path.as_os_str()));
        let path = path.as_ref().map_or(std::ptr::null(), |path| path.as_ptr());
        // SAFETY: the path is null, for VmbC.xml's, or a wide string ended by a null;
        // the session's drop matches it with VmbShutdown.
        check("VmbStartup", unsafe { (self.f.startup)(path) })?;
        let session = Arc::new(Session(Arc::clone(self)));
        *started = Some((Arc::downgrade(&session), transport.map(Path::to_path_buf)));
        Ok(session)
    }
}

/// Vimba X started, until the last of its cameras and sessions has gone.
pub struct Session(Arc<VimbaX>);

impl Drop for Session {
    fn drop(&mut self) {
        let _stopping = one_at_a_time();
        // SAFETY: it matches the session's VmbStartup; nothing holds a camera any more.
        unsafe { (self.0.f.shutdown)() };
    }
}

/// The list a `VmbXxxList` function fills, of `T`s, asked for its count first.
fn list<T>(
    fill: impl Fn(*mut T, u32, *mut u32, u32) -> i32,
    what: &'static str,
) -> Result<Vec<T>, SdkError> {
    let (mut count, size) = (0, size_of::<T>() as u32);
    check(what, fill(std::ptr::null_mut(), 0, &mut count, size))?;
    let mut items: Vec<T> = Vec::with_capacity(count as usize);
    let mut found = 0;
    check(what, fill(items.as_mut_ptr(), count, &mut found, size))?;
    // SAFETY: VmbC wrote `found` items, at most `count`, the capacity.
    unsafe { items.set_len(found.min(count) as usize) };
    Ok(items)
}

/// The C string at `text` as text: empty if it's null.
fn text(text: *const c_char) -> String {
    match text.is_null() {
        true => String::new(),
        // SAFETY: VmbC gives null or a C string, valid while its list or session is.
        false => unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned(),
    }
}

impl Session {
    fn f(&self) -> &Functions {
        &self.0.f
    }

    /// The transport layers VmbC loaded, as its handles and as text.
    fn transport_list(&self) -> Result<Vec<(Handle, Transport)>, SdkError> {
        let f = self.f();
        // SAFETY: Vimba X is started; the list writes at most the length it's given.
        let raw = list(
            |items, length, found, size| unsafe { (f.transports)(items, length, found, size) },
            "VmbTransportLayersList",
        )?;
        let transport = |raw: &TransportInfoRaw| Transport {
            id: text(raw.id),
            name: text(raw.name),
            vendor: text(raw.vendor),
            version: text(raw.version),
            path: text(raw.path),
        };
        Ok(raw.iter().map(|raw| (raw.handle, transport(raw))).collect())
    }

    /// The transport layers VmbC loaded.
    pub fn transports(&self) -> Result<Vec<Transport>, SdkError> {
        Ok(self.transport_list()?.into_iter().map(|(_, t)| t).collect())
    }

    /// The simulator's transport layer, or how to turn it on.
    pub fn simulator(&self) -> Result<Transport, SdkError> {
        let home = self.0.home();
        simulator(&self.transports()?, &home).cloned()
    }

    /// The cameras Vimba X finds, each with the transport layer that found it.
    pub fn cameras(&self) -> Result<Vec<CameraInfo>, SdkError> {
        let transports = self.transport_list()?;
        let f = self.f();
        // SAFETY: Vimba X is started; the list writes at most the length it's given.
        let raw = list(
            |items, length, found, size| unsafe { (f.cameras)(items, length, found, size) },
            "VmbCamerasList",
        )?;
        let transport = |handle: Handle| {
            let found = transports.iter().find(|(h, _)| *h == handle);
            found.map(|(_, t)| t.name.clone()).unwrap_or_default()
        };
        Ok((raw.iter())
            .map(|raw| CameraInfo {
                id: text(raw.id),
                serial: text(raw.serial),
                model: text(raw.model),
                name: text(raw.name),
                transport: transport(raw.transport),
            })
            .collect())
    }

    /// Opens the camera `id`, or the first the simulator gives, for full access.
    pub fn open(self: &Arc<Self>, id: Option<&str>) -> Result<VimbaCamera, SdkError> {
        let cameras = self.cameras()?;
        let simulated = |info: &&CameraInfo| info.transport.contains("Simulator");
        let found = match id {
            Some(id) => cameras
                .iter()
                .find(|info| info.id == id || info.serial == id),
            None => cameras.iter().find(simulated),
        };
        let Some(info) = found.cloned() else {
            let detail = match id {
                Some(id) => format!("no camera has the id or serial number {id}"),
                None => "the simulator gives no camera".to_owned(),
            };
            let (sdk, function, code) = (SDK, "VmbCameraOpen", NOT_FOUND);
            return Err(SdkError::Failed {
                sdk,
                function,
                code,
                detail,
            });
        };
        let (name, mut handle) = (c(&info.id), std::ptr::null_mut());
        // SAFETY: Vimba X is started, `name` is a C string, `handle` a handle to write.
        check("VmbCameraOpen", unsafe {
            (self.f().open)(name.as_ptr(), FULL, &mut handle)
        })?;
        let session = Arc::clone(self);
        let handle = Arc::new(CameraHandle { session, handle });
        Ok(VimbaCamera { handle, info })
    }
}

/// The simulator among the transport layers `loaded`, or how to turn it on, with Vimba X
/// installed at `home`.
fn simulator<'a>(loaded: &'a [Transport], home: &Path) -> Result<&'a Transport, SdkError> {
    let is_it = |t: &&Transport| t.path.to_lowercase().ends_with(&SIMULATOR.to_lowercase());
    if let Some(found) = loaded.iter().find(is_it) {
        return Ok(found);
    }
    let cti = home.join("cti");
    let file = cti.join(SIMULATOR);
    let names: Vec<&str> = loaded.iter().map(|t| t.name.as_str()).collect();
    let loaded = match names.is_empty() {
        true => "none".to_owned(),
        false => names.join(", "),
    };
    let how = match file.is_file() {
        true => format!(
            "VmbC loaded no Camera Simulator TL (it loaded {loaded}). Add {} to the CtiPaths \
             in {}, as its installer does, with a TlRule that allows the vendor AVT; or start \
             Vimba X with the simulator's own file, {}",
            cti.display(),
            home.join(r"api\bin\VmbC.xml").display(),
            file.display()
        ),
        false => format!(
            "there is no {} (VmbC loaded {loaded}): it comes with Vimba X, so install it again",
            file.display()
        ),
    };
    Err(SdkError::NoSimulator { sdk: SDK, how })
}

/// A copy of the simulator's transport layer in `folder`, with its own cameras: the
/// `<Camera>` elements `cameras` gives, and `synchronize` for whether a camera opened in
/// one process is refused to the others. Vimba X's own files are left as they are. Gives
/// the copy's `.cti`, to start Vimba X with.
pub fn simulator_copy(
    home: &Path,
    folder: &Path,
    cameras: &str,
    synchronize: bool,
) -> std::io::Result<PathBuf> {
    let cti = home.join("cti");
    std::fs::create_dir_all(folder)?;
    for file in [SIMULATOR, "VimbaCameraSimulatorTLPresets.json"] {
        std::fs::copy(cti.join(file), folder.join(file))?;
    }
    let xml = std::fs::read_to_string(cti.join("VimbaCameraSimulatorTL.xml"))?;
    let xml = simulator_xml(&xml, cameras, synchronize).ok_or_else(|| {
        let message = "VimbaCameraSimulatorTL.xml has no <Cameras> or <SynchronizeOpenState>";
        std::io::Error::new(std::io::ErrorKind::InvalidData, message)
    })?;
    std::fs::write(folder.join("VimbaCameraSimulatorTL.xml"), xml)?;
    Ok(folder.join(SIMULATOR))
}

/// The simulator's settings `xml`, with its cameras replaced by `cameras` and its
/// `SynchronizeOpenState` set to `synchronize`.
fn simulator_xml(xml: &str, cameras: &str, synchronize: bool) -> Option<String> {
    let replace = |xml: &str, open: &str, close: &str, with: &str| -> Option<String> {
        let start = xml.find(open)? + open.len();
        let end = start + xml[start..].find(close)?;
        Some(format!("{}{with}{}", &xml[..start], &xml[end..]))
    };
    let xml = replace(
        xml,
        "<Cameras>",
        "</Cameras>",
        &format!("\n{cameras}\n    "),
    )?;
    let state = if synchronize { "True" } else { "False" };
    let tag = "<SynchronizeOpenState>";
    let at = xml.rfind(tag)?;
    let tail = replace(&xml[at..], tag, "</SynchronizeOpenState>", state)?;
    Some(format!("{}{tail}", &xml[..at]))
}

/// `Ok` if `code`, from `function`, is 0, `VmbErrorSuccess`.
fn check(function: &'static str, code: i32) -> Result<(), SdkError> {
    match code {
        0 => Ok(()),
        code => Err(SdkError::Failed {
            sdk: SDK,
            function,
            code,
            detail: error_name(code).to_owned(),
        }),
    }
}

/// `VmbErrorType`'s name for `code`, without its prefix.
fn error_name(code: i32) -> &'static str {
    const NAMES: [&str; 41] = [
        "Success",
        "InternalFault",
        "ApiNotStarted",
        "NotFound",
        "BadHandle",
        "DeviceNotOpen",
        "InvalidAccess",
        "BadParameter",
        "StructSize",
        "MoreData",
        "WrongType",
        "InvalidValue",
        "Timeout",
        "Other",
        "Resources",
        "InvalidCall",
        "NoTL",
        "NotImplemented",
        "NotSupported",
        "Incomplete",
        "IO",
        "ValidValueSetNotPresent",
        "GenTLUnspecified",
        "Unspecified",
        "Busy",
        "NoData",
        "ParsingChunkData",
        "InUse",
        "Unknown",
        "Xml",
        "NotAvailable",
        "NotInitialized",
        "InvalidAddress",
        "Already",
        "NoChunkData",
        "UserCallbackException",
        "FeaturesUnavailable",
        "TLNotFound",
        "Ambiguous",
        "RetriesExceeded",
        "InsufficientBufferCount",
    ];
    let index = usize::try_from(-i64::from(code)).ok();
    index
        .and_then(|index| NAMES.get(index))
        .copied()
        .unwrap_or("")
}

/// An open camera's handle, closed when the last of the camera and its grab has gone.
struct CameraHandle {
    session: Arc<Session>,
    handle: Handle,
}

// SAFETY: VmbC's functions may be called from any thread with a camera's handle; the grab
// uses it only to queue frames and to start and stop.
unsafe impl Send for CameraHandle {}
// SAFETY: as above.
unsafe impl Sync for CameraHandle {}

impl Drop for CameraHandle {
    fn drop(&mut self) {
        // SAFETY: the camera is open, and nothing uses it any more.
        let _ = unsafe { (self.session.f().close)(self.handle) };
    }
}

/// An open Allied Vision camera, or one of the simulator's.
pub struct VimbaCamera {
    handle: Arc<CameraHandle>,
    info: CameraInfo,
}

/// `VmbFeatureDataType`'s values.
const INT: u32 = 1;
const FLOAT: u32 = 2;
const ENUM: u32 = 3;
const STRING: u32 = 4;
const BOOL: u32 = 5;
const COMMAND: u32 = 6;
const RAW: u32 = 7;
const NONE: u32 = 8;

impl VimbaCamera {
    fn f(&self) -> &Functions {
        self.handle.session.f()
    }

    fn raw(&self) -> Handle {
        self.handle.handle
    }

    /// The feature `name`'s type and unit, or `None` if the camera hasn't it.
    fn info_of(&self, name: &CStr) -> Result<Option<(u32, String)>, SdkError> {
        // SAFETY: a FeatureInfoRaw is plain data; zero is a valid value.
        let mut info: FeatureInfoRaw = unsafe { std::mem::zeroed() };
        let size = size_of::<FeatureInfoRaw>() as u32;
        // SAFETY: the camera is open, `name` a C string, `info` a struct of `size` bytes.
        let code = unsafe { (self.f().feature_info)(self.raw(), name.as_ptr(), &mut info, size) };
        if code == NOT_FOUND {
            return Ok(None);
        }
        check("VmbFeatureInfoQuery", code)?;
        Ok(Some((info.data_type, text(info.unit))))
    }

    /// The choices of the enumeration `name` available now.
    fn choices(&self, name: &CStr) -> Result<Vec<String>, SdkError> {
        let (f, mut count) = (self.f(), 0);
        // SAFETY: the camera is open; with no array, only `count` is written.
        let code = unsafe {
            (f.enum_range)(
                self.raw(),
                name.as_ptr(),
                std::ptr::null_mut(),
                0,
                &mut count,
            )
        };
        check("VmbFeatureEnumRangeQuery", code)?;
        let mut names = vec![std::ptr::null(); count as usize];
        // SAFETY: `names` holds `count` pointers to write.
        let code = unsafe {
            (f.enum_range)(
                self.raw(),
                name.as_ptr(),
                names.as_mut_ptr(),
                count,
                &mut count,
            )
        };
        check("VmbFeatureEnumRangeQuery", code)?;
        let mut choices = Vec::new();
        for &choice in names.iter().take(count as usize) {
            let mut available = 0;
            // SAFETY: `choice` is one of the enumeration's names, a C string VmbC keeps.
            let code =
                unsafe { (f.enum_available)(self.raw(), name.as_ptr(), choice, &mut available) };
            if code == 0 && available != 0 {
                choices.push(text(choice));
            }
        }
        Ok(choices)
    }

    /// The feature `name`'s value, as text, given its type.
    fn read(&self, name: &CStr, kind: u32) -> Result<String, SdkError> {
        let (f, raw, name) = (self.f(), self.raw(), name.as_ptr());
        // In each call below, the camera is open, `name` is a C string, and the value
        // written is of the type the function names.
        match kind {
            INT => {
                let mut value = 0;
                // SAFETY: as above; `value` is a VmbInt64_t.
                let code = unsafe { (f.int_get)(raw, name, &mut value) };
                check("VmbFeatureIntGet", code)?;
                Ok(value.to_string())
            }
            FLOAT => {
                let mut value = 0.0;
                // SAFETY: as above; `value` is a double.
                let code = unsafe { (f.float_get)(raw, name, &mut value) };
                check("VmbFeatureFloatGet", code)?;
                Ok(value.to_string())
            }
            ENUM => {
                let mut value = std::ptr::null();
                // SAFETY: as above; VmbC points `value` at a string it keeps.
                let code = unsafe { (f.enum_get)(raw, name, &mut value) };
                check("VmbFeatureEnumGet", code)?;
                Ok(text(value))
            }
            BOOL => {
                let mut value = 0;
                // SAFETY: as above; `value` is a VmbBool_t, a char.
                let code = unsafe { (f.bool_get)(raw, name, &mut value) };
                check("VmbFeatureBoolGet", code)?;
                Ok((value != 0).to_string())
            }
            STRING => {
                let (mut buffer, mut filled) = (vec![0 as c_char; 4096], 0);
                let size = buffer.len() as u32;
                // SAFETY: as above; VmbC writes at most `size` chars, ended by a null.
                let code =
                    unsafe { (f.string_get)(raw, name, buffer.as_mut_ptr(), size, &mut filled) };
                check("VmbFeatureStringGet", code)?;
                Ok(text(buffer.as_ptr()))
            }
            other => Ok(format!("(type {other})")),
        }
    }
}

impl Camera for VimbaCamera {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    fn names(&self) -> Result<Vec<String>, SdkError> {
        let (f, raw) = (self.f(), self.raw());
        // SAFETY: the camera is open; the list writes at most the length it's given.
        let infos = list(
            |items, length, found, size| unsafe { (f.features)(raw, items, length, found, size) },
            "VmbFeaturesList",
        )?;
        let infos = infos.iter().filter(|info| info.data_type != NONE);
        let mut names: Vec<String> = infos.map(|info| text(info.name)).collect();
        names.sort();
        Ok(names)
    }

    fn feature(&self, name: &str) -> Result<Option<Feature>, SdkError> {
        let c_name = c(name);
        let Some((kind, unit)) = self.info_of(&c_name)? else {
            return Ok(None);
        };
        let (f, raw, at) = (self.f(), self.raw(), c_name.as_ptr());
        let (mut readable, mut writable) = (0, 0);
        // SAFETY: the camera is open, `at` a C string, and both flags are to write.
        let code = unsafe { (f.access)(raw, at, &mut readable, &mut writable) };
        check("VmbFeatureAccessQuery", code)?;
        let (readable, writable) = (readable != 0, writable != 0);
        let kind = match kind {
            INT if readable => {
                let (mut min, mut max, mut inc) = (0, 0, 0);
                // SAFETY: as above, with i64s to write.
                check("VmbFeatureIntRangeQuery", unsafe {
                    (f.int_range)(raw, at, &mut min, &mut max)
                })?;
                // SAFETY: as above.
                check("VmbFeatureIntIncrementQuery", unsafe {
                    (f.int_inc)(raw, at, &mut inc)
                })?;
                Kind::Integer { min, max, inc }
            }
            FLOAT if readable => {
                let (mut min, mut max, mut has, mut inc) = (0.0, 0.0, 0, 0.0);
                // SAFETY: as above, with f64s to write.
                check("VmbFeatureFloatRangeQuery", unsafe {
                    (f.float_range)(raw, at, &mut min, &mut max)
                })?;
                // SAFETY: as above, with a VmbBool_t and an f64.
                let code = unsafe { (f.float_inc)(raw, at, &mut has, &mut inc) };
                let inc = (code == 0 && has != 0).then_some(inc);
                Kind::Float {
                    min,
                    max,
                    inc,
                    unit,
                }
            }
            ENUM if readable => Kind::Enumeration {
                choices: self.choices(&c_name)?,
            },
            INT | FLOAT | ENUM => Kind::Other("unavailable now".into()),
            BOOL => Kind::Boolean,
            COMMAND => Kind::Command,
            STRING => Kind::Text,
            RAW => Kind::Other("raw data".into()),
            other => Kind::Other(format!("type {other}")),
        };
        let reads = readable && !matches!(kind, Kind::Command | Kind::Other(_));
        let value = reads.then(|| self.get(name).ok()).flatten();
        let name = name.to_owned();
        Ok(Some(Feature {
            name,
            kind,
            readable,
            writable,
            value,
        }))
    }

    fn get(&self, name: &str) -> Result<String, SdkError> {
        let c_name = c(name);
        let Some((kind, _)) = self.info_of(&c_name)? else {
            let (sdk, function, code) = (SDK, "VmbFeatureInfoQuery", NOT_FOUND);
            let detail = format!("no feature {name}");
            return Err(SdkError::Failed {
                sdk,
                function,
                code,
                detail,
            });
        };
        self.read(&c_name, kind)
    }

    fn set(&self, name: &str, value: &str) -> Result<(), SdkError> {
        let c_name = c(name);
        let kind = self.info_of(&c_name)?.map(|(kind, _)| kind);
        let (f, raw, at) = (self.f(), self.raw(), c_name.as_ptr());
        let wrong = |function| SdkError::Failed {
            sdk: SDK,
            function,
            code: -11,
            detail: format!("{value} isn't a value of {name}"),
        };
        // In each call below, the camera is open, `at` is a C string, and the value given
        // is of the type the function names.
        match kind {
            Some(INT) => {
                let value: i64 = value
                    .trim()
                    .parse()
                    .map_err(|_| wrong("VmbFeatureIntSet"))?;
                // SAFETY: as above.
                let code = unsafe { (f.int_set)(raw, at, value) };
                check("VmbFeatureIntSet", code)
            }
            Some(FLOAT) => {
                let value: f64 = value
                    .trim()
                    .parse()
                    .map_err(|_| wrong("VmbFeatureFloatSet"))?;
                // SAFETY: as above.
                let code = unsafe { (f.float_set)(raw, at, value) };
                check("VmbFeatureFloatSet", code)
            }
            Some(BOOL) => {
                let value = match value.trim() {
                    "true" | "1" => 1,
                    "false" | "0" => 0,
                    _ => return Err(wrong("VmbFeatureBoolSet")),
                };
                // SAFETY: as above.
                let code = unsafe { (f.bool_set)(raw, at, value) };
                check("VmbFeatureBoolSet", code)
            }
            Some(ENUM) => {
                let value = c(value);
                // SAFETY: as above; `value` is a C string that outlives the call.
                let code = unsafe { (f.enum_set)(raw, at, value.as_ptr()) };
                check("VmbFeatureEnumSet", code)
            }
            Some(STRING) => {
                let value = c(value);
                // SAFETY: as above; `value` is a C string that outlives the call.
                let code = unsafe { (f.string_set)(raw, at, value.as_ptr()) };
                check("VmbFeatureStringSet", code)
            }
            Some(_) => Err(wrong("VmbFeatureInfoQuery")),
            None => Err(SdkError::Failed {
                sdk: SDK,
                function: "VmbFeatureInfoQuery",
                code: NOT_FOUND,
                detail: format!("no feature {name}"),
            }),
        }
    }

    fn execute(&self, name: &str) -> Result<(), SdkError> {
        let name = c(name);
        // SAFETY: the camera is open, and `name` a C string.
        check("VmbFeatureCommandRun", unsafe {
            (self.f().command_run)(self.raw(), name.as_ptr())
        })
    }

    fn grab(&self, buffers: usize, deliver: Deliver) -> Result<Box<dyn Grabbing>, SdkError> {
        if self.feature("AcquisitionMode")?.is_some() {
            self.set("AcquisitionMode", "Continuous")?;
        }
        let (f, raw) = (self.f(), self.raw());
        let mut size = 0;
        // SAFETY: the camera is open; `size` is a u32 to write.
        check("VmbPayloadSizeGet", unsafe {
            (f.payload_size)(raw, &mut size)
        })?;
        let shared = Box::new(Shared {
            deliver: Mutex::new(deliver),
            stopping: AtomicBool::new(false),
            queue: f.queue,
            failed: Mutex::new(None),
        });
        let mut grab = VimbaGrabbing {
            camera: Arc::clone(&self.handle),
            buffers: Vec::new(),
            frames: Vec::new(),
            shared,
            capturing: false,
        };
        let context: *const Shared = &*grab.shared;
        for _ in 0..buffers.max(2) {
            let mut buffer = vec![0u8; size as usize].into_boxed_slice();
            // SAFETY: a Frame is plain data; zero is a valid value.
            let mut frame: Box<Frame> = Box::new(unsafe { std::mem::zeroed() });
            frame.buffer = buffer.as_mut_ptr().cast();
            frame.buffer_size = size;
            frame.context[0] = context.cast_mut().cast();
            // SAFETY: the frame and its buffer live, unmoved on the heap, until the grab
            // has revoked every frame.
            let code = unsafe { (f.announce)(raw, &*frame, size_of::<Frame>() as u32) };
            grab.buffers.push(buffer);
            grab.frames.push(frame);
            check("VmbFrameAnnounce", code)?;
        }
        // SAFETY: the camera is open, with its frames announced.
        check("VmbCaptureStart", unsafe { (f.capture_start)(raw) })?;
        grab.capturing = true;
        for frame in &grab.frames {
            // SAFETY: the frame is announced, and not queued.
            let code = unsafe { (f.queue)(raw, &**frame, Some(frame_done)) };
            check("VmbCaptureFrameQueue", code)?;
        }
        self.execute("AcquisitionStart")?;
        Ok(Box::new(grab))
    }
}

/// What the frame callback shares with the grab.
struct Shared {
    deliver: Mutex<Deliver>,
    stopping: AtomicBool,
    queue: unsafe extern "system" fn(Handle, *const Frame, Option<FrameCallback>) -> i32,
    failed: Mutex<Option<SdkError>>,
}

/// Where VmbC hands each frame, on a thread of its own: it delivers the frame, then
/// queues it again.
unsafe extern "system" fn frame_done(camera: Handle, _stream: Handle, frame: *mut Frame) {
    // SAFETY: VmbC gives a frame of ours, announced and filled, for the callback's time.
    let frame = unsafe { &*frame };
    // SAFETY: its context is the grab's `Shared`, which outlives every callback, as the
    // grab ends the capture, which waits for the last callback, before freeing it.
    let shared = unsafe { &*frame.context[0].cast::<Shared>() };
    if shared.stopping.load(Ordering::Acquire) {
        return;
    }
    let complete = frame.receive_status == 0;
    // VmbFrame_t gives no padding: its rows are the width's bytes, one after another.
    let row = camera::row_bytes(frame.pixel_format, frame.width);
    let size = (row * frame.height as usize).min(frame.buffer_size as usize);
    let data: &[u8] = match complete && !frame.image_data.is_null() {
        // SAFETY: the image lies in the frame's buffer, of `buffer_size` bytes, which VmbC
        // filled, and is ours until it's queued again, below.
        true => unsafe { std::slice::from_raw_parts(frame.image_data, size) },
        false => &[],
    };
    let has = |flag| frame.receive_flags & flag != 0;
    let grabbed = Grabbed {
        width: frame.width,
        height: frame.height,
        pixel_format: frame.pixel_format,
        padding: 0,
        frame_id: has(HAS_FRAME_ID).then_some(frame.frame_id),
        timestamp: if has(HAS_TIMESTAMP) {
            frame.timestamp
        } else {
            0
        },
        complete,
        data,
    };
    (shared.deliver.lock().unwrap_or_else(|e| e.into_inner()))(grabbed);
    // SAFETY: the frame is ours again, announced and not queued; queueing it from its
    // callback is allowed.
    let code = unsafe { (shared.queue)(camera, frame, Some(frame_done)) };
    if let Err(error) = check("VmbCaptureFrameQueue", code) {
        *shared.failed.lock().unwrap_or_else(|e| e.into_inner()) = Some(error);
    }
}

/// A camera grabbing, until it's stopped or dropped.
struct VimbaGrabbing {
    camera: Arc<CameraHandle>,
    buffers: Vec<Box<[u8]>>,
    // Boxed, as VmbC keeps each frame's address from its announcement to its revoking.
    #[allow(clippy::vec_box)]
    frames: Vec<Box<Frame>>,
    shared: Box<Shared>,
    capturing: bool,
}

// SAFETY: the frames' pointers are to the grab's own buffers and `Shared`, which move
// with it; VmbC's functions may be called from any thread.
unsafe impl Send for VimbaGrabbing {}

impl VimbaGrabbing {
    fn finish(&mut self) -> Result<(), SdkError> {
        self.shared.stopping.store(true, Ordering::Release);
        let (f, raw) = (self.camera.session.f(), self.camera.handle);
        let name = c("AcquisitionStop");
        // SAFETY: the camera is open, and `name` a C string.
        let _ = unsafe { (f.command_run)(raw, name.as_ptr()) };
        if std::mem::take(&mut self.capturing) {
            // SAFETY: capturing; it waits for the last callback to return.
            let _ = unsafe { (f.capture_end)(raw) };
        }
        // SAFETY: no callback runs now; flushing returns every queued frame.
        let _ = unsafe { (f.flush)(raw) };
        // SAFETY: no frame is queued or in a callback.
        let _ = unsafe { (f.revoke_all)(raw) };
        self.frames.clear();
        self.buffers.clear();
        let failed = self
            .shared
            .failed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        failed.map_or(Ok(()), Err)
    }
}

impl Grabbing for VimbaGrabbing {
    fn stop(mut self: Box<Self>) -> Result<(), SdkError> {
        self.finish()
    }
}

impl Drop for VimbaGrabbing {
    fn drop(&mut self) {
        if !self.frames.is_empty() {
            let _ = self.finish();
        }
    }
}

/// `text` as a C string.
fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).expect("no nulls left")
}

/// Where Vimba X keeps its C library: in `VIMBA_X_HOME`'s `api\bin`, and under
/// `ProgramFiles`; then each folder on `PATH`.
fn search(var: &impl Fn(&str) -> Option<OsString>) -> Search {
    let bin = |home: &Path| home.join("api").join("bin").join(LIBRARY);
    let mut places = Vec::new();
    if let Some(home) = folder(var, "VIMBA_X_HOME") {
        let path = bin(&home);
        places.push(Place {
            path,
            from: "VIMBA_X_HOME",
        });
    }
    if let Some(programs) = folder(var, "ProgramFiles") {
        let path = bin(&programs.join("Allied Vision").join("Vimba X"));
        places.push(Place {
            path,
            from: "ProgramFiles",
        });
    }
    Search {
        sdk: SDK,
        library: LIBRARY,
        variable: VARIABLE,
        install: "https://www.alliedvision.com/en/products/software/vimba-x-sdk/",
        places,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Scratch;

    #[test]
    fn vimba_x_is_looked_for_in_its_home_then_on_path() {
        let var = |name: &str| match name {
            "VIMBA_X_HOME" => Some(OsString::from(r"D:\Vimba X")),
            "ProgramFiles" => Some(OsString::from(r"C:\Program Files")),
            "PATH" => Some(OsString::from(r"C:\Windows")),
            _ => None,
        };
        let places = search(&var).places(&var);
        let found: Vec<_> = places.iter().map(|p| (p.path.clone(), p.from)).collect();
        let at = |path: &str| PathBuf::from(path).join(LIBRARY);
        assert_eq!(
            found,
            [
                (at(r"D:\Vimba X\api\bin"), "VIMBA_X_HOME"),
                (
                    at(r"C:\Program Files\Allied Vision\Vimba X\api\bin"),
                    "ProgramFiles"
                ),
                (at(r"C:\Windows"), "PATH"),
            ]
        );
    }

    #[test]
    fn without_vimba_x_the_error_says_where_it_looked_and_how_to_get_it() {
        let scratch = Scratch::new("no-vimba");
        let home = scratch.0.join("Vimba X");
        let var = |name: &str| (name == "VIMBA_X_HOME").then(|| home.clone().into_os_string());
        let message = VimbaX::load_from(&var)
            .err()
            .expect("not loaded")
            .to_string();
        let looked = format!(
            "isn't at {} (VIMBA_X_HOME)",
            home.join(r"api\bin\VmbC.dll").display()
        );
        assert!(message.starts_with("Vimba X isn't installed"), "{message}");
        assert!(message.contains(&looked), "{message}");
        assert!(message.contains("set TETERA_VIMBA_LIBRARY"), "{message}");
    }

    fn transport(name: &str, path: &str) -> Transport {
        Transport {
            id: name.into(),
            name: name.into(),
            vendor: "Allied Vision".into(),
            version: "1.0".into(),
            path: path.into(),
        }
    }

    #[test]
    fn without_its_transport_layer_the_simulator_says_how_to_turn_it_on() {
        let scratch = Scratch::new("no-simulator");
        let cti = scratch.0.join("cti");
        std::fs::create_dir_all(&cti).expect("a folder");
        std::fs::write(cti.join(SIMULATOR), "").expect("written");
        let usb = transport("AVT USB3 TL", r"C:\x\cti\VimbaUSBTL.cti");
        let off = simulator(std::slice::from_ref(&usb), &scratch.0).expect_err("off");
        let message = off.to_string();
        assert!(
            message.starts_with("Vimba X's simulated cameras are off"),
            "{message}"
        );
        assert!(message.contains("(it loaded AVT USB3 TL)"), "{message}");
        assert!(
            message.contains(&format!("Add {} to the CtiPaths", cti.display())),
            "{message}"
        );
        assert!(message.contains(r"api\bin\VmbC.xml"), "{message}");
        assert!(
            message.contains(&cti.join(SIMULATOR).display().to_string()),
            "{message}"
        );
        let on = transport(
            "AVT Camera Simulator TL",
            &cti.join(SIMULATOR).display().to_string(),
        );
        let both = [usb, on.clone()];
        assert_eq!(simulator(&both, &scratch.0), Ok(&on));
    }

    #[test]
    fn without_its_file_the_simulator_says_to_install_vimba_x_again() {
        let scratch = Scratch::new("no-simulator-file");
        let off = simulator(&[], &scratch.0).expect_err("off").to_string();
        assert!(off.contains("VmbC loaded none"), "{off}");
        assert!(
            off.contains("it comes with Vimba X, so install it again"),
            "{off}"
        );
    }

    #[test]
    fn a_failed_call_is_named_with_vimba_xs_name_for_its_code() {
        let error = check("VmbCameraOpen", -27).expect_err("failed").to_string();
        assert_eq!(
            error,
            "Vimba X's VmbCameraOpen failed with error -27 (0xffffffe5): InUse"
        );
        assert_eq!(error_name(-40), "InsufficientBufferCount");
        assert_eq!(error_name(-41), "");
        assert_eq!(error_name(1), "");
    }

    #[test]
    fn a_copy_of_the_simulator_gets_its_own_cameras() {
        let xml = "<Settings>\n<!-- An example: <SynchronizeOpenState>True</SynchronizeOpenState> -->\n\
                   <Cameras>\n<Camera name=\"Cam1\"/>\n</Cameras>\n\
                   <SynchronizeOpenState>True</SynchronizeOpenState>\n</Settings>";
        let ours = "<Camera name=\"Ours\" preset=\"G1-510c\"/>";
        let copy = simulator_xml(xml, ours, false).expect("rewritten");
        assert!(
            copy.contains("<Cameras>\n<Camera name=\"Ours\" preset=\"G1-510c\"/>\n"),
            "{copy}"
        );
        assert!(!copy.contains("Cam1"), "{copy}");
        assert!(
            copy.contains("<SynchronizeOpenState>False</SynchronizeOpenState>\n</Settings>"),
            "{copy}"
        );
        assert!(
            copy.contains("An example: <SynchronizeOpenState>True<"),
            "{copy}"
        );
        assert_eq!(simulator_xml("<Settings/>", ours, true), None);
    }

    #[test]
    fn the_structs_are_the_sizes_vmbc_expects() {
        assert_eq!(size_of::<CameraInfoRaw>(), 80);
        assert_eq!(size_of::<TransportInfoRaw>(), 64);
        assert_eq!(size_of::<FeatureInfoRaw>(), 88);
        assert_eq!(size_of::<Frame>(), 112);
    }
}
