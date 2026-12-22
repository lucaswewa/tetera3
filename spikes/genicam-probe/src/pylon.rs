//! Basler's pylon, through its C API (PylonC), and its camera emulator.
//!
//! - **Where:** pylon's installer puts `PylonC_v10.dll` in `Runtime\x64`, beside the
//!   `Development` folder `PYLON_DEV_DIR` names, under `%ProgramFiles%\Basler\pylon`, and
//!   adds that folder to `PATH`. `TETERA_PYLON_LIBRARY` names the DLL elsewhere.
//! - **The emulator** is a transport layer beside it, `PylonCamEmu_v12_TL.dll`. pylon
//!   makes as many emulated cameras as `PYLON_CAMEMU` says, read when it initialises, so
//!   the variable must be in the process's environment before pylon loads.
//! - **[`Pylon::cameras`]** lists the cameras; **[`Pylon::open`]** opens one, as a
//!   [`PylonCamera`]: its features by name, through its node map, and its frames, grabbed
//!   on a thread of their own.
//! - **pylon stays initialised** while a camera is open, or while it lists them.

#![allow(unsafe_code)]

use std::ffi::{CStr, CString, OsString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;

use crate::camera::{self, Camera, CameraInfo, Deliver, Feature, Grabbed, Grabbing, Kind};
use crate::load::{Loaded, Place, Search, folder, one_at_a_time};
use crate::{SdkError, file_version};

const SDK: &str = "pylon";
/// The DLL's name.
pub const LIBRARY: &str = "PylonC_v10.dll";
/// The variable that names the DLL in place of the search.
pub const VARIABLE: &str = "TETERA_PYLON_LIBRARY";
/// The variable that says how many emulated cameras pylon makes.
pub const CAMEMU: &str = "PYLON_CAMEMU";
/// The emulator's device class, as pylon lists its cameras.
pub const EMULATOR_CLASS: &str = "BaslerCamEmu";
/// How long the grab waits for a frame before looking again.
const WAIT_MS: u32 = 200;
/// `PYLONC_ACCESS_MODE_CONTROL | PYLONC_ACCESS_MODE_STREAM`.
const CONTROL_AND_STREAM: i32 = 1 | 2;
/// `EPylonGrabStatus`'s `Grabbed`.
const GRABBED: i32 = 2;
/// `PylonGrabResult_t`'s block id when the camera gives none valid.
const NO_BLOCK_ID: u64 = u64::MAX;

/// A handle of pylon's (`PYLON_DEVICE_HANDLE`, `NODE_HANDLE` and the like).
type Handle = *mut c_void;
/// `PylonDeviceRemCb_t`, which pylon calls when a camera has gone.
type RemovalCallback = unsafe extern "system" fn(Handle);

/// `PylonGrabResult_t`, field for field, aligned as pylon packs it (8).
#[repr(C)]
struct GrabResult {
    context: *const c_void,
    buffer: Handle,
    data: *const c_void,
    status: i32,
    payload_type: i32,
    pixel_type: u32,
    time_stamp: u64,
    size_x: i32,
    size_y: i32,
    offset_x: i32,
    offset_y: i32,
    padding_x: i32,
    padding_y: i32,
    payload_size: u64,
    error_code: u32,
    block_id: u64,
}

macro_rules! functions {
    ($($field:ident: $name:literal fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        /// pylon's functions, as `PylonC.h` and `GenApiC.h` declare them.
        struct Functions {
            $($field: unsafe extern "system" fn($($arg),*) $(-> $ret)?,)*
        }

        impl Functions {
            fn load(loaded: &Loaded) -> Result<Functions, SdkError> {
                Ok(Functions {
                    // SAFETY: each type is its function's in pylon's headers, with
                    // GENAPIC_RESULT an HRESULT (32 bits), size_t a usize, _Bool a bool,
                    // the enums C ints, and handles pointers. `extern "system"` is
                    // PYLONC_CC and GENAPIC_CC, `__stdcall`, which x64 takes as its one
                    // calling convention.
                    $($field: unsafe { loaded.function($name) }?,)*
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
    to_string: "PylonDeviceFeatureToString" fn(Handle, *const c_char, *mut c_char, *mut usize) -> i32;
    from_string: "PylonDeviceFeatureFromString" fn(Handle, *const c_char, *const c_char) -> i32;
    execute: "PylonDeviceExecuteCommandFeature" fn(Handle, *const c_char) -> i32;
    node_map: "PylonDeviceGetNodeMap" fn(Handle, *mut Handle) -> i32;
    node: "GenApiNodeMapGetNode" fn(Handle, *const c_char, *mut Handle) -> i32;
    category_count: "GenApiCategoryGetNumFeatures" fn(Handle, *mut usize) -> i32;
    category_at: "GenApiCategoryGetFeatureByIndex" fn(Handle, usize, *mut Handle) -> i32;
    node_name: "GenApiNodeGetName" fn(Handle, *mut c_char, *mut usize) -> i32;
    node_type: "GenApiNodeGetType" fn(Handle, *mut i32) -> i32;
    node_access: "GenApiNodeGetAccessMode" fn(Handle, *mut i32) -> i32;
    node_text: "GenApiNodeToString" fn(Handle, *mut c_char, *mut usize) -> i32;
    int_min: "GenApiIntegerGetMin" fn(Handle, *mut i64) -> i32;
    int_max: "GenApiIntegerGetMax" fn(Handle, *mut i64) -> i32;
    int_inc: "GenApiIntegerGetInc" fn(Handle, *mut i64) -> i32;
    float_min: "GenApiFloatGetMin" fn(Handle, *mut f64) -> i32;
    float_max: "GenApiFloatGetMax" fn(Handle, *mut f64) -> i32;
    float_unit: "GenApiFloatGetUnit" fn(Handle, *mut c_char, *mut usize) -> i32;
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
    f: Functions,
    path: PathBuf,
    // Kept loaded while its functions are.
    _library: libloading::Library,
}

impl Pylon {
    /// Finds and loads pylon's C library, as this process's environment says.
    pub fn load() -> Result<Arc<Pylon>, SdkError> {
        Pylon::load_from(&|name| std::env::var_os(name)).map(Arc::new)
    }

    fn load_from(var: &impl Fn(&str) -> Option<OsString>) -> Result<Pylon, SdkError> {
        let loaded = search(var).load(var)?;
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
        file_version(&self.path)
    }

    /// How many emulated cameras pylon makes in this process, or why it makes none.
    pub fn emulator(&self) -> Result<u32, SdkError> {
        let folder = self.path.parent().unwrap_or(Path::new(""));
        emulator(&|name| std::env::var_os(name), folder)
    }

    /// The cameras pylon finds: real ones, and the emulator's.
    pub fn cameras(self: &Arc<Self>) -> Result<Vec<CameraInfo>, SdkError> {
        let _session = Session::start(self)?;
        self.enumerate()
    }

    fn enumerate(&self) -> Result<Vec<CameraInfo>, SdkError> {
        let mut count = 0;
        // SAFETY: pylon is initialised, and `count` is a size_t to write.
        self.check("PylonEnumerateDevices", unsafe {
            (self.f.enumerate)(&mut count)
        })?;
        (0..count).map(|index| self.info(index)).collect()
    }

    /// The camera at `index` of those last enumerated.
    fn info(&self, index: usize) -> Result<CameraInfo, SdkError> {
        let mut info = std::ptr::null_mut();
        // SAFETY: `index` is below the count enumerated; `info` is a handle to write.
        self.check("PylonGetDeviceInfoHandle", unsafe {
            (self.f.info)(index, &mut info)
        })?;
        let value = |name: &str| {
            let name = c(name);
            // SAFETY: `info` is the handle pylon gave, `name` a C string, and `text`
            // writes no more than the length it's given.
            self.text(
                "PylonDeviceInfoGetPropertyValueByName",
                |buffer, length| unsafe {
                    (self.f.info_value)(info, name.as_ptr(), buffer, length)
                },
            )
        };
        let serial = value("SerialNumber")?;
        Ok(CameraInfo {
            id: serial.clone(),
            serial,
            model: value("ModelName")?,
            name: value("FriendlyName")?,
            transport: value("DeviceClass")?,
        })
    }

    /// Opens the camera with the serial number `serial`, or the first pylon finds, to
    /// control it and grab from it.
    pub fn open(self: &Arc<Self>, serial: Option<&str>) -> Result<PylonCamera, SdkError> {
        let session = Session::start(self)?;
        let cameras = self.enumerate()?;
        let found = (cameras.iter()).position(|info| serial.is_none_or(|s| info.serial == s));
        let Some(index) = found else {
            let detail = match serial {
                Some(serial) => format!("no camera has the serial number {serial}"),
                None => "there's no camera".to_owned(),
            };
            let (sdk, function, code) = (SDK, "PylonCreateDeviceByIndex", 0);
            return Err(SdkError::Failed {
                sdk,
                function,
                code,
                detail,
            });
        };
        let mut handle = std::ptr::null_mut();
        // SAFETY: `index` is a camera's, of those just enumerated.
        self.check("PylonCreateDeviceByIndex", unsafe {
            (self.f.create)(index, &mut handle)
        })?;
        let device = Device {
            session,
            handle,
            opened: false,
        };
        let mut device = device;
        // SAFETY: the device was just created, and isn't open.
        let opened = unsafe { (self.f.open)(device.handle, CONTROL_AND_STREAM) };
        self.check("PylonDeviceOpen", opened)?;
        device.opened = true;
        let mut map = std::ptr::null_mut();
        // SAFETY: the device is open; `map` is a handle to write.
        self.check("PylonDeviceGetNodeMap", unsafe {
            (self.f.node_map)(device.handle, &mut map)
        })?;
        let info = cameras[index].clone();
        Ok(PylonCamera {
            device: Arc::new(device),
            map,
            info,
            removal: std::sync::Mutex::new(None),
        })
    }

    /// `Ok` if `code`, from `function`, is 0, or else an error with pylon's own message.
    fn check(&self, function: &'static str, code: i32) -> Result<(), SdkError> {
        if code == 0 {
            return Ok(());
        }
        // SAFETY: the message is written into the buffer, at most its length.
        let detail = self.text("", |buffer, length| unsafe {
            (self.f.last_error)(buffer, length)
        });
        Err(SdkError::Failed {
            sdk: SDK,
            function,
            code,
            detail: detail.unwrap_or_default(),
        })
    }

    /// The text `get` writes, given a buffer and its length.
    fn text(
        &self,
        function: &'static str,
        get: impl Fn(*mut c_char, *mut usize) -> i32,
    ) -> Result<String, SdkError> {
        let mut buffer = vec![0 as c_char; 4096];
        let mut length = buffer.len();
        let code = get(buffer.as_mut_ptr(), &mut length);
        if code != 0 && !function.is_empty() {
            self.check(function, code)?;
        }
        // SAFETY: the buffer was zeroed, and pylon ends what it writes with a null.
        let text = unsafe { CStr::from_ptr(buffer.as_ptr()) };
        Ok(text.to_string_lossy().into_owned())
    }
}

/// How many emulated cameras `PYLON_CAMEMU` asks for, or how to turn the emulator on,
/// with pylon's library in `folder`.
fn emulator(var: &impl Fn(&str) -> Option<OsString>, folder: &Path) -> Result<u32, SdkError> {
    let transport = std::fs::read_dir(folder).ok().and_then(|entries| {
        let names = entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok());
        names
            .into_iter()
            .find(|name| name.starts_with("PylonCamEmu"))
    });
    let how = match (transport, var(CAMEMU)) {
        (None, _) => format!(
            "its transport layer, PylonCamEmu_*_TL.dll, isn't in {}: install pylon with \
             its camera emulator",
            folder.display()
        ),
        (Some(_), None) => format!(
            "{CAMEMU} isn't set. Set it to how many cameras to emulate, such as \
             `$env:{CAMEMU} = '2'` in PowerShell, before the process starts: pylon reads \
             it when it initialises"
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

/// pylon initialised, until it's dropped.
struct Session(Arc<Pylon>);

impl Session {
    fn start(pylon: &Arc<Pylon>) -> Result<Session, SdkError> {
        let _starting = one_at_a_time();
        // SAFETY: it takes no arguments; the session's drop matches it with
        // PylonTerminate, as pylon counts them.
        pylon.check("PylonInitialize", unsafe { (pylon.f.initialize)() })?;
        Ok(Session(Arc::clone(pylon)))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _stopping = one_at_a_time();
        // SAFETY: it matches the session's PylonInitialize; logging stays up, for the
        // next session.
        let _ = unsafe { (self.0.f.terminate)(false) };
    }
}

/// A camera's handle, closed when the last of the camera and its grab has gone.
struct Device {
    session: Session,
    handle: Handle,
    opened: bool,
}

// SAFETY: pylon's handles may be used from any thread. The grab's thread uses the
// device's stream grabber, which nothing else does, and asks the device only to start and
// stop acquiring.
unsafe impl Send for Device {}
// SAFETY: as above: pylon's device functions may be called from several threads.
unsafe impl Sync for Device {}

impl Device {
    fn pylon(&self) -> &Pylon {
        &self.session.0
    }

    fn execute(&self, feature: &str) -> Result<(), SdkError> {
        let name = c(feature);
        // SAFETY: the device is open, and `name` a C string.
        let code = unsafe { (self.pylon().f.execute)(self.handle, name.as_ptr()) };
        self.pylon().check("PylonDeviceExecuteCommandFeature", code)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        let f = &self.pylon().f;
        if self.opened {
            // SAFETY: the device is open, and nothing uses it any more.
            let _ = unsafe { (f.close)(self.handle) };
        }
        // SAFETY: it was created, is closed, and is destroyed once.
        let _ = unsafe { (f.destroy)(self.handle) };
    }
}

/// An open Basler camera, or one of pylon's emulated cameras.
pub struct PylonCamera {
    device: Arc<Device>,
    /// The device's node map, which lives as long as the device is open.
    map: Handle,
    info: CameraInfo,
    /// The removal callback's handle, while it's registered.
    removal: std::sync::Mutex<Option<usize>>,
}

// SAFETY: as for `Device`: the node map's handle may be used from any thread, and the
// map lives while the device, which the camera holds, is open.
unsafe impl Send for PylonCamera {}
// SAFETY: as above.
unsafe impl Sync for PylonCamera {}

/// GenApi's node types, `EGenApiNodeType`.
const INTEGER: i32 = 0;
const BOOLEAN: i32 = 1;
const FLOAT: i32 = 2;
const COMMAND: i32 = 3;
const STRING: i32 = 4;
const ENUMERATION: i32 = 5;
const CATEGORY: i32 = 7;

/// How many times pylon has said a camera has gone, since the process started.
static REMOVED: AtomicUsize = AtomicUsize::new(0);

/// Where pylon says a camera has gone.
unsafe extern "system" fn removed(_device: Handle) {
    REMOVED.fetch_add(1, Ordering::SeqCst);
}

impl PylonCamera {
    fn pylon(&self) -> &Pylon {
        self.device.pylon()
    }

    /// Asks pylon to say when the camera has gone; [`PylonCamera::removals`] counts what
    /// it said.
    pub fn watch_removal(&self) -> Result<(), SdkError> {
        let mut removal = self.removal.lock().unwrap_or_else(|e| e.into_inner());
        if removal.is_some() {
            return Ok(());
        }
        let mut handle = std::ptr::null_mut();
        // SAFETY: the device is open; the callback has pylon's type and lives as long as
        // the program; `handle` is a handle to write, deregistered at the camera's drop.
        let code =
            unsafe { (self.pylon().f.watch_removal)(self.device.handle, removed, &mut handle) };
        self.pylon()
            .check("PylonDeviceRegisterRemovalCallback", code)?;
        *removal = Some(handle as usize);
        Ok(())
    }

    /// How many times pylon has said a camera has gone, in this process.
    pub fn removals() -> usize {
        REMOVED.load(Ordering::SeqCst)
    }

    /// The node `name`, or `None` if the camera hasn't it.
    fn node(&self, name: &str) -> Result<Option<Handle>, SdkError> {
        let (name, mut node) = (c(name), std::ptr::null_mut());
        // SAFETY: `map` is the open device's node map, `name` a C string; an unknown name
        // leaves `node` null.
        let code = unsafe { (self.pylon().f.node)(self.map, name.as_ptr(), &mut node) };
        self.pylon().check("GenApiNodeMapGetNode", code)?;
        Ok((!node.is_null()).then_some(node))
    }

    /// The number GenApi's `get` writes, of type `T`, for `node`.
    fn number<T: Default>(
        &self,
        function: &'static str,
        node: Handle,
        get: unsafe extern "system" fn(Handle, *mut T) -> i32,
    ) -> Result<T, SdkError> {
        let mut value = T::default();
        // SAFETY: `node` is a node of the open device's map, of the type `get` asks for;
        // `value` is a T to write.
        let code = unsafe { get(node, &mut value) };
        self.pylon().check(function, code).map(|()| value)
    }

    /// The choices of the enumeration `node` available now.
    fn choices(&self, node: Handle) -> Result<Vec<String>, SdkError> {
        let (pylon, f) = (self.pylon(), &self.pylon().f);
        let count = self.number("GenApiEnumerationGetNumEntries", node, f.entries)?;
        let mut choices = Vec::new();
        for index in 0..count {
            let (mut entry, mut available) = (std::ptr::null_mut(), false);
            // SAFETY: `index` is below the count; `entry` a handle to write.
            let code = unsafe { (f.entry)(node, index, &mut entry) };
            pylon.check("GenApiEnumerationGetEntryByIndex", code)?;
            // SAFETY: `entry` is the entry's handle; `available` a _Bool.
            let code = unsafe { (f.node_available)(entry, &mut available) };
            pylon.check("GenApiNodeIsAvailable", code)?;
            if available {
                // SAFETY: `entry` is an entry's handle, and `text` writes no more than
                // the length it's given.
                let symbolic = pylon.text(
                    "GenApiEnumerationEntryGetSymbolic",
                    |buffer, length| unsafe { (f.symbolic)(entry, buffer, length) },
                );
                choices.push(symbolic?);
            }
        }
        Ok(choices)
    }
}

impl Camera for PylonCamera {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    fn names(&self) -> Result<Vec<String>, SdkError> {
        // The features are the nodes under the `Root` category, as a viewer shows them;
        // the node map holds the registers, converters and aliases behind them too.
        let (pylon, f) = (self.pylon(), &self.pylon().f);
        let mut categories: Vec<Handle> = self.node("Root")?.into_iter().collect();
        let mut names = Vec::new();
        while let Some(category) = categories.pop() {
            let count = self.number("GenApiCategoryGetNumFeatures", category, f.category_count)?;
            for index in 0..count {
                let mut node = std::ptr::null_mut();
                // SAFETY: `index` is below the category's count; `node` a handle to write.
                let code = unsafe { (f.category_at)(category, index, &mut node) };
                pylon.check("GenApiCategoryGetFeatureByIndex", code)?;
                if self.number("GenApiNodeGetType", node, f.node_type)? == CATEGORY {
                    categories.push(node);
                    continue;
                }
                // SAFETY: `node` is the map's, and `text` writes no more than its length.
                let name = pylon.text("GenApiNodeGetName", |buffer, length| unsafe {
                    (f.node_name)(node, buffer, length)
                })?;
                names.push(name);
            }
        }
        names.sort();
        names.dedup();
        Ok(names)
    }

    fn feature(&self, name: &str) -> Result<Option<Feature>, SdkError> {
        let Some(node) = self.node(name)? else {
            return Ok(None);
        };
        let (pylon, f) = (self.pylon(), &self.pylon().f);
        let access = self.number("GenApiNodeGetAccessMode", node, f.node_access)?;
        // EGenApiAccessMode: NI, NA, WO, RO, RW.
        let (readable, writable) = (access == 3 || access == 4, access == 2 || access == 4);
        let kind = match self.number("GenApiNodeGetType", node, f.node_type)? {
            INTEGER if readable => Kind::Integer {
                min: self.number("GenApiIntegerGetMin", node, f.int_min)?,
                max: self.number("GenApiIntegerGetMax", node, f.int_max)?,
                inc: self.number("GenApiIntegerGetInc", node, f.int_inc)?,
            },
            FLOAT if readable => Kind::Float {
                min: self.number("GenApiFloatGetMin", node, f.float_min)?,
                max: self.number("GenApiFloatGetMax", node, f.float_max)?,
                inc: None,
                // SAFETY: `node` is a float's, and `text` writes no more than its length.
                unit: pylon.text("GenApiFloatGetUnit", |buffer, length| unsafe {
                    (f.float_unit)(node, buffer, length)
                })?,
            },
            ENUMERATION if readable => Kind::Enumeration {
                choices: self.choices(node)?,
            },
            INTEGER | FLOAT | ENUMERATION => Kind::Other("unavailable now".into()),
            BOOLEAN => Kind::Boolean,
            COMMAND => Kind::Command,
            STRING => Kind::Text,
            other => Kind::Other(format!("node type {other}")),
        };
        let value = match readable && kind != Kind::Command {
            // SAFETY: `node` is readable, and `text` writes no more than its length.
            true => pylon
                .text("GenApiNodeToString", |buffer, length| unsafe {
                    (f.node_text)(node, buffer, length)
                })
                .ok(),
            false => None,
        };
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
        let (pylon, name) = (self.pylon(), c(name));
        // SAFETY: the device is open, `name` a C string, and `text` writes no more than
        // the length it's given.
        pylon.text("PylonDeviceFeatureToString", |buffer, length| unsafe {
            (pylon.f.to_string)(self.device.handle, name.as_ptr(), buffer, length)
        })
    }

    fn set(&self, name: &str, value: &str) -> Result<(), SdkError> {
        let (name, value) = (c(name), c(value));
        // SAFETY: the device is open, and both are C strings.
        let code = unsafe {
            (self.pylon().f.from_string)(self.device.handle, name.as_ptr(), value.as_ptr())
        };
        self.pylon().check("PylonDeviceFeatureFromString", code)
    }

    fn execute(&self, name: &str) -> Result<(), SdkError> {
        self.device.execute(name)
    }

    fn grab(&self, buffers: usize, deliver: Deliver) -> Result<Box<dyn Grabbing>, SdkError> {
        // pylon's emulator starts in SingleFrame, and gives one frame, then none.
        if self.node("AcquisitionMode")?.is_some() {
            self.set("AcquisitionMode", "Continuous")?;
        }
        let grab = Grab::prepare(&self.device, buffers.max(1))?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("pylon grab".to_owned())
            .spawn({
                let stop = Arc::clone(&stop);
                move || grab.run(&stop, deliver)
            });
        let thread = thread.map_err(|error| SdkError::Failed {
            sdk: SDK,
            function: "a grab thread",
            code: 0,
            detail: error.to_string(),
        })?;
        let thread = Some(thread);
        Ok(Box::new(PylonGrabbing { stop, thread }))
    }
}

impl Drop for PylonCamera {
    fn drop(&mut self) {
        let removal = self
            .removal
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(handle) = removal {
            // SAFETY: the callback was registered on this device, which is still open.
            let _ =
                unsafe { (self.pylon().f.unwatch_removal)(self.device.handle, handle as Handle) };
        }
    }
}

/// A camera grabbing, until it's stopped or dropped.
struct PylonGrabbing {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<(), SdkError>>>,
}

impl PylonGrabbing {
    fn finish(&mut self) -> Result<(), SdkError> {
        self.stop.store(true, Ordering::Relaxed);
        let thread = self.thread.take();
        thread.map_or(Ok(()), |thread| thread.join().unwrap_or(Ok(())))
    }
}

impl Grabbing for PylonGrabbing {
    fn stop(mut self: Box<Self>) -> Result<(), SdkError> {
        self.finish()
    }
}

impl Drop for PylonGrabbing {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// A stream grabber, ready to grab into its buffers.
struct Grab {
    device: Arc<Device>,
    grabber: Handle,
    wait: Handle,
    buffers: Vec<(Vec<u8>, Handle)>,
}

// SAFETY: the grabber, its wait object and its buffers are used only by the grab's
// thread, once it's moved there.
unsafe impl Send for Grab {}

impl Grab {
    fn prepare(device: &Arc<Device>, count: usize) -> Result<Grab, SdkError> {
        let (pylon, f, handle) = (device.pylon(), &device.pylon().f, device.handle);
        let (mut grabber, mut wait, mut size) = (std::ptr::null_mut(), std::ptr::null_mut(), 0);
        // SAFETY: the device is open; channel 0 is its first stream.
        pylon.check("PylonDeviceGetStreamGrabber", unsafe {
            (f.grabber)(handle, 0, &mut grabber)
        })?;
        // SAFETY: `grabber` is the device's, not yet open.
        pylon.check("PylonStreamGrabberOpen", unsafe {
            (f.grabber_open)(grabber)
        })?;
        // From here, the grab's drop closes the grabber, whatever fails.
        let mut grab = Grab {
            device: Arc::clone(device),
            grabber,
            wait: std::ptr::null_mut(),
            buffers: Vec::new(),
        };
        // SAFETY: the grabber is open; `wait` is a handle to write.
        pylon.check("PylonStreamGrabberGetWaitObject", unsafe {
            (f.wait_object)(grabber, &mut wait)
        })?;
        grab.wait = wait;
        // SAFETY: as above; `size` is a size_t to write.
        let code = unsafe { (f.payload_size)(handle, grabber, &mut size) };
        pylon.check("PylonStreamGrabberGetPayloadSize", code)?;
        // SAFETY: the grabber is open, and not yet prepared.
        pylon.check("PylonStreamGrabberSetMaxNumBuffer", unsafe {
            (f.max_buffers)(grabber, count)
        })?;
        // SAFETY: as above.
        let code = unsafe { (f.max_buffer_size)(grabber, size) };
        pylon.check("PylonStreamGrabberSetMaxBufferSize", code)?;
        // SAFETY: as above.
        pylon.check("PylonStreamGrabberPrepareGrab", unsafe {
            (f.prepare)(grabber)
        })?;
        for index in 0..count {
            let mut buffer = vec![0u8; size];
            let mut registered = std::ptr::null_mut();
            // SAFETY: the buffer lives, unmoved, in `buffers` until it's deregistered;
            // its length is `size`.
            let code =
                unsafe { (f.register)(grabber, buffer.as_mut_ptr().cast(), size, &mut registered) };
            pylon.check("PylonStreamGrabberRegisterBuffer", code)?;
            grab.buffers.push((buffer, registered));
            // SAFETY: it's registered; the context is the buffer's index.
            let code = unsafe { (f.queue)(grabber, registered, index as *const c_void) };
            pylon.check("PylonStreamGrabberQueueBuffer", code)?;
        }
        // SAFETY: the grabber is prepared, with its buffers queued.
        let code = unsafe { (f.start_streaming)(grabber) };
        pylon.check("PylonStreamGrabberStartStreamingIfMandatory", code)?;
        device.execute("AcquisitionStart")?;
        Ok(grab)
    }

    /// Delivers each frame until `stop`, then stops, and returns why it stopped early, if
    /// it did.
    fn run(self, stop: &AtomicBool, mut deliver: Deliver) -> Result<(), SdkError> {
        let (pylon, f) = (self.device.pylon(), &self.device.pylon().f);
        let mut packed = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            let mut ready = false;
            // SAFETY: `wait` is the grabber's wait object; `ready` a _Bool.
            let code = unsafe { (f.wait)(self.wait, WAIT_MS, &mut ready) };
            pylon.check("PylonWaitObjectWait", code)?;
            if !ready {
                continue;
            }
            // SAFETY: a GrabResult is plain data; zero is a valid value.
            let mut result: GrabResult = unsafe { std::mem::zeroed() };
            // SAFETY: the grabber is grabbing; `result` and `ready` are to write.
            let code = unsafe { (f.retrieve)(self.grabber, &mut result, &mut ready) };
            pylon.check("PylonStreamGrabberRetrieveResult", code)?;
            if !ready {
                continue;
            }
            let complete = result.status == GRABBED;
            let (width, height) = (result.size_x.max(0) as u32, result.size_y.max(0) as u32);
            let row = camera::row_bytes(result.pixel_type, width);
            let padding = result.padding_x.max(0) as usize;
            let size = ((row + padding) * height as usize).min(result.payload_size as usize);
            let data = match complete && !result.data.is_null() {
                true => {
                    // SAFETY: pylon filled the result's buffer, one of ours, with
                    // `payload_size` bytes, and it isn't queued again until `deliver` is
                    // done with it.
                    let raw = unsafe { std::slice::from_raw_parts(result.data.cast(), size) };
                    camera::unpadded(raw, row, padding, height as usize, &mut packed)
                }
                false => &[],
            };
            let frame_id = (result.block_id != NO_BLOCK_ID).then_some(result.block_id);
            deliver(Grabbed {
                width,
                height,
                pixel_format: result.pixel_type,
                padding,
                frame_id,
                timestamp: result.time_stamp,
                complete,
                data,
            });
            // SAFETY: the result's buffer is one of ours, done with.
            let code = unsafe { (f.queue)(self.grabber, result.buffer, result.context) };
            pylon.check("PylonStreamGrabberQueueBuffer", code)?;
        }
        Ok(())
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        let f = &self.device.pylon().f;
        let _ = self.device.execute("AcquisitionStop");
        // SAFETY: the grabber is open; cancelling returns every queued buffer.
        let _ = unsafe { (f.cancel)(self.grabber) };
        loop {
            let mut ready = false;
            // SAFETY: a GrabResult is plain data; zero is a valid value.
            let mut result: GrabResult = unsafe { std::mem::zeroed() };
            // SAFETY: as in `run`, emptying the grabber's results.
            let code = unsafe { (f.retrieve)(self.grabber, &mut result, &mut ready) };
            if code != 0 || !ready {
                break;
            }
        }
        // SAFETY: the grabber is cancelled and empty.
        let _ = unsafe { (f.stop_streaming)(self.grabber) };
        // SAFETY: as above.
        let _ = unsafe { (f.finish)(self.grabber) };
        for (_, registered) in &self.buffers {
            // SAFETY: each buffer was registered once, and is no longer queued.
            let _ = unsafe { (f.deregister)(self.grabber, *registered) };
        }
        // SAFETY: the grabber is finished, its buffers deregistered.
        let _ = unsafe { (f.grabber_close)(self.grabber) };
    }
}

/// `text` as a C string.
fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).expect("no nulls left")
}

/// Where pylon's installer puts its C library: beside `PYLON_DEV_DIR`'s folder, and
/// under `ProgramFiles`; then each folder on `PATH`.
fn search(var: &impl Fn(&str) -> Option<OsString>) -> Search {
    let runtime = |pylon: &Path| pylon.join("Runtime").join("x64").join(LIBRARY);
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
    if let Some(programs) = folder(var, "ProgramFiles") {
        let path = runtime(&programs.join("Basler").join("pylon"));
        places.push(Place {
            path,
            from: "ProgramFiles",
        });
    }
    Search {
        sdk: SDK,
        library: LIBRARY,
        variable: VARIABLE,
        install: "https://www.baslerweb.com/pylon",
        places,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Scratch;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            let found = pairs.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn pylon_is_looked_for_where_its_installer_puts_it_then_on_path() {
        let var = env(&[
            ("PYLON_DEV_DIR", r"D:\pylon\Development\"),
            ("ProgramFiles", r"C:\Program Files"),
            (
                "PATH",
                r"C:\Windows;C:\Program Files\Basler\pylon\Runtime\x64\",
            ),
        ]);
        let places = search(&var).places(&var);
        let found: Vec<_> = places.iter().map(|p| (p.path.clone(), p.from)).collect();
        let at = |path: &str| PathBuf::from(path).join(LIBRARY);
        assert_eq!(
            found,
            [
                (at(r"D:\pylon\Runtime\x64"), "PYLON_DEV_DIR"),
                (
                    at(r"C:\Program Files\Basler\pylon\Runtime\x64"),
                    "ProgramFiles"
                ),
                (at(r"C:\Windows"), "PATH"),
            ]
        );
    }

    #[test]
    fn without_pylon_the_error_says_where_it_looked_and_how_to_get_it() {
        let scratch = Scratch::new("no-pylon");
        let (dev, programs) = (scratch.0.join("pylon").join("Development"), &scratch.0);
        let (dev, programs) = (dev.display().to_string(), programs.display().to_string());
        let pairs = [
            ("PYLON_DEV_DIR", dev.as_str()),
            ("ProgramFiles", programs.as_str()),
            ("PATH", programs.as_str()),
        ];
        let var = env(&pairs);
        let message = Pylon::load_from(&var)
            .err()
            .expect("not loaded")
            .to_string();
        let runtime = scratch.0.join(r"pylon\Runtime\x64\PylonC_v10.dll");
        let looked = format!("isn't at {} (PYLON_DEV_DIR)", runtime.display());
        let program_files = scratch.0.join(r"Basler\pylon\Runtime\x64\PylonC_v10.dll");
        let looked_too = format!("nor at {} (ProgramFiles)", program_files.display());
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
}
