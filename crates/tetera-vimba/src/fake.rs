//! A fake of VmbC, for the unit tests: [`functions`], VmbC's functions as
//! [`Functions`] holds them, over cameras of P2.03's [`FakeSdk`], so that the crate's own
//! code runs as it does on VmbC, from `VmbStartup` to the frame callback, without loading
//! it.
//!
//! - **One test at a time.** VmbC's state is the process's, and so is the fake's: a test
//!   that uses it holds a [`Rig`], which keeps every other such test out, and finds the fake
//!   as it was made.
//! - **Cameras.** [`Rig::plug`] lists a `FakeSdk`'s camera; `VmbCameraOpen` opens it,
//!   refusing a second open with `InUse`, as VmbC does in one process. The `Lost` the fake
//!   gives the camera raises VmbC's camera discovery event, `Missing`, as VmbC raises it for
//!   a camera gone from its bus; [`Rig::raise`] raises any.
//! - **Frames.** `AcquisitionStart` starts the fake camera's grab. Each of its frames is
//!   copied into the frame at the head of the capture queue, its rows without their padding,
//!   as VmbC hands frames, and handed to the frame's callback on the grab's thread; with no
//!   frame queued, it is lost. `VmbCaptureEnd` stops the grab, waiting for a callback that
//!   runs. A stream that fails hands back its frame in flight incomplete, and refuses every
//!   frame queued after.
//! - **Faults.** [`Rig::fail`] makes a function's next call fail with a code.

#![allow(unsafe_code)]

use crate::api::{
    self, BAD_HANDLE, BAD_PARAMETER, BOOL, COMMAND, COMPLETE, CameraInfoRaw, ENUM, FLOAT, FULL,
    FeatureInfoRaw, Frame, FrameCallback, Functions, HAS_DIMENSION, HAS_FRAME_ID, HAS_IMAGE_DATA,
    HAS_TIMESTAMP, Handle, IN_USE, INCOMPLETE, INT, INVALID_ACCESS, INVALID_VALUE,
    InvalidationCallback, MORE_DATA, NONE, NOT_FOUND, RAW, STRING, SUCCESS, SYSTEM,
    TransportInfoRaw, VersionInfo, WRONG_TYPE,
};
use crate::sdk::Vimba;
use crate::vimba::{Session, VimbaX};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::{CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_core::{Error, ErrorKind};
use tetera_genicam::fake::FakeSdk;
use tetera_genicam::{
    Deliver, Delivery, FeatureInfo, FeatureType, FeatureValue, GenicamDevice, GenicamSdk, Grabbed,
    Grabbing, Lost, pixels,
};

/// `VmbErrorDeviceNotOpen`.
pub(crate) const NOT_OPEN: i32 = -5;
/// `VmbErrorStructSize`.
const STRUCT_SIZE: i32 = -8;
/// `VmbErrorOther`.
pub(crate) const OTHER: i32 = -13;
/// `VmbErrorInvalidCall`.
const INVALID_CALL: i32 = -15;
/// `VmbErrorNotSupported`.
const NOT_SUPPORTED: i32 = -18;
/// `VmbErrorIO`: what a frame's queueing gives once its stream has failed.
pub(crate) const IO: i32 = -20;
/// `VmbFrameStatusTooSmall`.
const TOO_SMALL: i32 = -2;

/// Where the fake says VmbC was loaded from.
pub(crate) const PATH: &str = r"C:\Fake\Vimba X\api\bin\VmbC.dll";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The fake's state, the process's as VmbC's is.
static STATE: Mutex<State> = Mutex::new(State::new());
/// Held by the test that uses the fake.
static TESTS: Mutex<()> = Mutex::new(());
/// Held while the discovery event is told, as VmbC tells one at a time.
static EVENTS: Mutex<()> = Mutex::new(());

fn state() -> MutexGuard<'static, State> {
    lock(&STATE)
}

/// A camera opened, by its handle.
struct Open {
    id: String,
    device: Arc<Mutex<Box<dyn GenicamDevice>>>,
    /// The frames announced, by their addresses.
    announced: Vec<usize>,
    /// The frames queued, in order, with their callbacks.
    queue: VecDeque<(usize, Option<FrameCallback>)>,
    capturing: bool,
    /// Between `AcquisitionStart` and `AcquisitionStop`.
    acquiring: Arc<AtomicBool>,
    grab: Option<Box<dyn Grabbing>>,
    /// Its stream failed: every frame queued from now on is refused.
    broken: bool,
}

struct State {
    started: u32,
    startups: Vec<Option<String>>,
    cameras: Vec<FakeSdk>,
    /// Each transport layer's ID, name, vendor, version and file.
    transports: Vec<[String; 5]>,
    /// Every string handed out, kept until the fake is made again.
    strings: BTreeMap<String, CString>,
    open: BTreeMap<usize, Open>,
    handles: usize,
    selector: String,
    notifying: BTreeSet<String>,
    registered: Option<(InvalidationCallback, usize)>,
    registrations: u32,
    /// The discovery event's camera and type, as its features read.
    event: (String, String),
    fail: Vec<(&'static str, i32)>,
    calls: Vec<String>,
    /// What VmbShutdown waits for, once, if a test holds it.
    hold: Option<Receiver<()>>,
    /// The code VmbC gives for a feature the camera hasn't: `NotFound`, as on the
    /// simulator, or `NotImplemented`, as on a real camera whose description declares it.
    absent: i32,
}

impl State {
    const fn new() -> Self {
        Self {
            started: 0,
            startups: Vec::new(),
            cameras: Vec::new(),
            transports: Vec::new(),
            strings: BTreeMap::new(),
            open: BTreeMap::new(),
            handles: 0,
            selector: String::new(),
            notifying: BTreeSet::new(),
            registered: None,
            registrations: 0,
            event: (String::new(), String::new()),
            fail: Vec::new(),
            calls: Vec::new(),
            hold: None,
            absent: NOT_FOUND,
        }
    }

    /// `text` as a C string the fake keeps.
    fn text(&mut self, text: &str) -> *const c_char {
        let kept = self.strings.entry(text.to_owned());
        kept.or_insert_with(|| api::c(text)).as_ptr()
    }

    /// The code a test asked `function`'s next call to fail with.
    fn failing(&mut self, function: &str) -> Option<i32> {
        let at = self.fail.iter().position(|(f, _)| *f == function)?;
        Some(self.fail.remove(at).1)
    }

    /// What VmbC says of a feature.
    fn info(&mut self, info: &FeatureInfo) -> FeatureInfoRaw {
        let unit = match &info.kind {
            FeatureType::Float { unit, .. } => unit.clone(),
            _ => String::new(),
        };
        let label = info.label.clone().unwrap_or_else(|| info.name.clone());
        FeatureInfoRaw {
            name: self.text(&info.name),
            category: self.text("/Fake"),
            display_name: self.text(&label),
            tooltip: self.text(info.help.as_deref().unwrap_or("")),
            description: self.text(""),
            sfnc_namespace: self.text("Standard"),
            unit: self.text(&unit),
            representation: self.text(""),
            data_type: data_type(&info.kind),
            flags: u32::from(info.readable) | u32::from(info.writable) << 1,
            polling_time: 0,
            visibility: 1,
            streamable: 0,
            has_selected: 0,
        }
    }
}

/// VmbC's type of a feature of `kind`.
fn data_type(kind: &FeatureType) -> u32 {
    match kind {
        FeatureType::Integer { .. } => INT,
        FeatureType::Float { .. } => FLOAT,
        FeatureType::Enumeration { .. } => ENUM,
        FeatureType::Boolean => BOOL,
        FeatureType::Command => COMMAND,
        FeatureType::Text { .. } => STRING,
        FeatureType::Other(_) => RAW,
    }
}

/// The code VmbC would give for the fake camera's error `e`.
fn code(e: &Error) -> i32 {
    let said = e.message();
    match e.kind() {
        ErrorKind::NotFound => NOT_FOUND,
        ErrorKind::Busy => IN_USE,
        ErrorKind::InvalidArgument => INVALID_VALUE,
        _ if said.contains("gone") => NOT_OPEN,
        _ if said.contains("no feature") => NOT_FOUND,
        _ if said.contains("writable") || said.contains("doesn't read") => INVALID_ACCESS,
        _ if ["doesn't take", " takes ", "refused"]
            .iter()
            .any(|v| said.contains(v)) =>
        {
            INVALID_VALUE
        }
        _ => OTHER,
    }
}

/// Runs `call`, as `function`, unless a test asked it to fail: its code.
fn answer(function: &'static str, call: impl FnOnce() -> Result<(), i32>) -> i32 {
    if let Some(code) = state().failing(function) {
        return code;
    }
    match call() {
        Ok(()) => SUCCESS,
        Err(code) => code,
    }
}

/// Writes `value` at `at`: `BadParameter` if it's null.
///
/// # Safety
///
/// `at` is null, or a `T` to write.
unsafe fn put<T>(at: *mut T, value: T) -> Result<(), i32> {
    if at.is_null() {
        return Err(BAD_PARAMETER);
    }
    // SAFETY: the caller gives a T to write.
    unsafe { at.write(value) };
    Ok(())
}

/// The text of the C string at `at`.
///
/// # Safety
///
/// `at` is null, or a C string.
unsafe fn text(at: *const c_char) -> String {
    // SAFETY: as the caller says.
    unsafe { api::text(at) }
}

/// Fills a list as VmbC's list functions do: its count, then as many of `items` as there is
/// room for; `MoreData` if they don't all fit.
///
/// # Safety
///
/// `list` is null, or room for `length` items; `found` a u32 to write.
unsafe fn fill<T>(
    items: Vec<T>,
    list: *mut T,
    length: u32,
    found: *mut u32,
    size: u32,
) -> Result<(), i32> {
    if size as usize != size_of::<T>() {
        return Err(STRUCT_SIZE);
    }
    let count = items.len() as u32;
    // SAFETY: as the caller says.
    unsafe { put(found, count) }?;
    if list.is_null() {
        return Ok(());
    }
    for (i, item) in items.into_iter().take(length as usize).enumerate() {
        // SAFETY: as the caller says: `i` is less than `length`.
        unsafe { list.wrapping_add(i).write(item) };
    }
    if length < count {
        Err(MORE_DATA)
    } else {
        Ok(())
    }
}

/// The camera opened as `camera`.
fn device(camera: Handle) -> Result<Arc<Mutex<Box<dyn GenicamDevice>>>, i32> {
    let s = state();
    s.open
        .get(&(camera as usize))
        .map(|o| o.device.clone())
        .ok_or(BAD_HANDLE)
}

/// What the camera `camera` says of its feature at `name`.
///
/// # Safety
///
/// `name` is a C string.
unsafe fn feature(camera: Handle, name: *const c_char) -> Result<FeatureInfo, i32> {
    let device = device(camera)?;
    // SAFETY: as the caller says.
    let name = unsafe { text(name) };
    let found = lock(&device).feature(&name);
    match found {
        Ok(Some(info)) => Ok(info),
        Ok(None) => Err(state().absent),
        Err(e) => Err(code(&e)),
    }
}

/// The value of the feature at `name` of the camera `camera`.
///
/// # Safety
///
/// `name` is a C string.
unsafe fn get(camera: Handle, name: *const c_char) -> Result<FeatureValue, i32> {
    let device = device(camera)?;
    // SAFETY: as the caller says.
    let name = unsafe { text(name) };
    let got = lock(&device).get(&name);
    got.map_err(|e| code(&e))
}

/// Sets the feature at `name` of the camera `camera` to `value`.
///
/// # Safety
///
/// `name` is a C string.
unsafe fn set(camera: Handle, name: *const c_char, value: FeatureValue) -> Result<(), i32> {
    let device = device(camera)?;
    // SAFETY: as the caller says.
    let name = unsafe { text(name) };
    let set = lock(&device).set(&name, &value);
    set.map_err(|e| code(&e))
}

/// Notes `call` among the calls of note, for a test to wait for.
pub(crate) fn note(call: &str) {
    state().calls.push(call.into());
}

/// Tells the discovery event's callback, if it is registered and the event is on, that the
/// camera `id` is `kind`: `Missing`, `Detected`, `Reachable` or `Unreachable`.
pub(crate) fn raise(id: &str, kind: &str) {
    let _one = lock(&EVENTS);
    let registered = {
        let mut s = state();
        s.calls.push(format!("event {kind} {id}"));
        let on = s.notifying.contains("CameraDiscovery");
        let registered = s.registered.filter(|_| on);
        if registered.is_some() {
            s.event = (id.to_owned(), kind.to_owned());
        }
        registered
    };
    if let Some((callback, context)) = registered {
        let name = api::c("EventCameraDiscovery");
        // SAFETY: the callback and its context as they were registered, which their
        // registrant keeps until it unregisters them; the name outlives the call.
        unsafe { callback(SYSTEM, name.as_ptr(), context as *mut c_void) };
    }
}

unsafe extern "system" fn version_query(info: *mut VersionInfo, size: u32) -> i32 {
    answer("VmbVersionQuery", || {
        if size as usize != size_of::<VersionInfo>() {
            return Err(STRUCT_SIZE);
        }
        let version = VersionInfo {
            major: 1,
            minor: 3,
            patch: 2,
        };
        // SAFETY: VmbC's caller gives a VmbVersionInfo_t to write.
        unsafe { put(info, version) }
    })
}

unsafe extern "system" fn startup(path: *const u16) -> i32 {
    answer("VmbStartup", || {
        let path = (!path.is_null()).then(|| {
            let mut wide = Vec::new();
            loop {
                // SAFETY: VmbC's caller gives a wide string ended by a null.
                let unit = unsafe { path.wrapping_add(wide.len()).read() };
                if unit == 0 {
                    break String::from_utf16_lossy(&wide);
                }
                wide.push(unit);
            }
        });
        let mut s = state();
        s.started += 1;
        s.startups.push(path);
        s.calls.push("VmbStartup".into());
        Ok(())
    })
}

unsafe extern "system" fn shutdown() {
    // A test may hold it here, with no lock held, until it lets it go on.
    let hold = state().hold.take();
    if let Some(hold) = hold {
        note("VmbShutdown held");
        let _ = hold.recv();
    }
    let mut s = state();
    s.started = s.started.saturating_sub(1);
    s.calls.push("VmbShutdown".into());
    if !s.open.is_empty() {
        s.calls.push("VmbShutdown with a camera open".into());
    }
}

unsafe extern "system" fn transports(
    list: *mut TransportInfoRaw,
    length: u32,
    found: *mut u32,
    size: u32,
) -> i32 {
    answer("VmbTransportLayersList", || {
        let mut s = state();
        let each = s.transports.clone();
        let raws: Vec<TransportInfoRaw> = (each.iter().enumerate())
            .map(|(i, [id, name, vendor, version, path])| TransportInfoRaw {
                id: s.text(id),
                name: s.text(name),
                model: s.text(name),
                vendor: s.text(vendor),
                version: s.text(version),
                path: s.text(path),
                handle: transport(i),
                kind: 1,
            })
            .collect();
        drop(s);
        // SAFETY: VmbC's caller gives room for `length` items, and a count to write.
        unsafe { fill(raws, list, length, found, size) }
    })
}

/// The handle of the fake's transport layer `i`.
fn transport(i: usize) -> Handle {
    (0x7000 + i * 16) as Handle
}

unsafe extern "system" fn cameras(
    list: *mut CameraInfoRaw,
    length: u32,
    found: *mut u32,
    size: u32,
) -> i32 {
    answer("VmbCamerasList", || {
        let sdks = state().cameras.clone();
        let listed: Vec<_> = (sdks.iter())
            .filter_map(|sdk| sdk.cameras().ok())
            .flatten()
            .collect();
        let mut s = state();
        let raws: Vec<CameraInfoRaw> = (listed.iter())
            .map(|info| CameraInfoRaw {
                id: s.text(&info.id),
                id_extended: s.text(&format!("fake://{}", info.id)),
                name: s.text(&info.name),
                model: s.text(&info.model),
                serial: s.text(&info.serial),
                transport: transport(0),
                interface: std::ptr::null_mut(),
                local_device: std::ptr::null_mut(),
                streams: std::ptr::null(),
                stream_count: 1,
                permitted_access: FULL,
            })
            .collect();
        drop(s);
        // SAFETY: VmbC's caller gives room for `length` items, and a count to write.
        unsafe { fill(raws, list, length, found, size) }
    })
}

unsafe extern "system" fn open(id: *const c_char, access: u32, handle: *mut Handle) -> i32 {
    answer("VmbCameraOpen", || {
        if access != FULL {
            return Err(BAD_PARAMETER);
        }
        // SAFETY: VmbC's caller gives a C string.
        let id = unsafe { text(id) };
        let sdks = state().cameras.clone();
        let sdk = (sdks.iter())
            .find(|sdk| sdk.info().id == id || sdk.serial() == id)
            .ok_or(NOT_FOUND)?;
        let info = sdk.info().clone();
        if state().open.values().any(|open| open.id == info.id) {
            return Err(IN_USE);
        }
        let gone = info.id.clone();
        let lost = Lost::new(move |_| raise(&gone, "Missing"));
        let device = sdk.open(&info, lost).map_err(|e| code(&e))?;
        let mut s = state();
        s.handles += 1;
        let raw = 0x1000 + s.handles * 16;
        s.calls.push(format!("VmbCameraOpen {}", info.id));
        s.open.insert(
            raw,
            Open {
                id: info.id,
                device: Arc::new(Mutex::new(device)),
                announced: Vec::new(),
                queue: VecDeque::new(),
                capturing: false,
                acquiring: Arc::new(AtomicBool::new(false)),
                grab: None,
                broken: false,
            },
        );
        drop(s);
        // SAFETY: VmbC's caller gives a handle to write.
        unsafe { put(handle, raw as Handle) }
    })
}

unsafe extern "system" fn close(camera: Handle) -> i32 {
    answer("VmbCameraClose", || {
        let open = state().open.remove(&(camera as usize));
        let mut open = open.ok_or(BAD_HANDLE)?;
        open.acquiring.store(false, Ordering::Release);
        // Stopped with no lock held, as its grab's thread takes the fake's.
        if let Some(grab) = open.grab.take() {
            let _ = grab.stop();
        }
        state().calls.push(format!("VmbCameraClose {}", open.id));
        Ok(())
    })
}

unsafe extern "system" fn features(
    camera: Handle,
    list: *mut FeatureInfoRaw,
    length: u32,
    found: *mut u32,
    size: u32,
) -> i32 {
    answer("VmbFeaturesList", || {
        let device = device(camera)?;
        let infos: Vec<FeatureInfo> = {
            let device = lock(&device);
            let names = device.names().map_err(|e| code(&e))?;
            (names.iter())
                .filter_map(|name| device.feature(name).ok().flatten())
                .collect()
        };
        let mut s = state();
        // A category first, as VmbC lists them among the features.
        let mut raws = vec![FeatureInfoRaw {
            data_type: NONE,
            ..s.info(&FeatureInfo {
                name: "DeviceControl".into(),
                kind: FeatureType::Other("a category".into()),
                readable: false,
                writable: false,
                label: None,
                help: None,
            })
        }];
        raws.extend(infos.iter().map(|info| s.info(info)));
        drop(s);
        // SAFETY: VmbC's caller gives room for `length` items, and a count to write.
        unsafe { fill(raws, list, length, found, size) }
    })
}

unsafe extern "system" fn feature_info(
    camera: Handle,
    name: *const c_char,
    info: *mut FeatureInfoRaw,
    size: u32,
) -> i32 {
    answer("VmbFeatureInfoQuery", || {
        if size as usize != size_of::<FeatureInfoRaw>() {
            return Err(STRUCT_SIZE);
        }
        // SAFETY: VmbC's caller gives a C string.
        let found = unsafe { feature(camera, name) }?;
        let raw = state().info(&found);
        // SAFETY: VmbC's caller gives a VmbFeatureInfo_t to write.
        unsafe { put(info, raw) }
    })
}

unsafe extern "system" fn access(
    camera: Handle,
    name: *const c_char,
    readable: *mut u8,
    writable: *mut u8,
) -> i32 {
    answer("VmbFeatureAccessQuery", || {
        // SAFETY: VmbC's caller gives a C string.
        let found = unsafe { feature(camera, name) }?;
        // SAFETY: VmbC's caller gives a VmbBool_t to write.
        unsafe { put(readable, u8::from(found.readable)) }?;
        // SAFETY: as above.
        unsafe { put(writable, u8::from(found.writable)) }
    })
}

unsafe extern "system" fn int_get(camera: Handle, name: *const c_char, value: *mut i64) -> i32 {
    answer("VmbFeatureIntGet", || {
        // SAFETY: VmbC's caller gives a C string.
        match unsafe { get(camera, name) }? {
            // SAFETY: VmbC's caller gives a VmbInt64_t to write.
            FeatureValue::Integer(v) => unsafe { put(value, v) },
            _ => Err(WRONG_TYPE),
        }
    })
}

unsafe extern "system" fn int_set(camera: Handle, name: *const c_char, value: i64) -> i32 {
    // SAFETY: VmbC's caller gives a C string.
    answer("VmbFeatureIntSet", || unsafe {
        set(camera, name, FeatureValue::Integer(value))
    })
}

unsafe extern "system" fn int_range(
    camera: Handle,
    name: *const c_char,
    min: *mut i64,
    max: *mut i64,
) -> i32 {
    answer("VmbFeatureIntRangeQuery", || {
        // SAFETY: VmbC's caller gives a C string.
        match unsafe { feature(camera, name) }?.kind {
            FeatureType::Integer {
                min: least,
                max: most,
                ..
            } => {
                // SAFETY: VmbC's caller gives VmbInt64_ts to write.
                unsafe { put(min, least) }?;
                // SAFETY: as above.
                unsafe { put(max, most) }
            }
            _ => Err(WRONG_TYPE),
        }
    })
}

unsafe extern "system" fn int_inc(camera: Handle, name: *const c_char, inc: *mut i64) -> i32 {
    answer("VmbFeatureIntIncrementQuery", || {
        // SAFETY: VmbC's caller gives a C string.
        match unsafe { feature(camera, name) }?.kind {
            // SAFETY: VmbC's caller gives a VmbInt64_t to write.
            FeatureType::Integer { inc: step, .. } => unsafe { put(inc, step) },
            _ => Err(WRONG_TYPE),
        }
    })
}

unsafe extern "system" fn float_get(camera: Handle, name: *const c_char, value: *mut f64) -> i32 {
    answer("VmbFeatureFloatGet", || {
        // SAFETY: VmbC's caller gives a C string.
        match unsafe { get(camera, name) }? {
            // SAFETY: VmbC's caller gives a double to write.
            FeatureValue::Float(v) => unsafe { put(value, v) },
            _ => Err(WRONG_TYPE),
        }
    })
}

unsafe extern "system" fn float_set(camera: Handle, name: *const c_char, value: f64) -> i32 {
    // SAFETY: VmbC's caller gives a C string.
    answer("VmbFeatureFloatSet", || unsafe {
        set(camera, name, FeatureValue::Float(value))
    })
}

unsafe extern "system" fn float_range(
    camera: Handle,
    name: *const c_char,
    min: *mut f64,
    max: *mut f64,
) -> i32 {
    answer("VmbFeatureFloatRangeQuery", || {
        // SAFETY: VmbC's caller gives a C string.
        match unsafe { feature(camera, name) }?.kind {
            FeatureType::Float {
                min: least,
                max: most,
                ..
            } => {
                // SAFETY: VmbC's caller gives doubles to write.
                unsafe { put(min, least) }?;
                // SAFETY: as above.
                unsafe { put(max, most) }
            }
            _ => Err(WRONG_TYPE),
        }
    })
}

unsafe extern "system" fn float_inc(
    camera: Handle,
    name: *const c_char,
    has: *mut u8,
    inc: *mut f64,
) -> i32 {
    answer("VmbFeatureFloatIncrementQuery", || {
        // SAFETY: VmbC's caller gives a C string.
        match unsafe { feature(camera, name) }?.kind {
            FeatureType::Float { inc: step, .. } => {
                // SAFETY: VmbC's caller gives a VmbBool_t and a double to write.
                unsafe { put(has, u8::from(step.is_some())) }?;
                // SAFETY: as above.
                unsafe { put(inc, step.unwrap_or_default()) }
            }
            _ => Err(WRONG_TYPE),
        }
    })
}

unsafe extern "system" fn enum_get(
    camera: Handle,
    name: *const c_char,
    value: *mut *const c_char,
) -> i32 {
    answer("VmbFeatureEnumGet", || {
        let entry = if camera == SYSTEM {
            // SAFETY: VmbC's caller gives a C string.
            match unsafe { text(name) }.as_str() {
                "EventCameraDiscoveryType" => state().event.1.clone(),
                "EventSelector" => state().selector.clone(),
                _ => return Err(NOT_FOUND),
            }
        } else {
            // SAFETY: VmbC's caller gives a C string.
            match unsafe { get(camera, name) }? {
                FeatureValue::Enumeration(entry) => entry,
                _ => return Err(WRONG_TYPE),
            }
        };
        let kept = state().text(&entry);
        // SAFETY: VmbC's caller gives a pointer to write.
        unsafe { put(value, kept) }
    })
}

unsafe extern "system" fn enum_set(
    camera: Handle,
    name: *const c_char,
    value: *const c_char,
) -> i32 {
    answer("VmbFeatureEnumSet", || {
        // SAFETY: VmbC's caller gives C strings.
        let name_text = unsafe { text(name) };
        // SAFETY: as above.
        let value_text = unsafe { text(value) };
        if camera != SYSTEM {
            // SAFETY: as above.
            return unsafe { set(camera, name, FeatureValue::Enumeration(value_text)) };
        }
        let mut s = state();
        match (name_text.as_str(), value_text.as_str()) {
            ("EventSelector", _) => s.selector = value_text,
            ("EventNotification", "On") => {
                let selected = s.selector.clone();
                s.notifying.insert(selected);
            }
            ("EventNotification", "Off") => {
                let selected = s.selector.clone();
                s.notifying.remove(&selected);
            }
            ("EventNotification", _) => return Err(INVALID_VALUE),
            _ => return Err(NOT_FOUND),
        }
        Ok(())
    })
}

unsafe extern "system" fn enum_range(
    camera: Handle,
    name: *const c_char,
    list: *mut *const c_char,
    length: u32,
    found: *mut u32,
) -> i32 {
    answer("VmbFeatureEnumRangeQuery", || {
        // SAFETY: VmbC's caller gives a C string.
        let FeatureType::Enumeration { choices } = unsafe { feature(camera, name) }?.kind else {
            return Err(WRONG_TYPE);
        };
        let mut s = state();
        let entries: Vec<*const c_char> = choices.iter().map(|c| s.text(c)).collect();
        drop(s);
        let size = size_of::<*const c_char>() as u32;
        // SAFETY: VmbC's caller gives room for `length` pointers, and a count to write.
        unsafe { fill(entries, list, length, found, size) }
    })
}

unsafe extern "system" fn enum_available(
    camera: Handle,
    name: *const c_char,
    entry: *const c_char,
    available: *mut u8,
) -> i32 {
    answer("VmbFeatureEnumIsAvailable", || {
        // SAFETY: VmbC's caller gives a C string.
        let FeatureType::Enumeration { choices } = unsafe { feature(camera, name) }?.kind else {
            return Err(WRONG_TYPE);
        };
        // SAFETY: VmbC's caller gives a C string.
        let entry = unsafe { text(entry) };
        // SAFETY: VmbC's caller gives a VmbBool_t to write.
        unsafe { put(available, u8::from(choices.contains(&entry))) }
    })
}

unsafe extern "system" fn string_get(
    camera: Handle,
    name: *const c_char,
    buffer: *mut c_char,
    size: u32,
    filled: *mut u32,
) -> i32 {
    answer("VmbFeatureStringGet", || {
        let value = if camera == SYSTEM {
            // SAFETY: VmbC's caller gives a C string.
            match unsafe { text(name) }.as_str() {
                "EventCameraDiscoveryCameraID" => state().event.0.clone(),
                _ => return Err(NOT_FOUND),
            }
        } else {
            // SAFETY: VmbC's caller gives a C string.
            match unsafe { get(camera, name) }? {
                FeatureValue::Text(value) => value,
                _ => return Err(WRONG_TYPE),
            }
        };
        let needed = value.len() as u32 + 1;
        // SAFETY: VmbC's caller gives a u32 to write.
        unsafe { put(filled, needed) }?;
        if buffer.is_null() {
            return Ok(());
        }
        if size < needed {
            return Err(MORE_DATA);
        }
        for (i, byte) in value.bytes().chain([0]).enumerate() {
            // SAFETY: VmbC's caller gives `size` chars' room, at least `needed`.
            unsafe { buffer.wrapping_add(i).write(byte as c_char) };
        }
        Ok(())
    })
}

unsafe extern "system" fn string_set(
    camera: Handle,
    name: *const c_char,
    value: *const c_char,
) -> i32 {
    answer("VmbFeatureStringSet", || {
        // SAFETY: VmbC's caller gives C strings.
        let value = unsafe { text(value) };
        // SAFETY: as above.
        unsafe { set(camera, name, FeatureValue::Text(value)) }
    })
}

unsafe extern "system" fn string_max(
    camera: Handle,
    name: *const c_char,
    longest: *mut u32,
) -> i32 {
    answer("VmbFeatureStringMaxlengthQuery", || {
        // SAFETY: VmbC's caller gives a C string.
        match unsafe { feature(camera, name) }?.kind {
            // SAFETY: VmbC's caller gives a u32 to write.
            FeatureType::Text { max_len: Some(n) } => unsafe { put(longest, n as u32) },
            FeatureType::Text { max_len: None } => Err(NOT_SUPPORTED),
            _ => Err(WRONG_TYPE),
        }
    })
}

unsafe extern "system" fn bool_get(camera: Handle, name: *const c_char, value: *mut u8) -> i32 {
    answer("VmbFeatureBoolGet", || {
        // SAFETY: VmbC's caller gives a C string.
        match unsafe { get(camera, name) }? {
            // SAFETY: VmbC's caller gives a VmbBool_t to write.
            FeatureValue::Boolean(v) => unsafe { put(value, u8::from(v)) },
            _ => Err(WRONG_TYPE),
        }
    })
}

unsafe extern "system" fn bool_set(camera: Handle, name: *const c_char, value: u8) -> i32 {
    // SAFETY: VmbC's caller gives a C string.
    answer("VmbFeatureBoolSet", || unsafe {
        set(camera, name, FeatureValue::Boolean(value != 0))
    })
}

unsafe extern "system" fn command_run(camera: Handle, name: *const c_char) -> i32 {
    answer("VmbFeatureCommandRun", || {
        // SAFETY: VmbC's caller gives a C string.
        let name = unsafe { text(name) };
        let device = device(camera)?;
        let ran = lock(&device).execute(&name);
        ran.map_err(|e| code(&e))?;
        match name.as_str() {
            "AcquisitionStart" => acquire(camera as usize, &device),
            "AcquisitionStop" => {
                if let Some(open) = state().open.get(&(camera as usize)) {
                    open.acquiring.store(false, Ordering::Release);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    })
}

/// Starts the fake camera's grab, into the frames the camera `camera` has announced.
fn acquire(camera: usize, device: &Mutex<Box<dyn GenicamDevice>>) -> Result<(), i32> {
    let (count, acquiring) = {
        let s = state();
        let open = s.open.get(&camera).ok_or(BAD_HANDLE)?;
        if open.grab.is_some() {
            return Ok(());
        }
        open.acquiring.store(true, Ordering::Release);
        (open.announced.len().max(1), open.acquiring.clone())
    };
    let grab = (lock(device).grab(count, deliverer(camera, acquiring))).map_err(|e| code(&e))?;
    // A grab that has no place, as its camera closed meanwhile, or one it replaces, stops
    // with no lock held, as its thread takes the fake's.
    let left = match state().open.get_mut(&camera) {
        Some(open) => open.grab.replace(grab),
        None => Some(grab),
    };
    drop(left);
    Ok(())
}

/// Where the fake camera's grab delivers: into the frame at the head of the camera's
/// queue, handed to its callback, while the camera captures and acquires.
fn deliverer(camera: usize, acquiring: Arc<AtomicBool>) -> Deliver {
    Box::new(move |delivery: Delivery<'_>| {
        let popped = {
            let mut s = state();
            let Some(open) = s.open.get_mut(&camera) else {
                return;
            };
            if !open.capturing || !acquiring.load(Ordering::Acquire) {
                return;
            }
            if matches!(delivery, Delivery::Failed(_)) {
                open.broken = true;
            }
            open.queue.pop_front()
        };
        // With no frame queued, the camera's frame is lost.
        let Some((frame, callback)) = popped else {
            return;
        };
        let frame = frame as *mut Frame;
        match &delivery {
            // SAFETY: the frame was announced and queued by its grab, which keeps it until
            // it has revoked it, after `VmbCaptureEnd`, which waits for this delivery; and
            // nothing else touches it until its callback queues it again.
            Delivery::Frame(grabbed) => unsafe { copy(frame, grabbed) },
            // SAFETY: as above.
            Delivery::Failed(_) => unsafe { spoil(frame) },
        }
        if let Some(callback) = callback {
            // SAFETY: as above; the callback is the one it was queued with.
            unsafe { callback(camera as Handle, std::ptr::null_mut(), frame) };
        }
    })
}

/// Copies `grabbed` into `frame`, as VmbC fills one: its rows without their padding, and what
/// it says of them; or none, if it came broken or doesn't fit.
///
/// # Safety
///
/// `frame` is a frame to write, with a buffer of `buffer_size` bytes to write.
unsafe fn copy(frame: *mut Frame, grabbed: &Grabbed<'_>) {
    // SAFETY: as the caller says.
    let frame = unsafe { &mut *frame };
    let row = pixels::row_bytes(grabbed.pixel_format, grabbed.width);
    let stride = row + grabbed.padding;
    let height = grabbed.height as usize;
    let size = row * height;
    let whole = height == 0 || grabbed.data.len() >= stride * (height - 1) + row;
    frame.receive_status = if !grabbed.complete || !whole {
        INCOMPLETE
    } else if size > frame.buffer_size as usize {
        TOO_SMALL
    } else {
        COMPLETE
    };
    if frame.receive_status == COMPLETE && row > 0 {
        // SAFETY: as the caller says: the buffer holds `buffer_size` bytes, at least `size`.
        let buffer = unsafe { std::slice::from_raw_parts_mut(frame.buffer.cast::<u8>(), size) };
        for (y, out) in buffer.chunks_exact_mut(row).enumerate() {
            out.copy_from_slice(&grabbed.data[y * stride..y * stride + row]);
        }
    }
    frame.width = grabbed.width;
    frame.height = grabbed.height;
    frame.offset_x = 0;
    frame.offset_y = 0;
    frame.pixel_format = grabbed.pixel_format;
    frame.frame_id = grabbed.frame_id.unwrap_or_default();
    frame.timestamp = grabbed.timestamp;
    frame.image_data = frame.buffer.cast();
    frame.payload_type = 1;
    let id = if grabbed.frame_id.is_some() {
        HAS_FRAME_ID
    } else {
        0
    };
    frame.receive_flags = HAS_DIMENSION | HAS_TIMESTAMP | HAS_IMAGE_DATA | id;
}

/// Marks `frame` as one its stream broke off: incomplete, and saying nothing of itself.
///
/// # Safety
///
/// `frame` is a frame to write.
unsafe fn spoil(frame: *mut Frame) {
    // SAFETY: as the caller says.
    let frame = unsafe { &mut *frame };
    frame.receive_status = INCOMPLETE;
    frame.receive_flags = 0;
    (frame.width, frame.height) = (0, 0);
}

unsafe extern "system" fn register(
    handle: Handle,
    name: *const c_char,
    callback: Option<InvalidationCallback>,
    context: *mut c_void,
) -> i32 {
    answer("VmbFeatureInvalidationRegister", || {
        // SAFETY: VmbC's caller gives a C string.
        let name = unsafe { text(name) };
        if handle != SYSTEM || name != "EventCameraDiscovery" {
            return Err(NOT_FOUND);
        }
        let callback = callback.ok_or(BAD_PARAMETER)?;
        let mut s = state();
        s.registered = Some((callback, context as usize));
        s.registrations += 1;
        s.calls.push("VmbFeatureInvalidationRegister".into());
        Ok(())
    })
}

unsafe extern "system" fn unregister(
    handle: Handle,
    name: *const c_char,
    _callback: Option<InvalidationCallback>,
) -> i32 {
    answer("VmbFeatureInvalidationUnregister", || {
        // SAFETY: VmbC's caller gives a C string.
        let name = unsafe { text(name) };
        let mut s = state();
        if handle != SYSTEM || name != "EventCameraDiscovery" || s.registered.is_none() {
            return Err(NOT_FOUND);
        }
        // Waits for a callback that runs, as VmbC does.
        drop(s);
        let _one = lock(&EVENTS);
        s = state();
        s.registered = None;
        s.calls.push("VmbFeatureInvalidationUnregister".into());
        Ok(())
    })
}

unsafe extern "system" fn payload_size(camera: Handle, size: *mut u32) -> i32 {
    answer("VmbPayloadSizeGet", || {
        let device = device(camera)?;
        let payload = lock(&device).get("PayloadSize");
        match payload.map_err(|e| code(&e))? {
            FeatureValue::Integer(bytes) => {
                let bytes = u32::try_from(bytes).map_err(|_| INVALID_VALUE)?;
                // SAFETY: VmbC's caller gives a u32 to write.
                unsafe { put(size, bytes) }
            }
            _ => Err(WRONG_TYPE),
        }
    })
}

unsafe extern "system" fn announce(camera: Handle, frame: *const Frame, size: u32) -> i32 {
    answer("VmbFrameAnnounce", || {
        if size as usize != size_of::<Frame>() {
            return Err(STRUCT_SIZE);
        }
        if frame.is_null() {
            return Err(BAD_PARAMETER);
        }
        let mut s = state();
        let open = s.open.get_mut(&(camera as usize)).ok_or(BAD_HANDLE)?;
        open.announced.push(frame as usize);
        Ok(())
    })
}

unsafe extern "system" fn revoke_all(camera: Handle) -> i32 {
    answer("VmbFrameRevokeAll", || {
        let mut s = state();
        let open = s.open.get_mut(&(camera as usize)).ok_or(BAD_HANDLE)?;
        open.queue.clear();
        open.announced.clear();
        Ok(())
    })
}

unsafe extern "system" fn capture_start(camera: Handle) -> i32 {
    answer("VmbCaptureStart", || {
        let mut s = state();
        let open = s.open.get_mut(&(camera as usize)).ok_or(BAD_HANDLE)?;
        if open.capturing {
            return Err(INVALID_CALL);
        }
        open.capturing = true;
        Ok(())
    })
}

unsafe extern "system" fn capture_end(camera: Handle) -> i32 {
    answer("VmbCaptureEnd", || {
        let grab = {
            let mut s = state();
            let open = s.open.get_mut(&(camera as usize)).ok_or(BAD_HANDLE)?;
            open.capturing = false;
            open.acquiring.store(false, Ordering::Release);
            open.grab.take()
        };
        // Stopped with no lock held: it waits for a callback that runs.
        if let Some(grab) = grab {
            let _ = grab.stop();
        }
        Ok(())
    })
}

unsafe extern "system" fn queue(
    camera: Handle,
    frame: *const Frame,
    callback: Option<FrameCallback>,
) -> i32 {
    answer("VmbCaptureFrameQueue", || {
        let mut s = state();
        let open = s.open.get_mut(&(camera as usize)).ok_or(BAD_HANDLE)?;
        let at = frame as usize;
        if !open.capturing {
            return Err(INVALID_CALL);
        }
        if open.broken {
            return Err(IO);
        }
        if !open.announced.contains(&at) || open.queue.iter().any(|(f, _)| *f == at) {
            return Err(BAD_PARAMETER);
        }
        open.queue.push_back((at, callback));
        Ok(())
    })
}

unsafe extern "system" fn flush(camera: Handle) -> i32 {
    answer("VmbCaptureQueueFlush", || {
        let mut s = state();
        let open = s.open.get_mut(&(camera as usize)).ok_or(BAD_HANDLE)?;
        open.queue.clear();
        Ok(())
    })
}

/// VmbC's functions, as the fake gives them.
pub(crate) fn functions() -> Functions {
    Functions {
        version_query,
        startup,
        shutdown,
        transports,
        cameras,
        open,
        close,
        features,
        feature_info,
        access,
        int_get,
        int_set,
        int_range,
        int_inc,
        float_get,
        float_set,
        float_range,
        float_inc,
        enum_get,
        enum_set,
        enum_range,
        enum_available,
        string_get,
        string_set,
        string_max,
        bool_get,
        bool_set,
        command_run,
        register,
        unregister,
        payload_size,
        announce,
        revoke_all,
        capture_start,
        capture_end,
        queue,
        flush,
    }
}

/// The fake, this test's alone, and VmbC started on it.
pub(crate) struct Rig {
    pub(crate) vimba: Arc<VimbaX>,
    session: Option<Arc<Session>>,
    _alone: MutexGuard<'static, ()>,
}

impl Rig {
    /// The fake as it was made, VmbC started on it with `VmbC.xml`'s transport layers: the
    /// simulator's alone.
    pub(crate) fn new() -> Rig {
        Self::with(None)
    }

    /// As [`Rig::new`], VmbC started with `transport`.
    pub(crate) fn with(transport: Option<&Path>) -> Rig {
        let alone = lock(&TESTS);
        // What a test before left, dropped with no lock held, as a grab's thread takes it.
        let before = std::mem::replace(&mut *state(), State::new());
        drop(before);
        state().transports.push([
            "VimbaCameraSimulatorTL".into(),
            "AVT Camera Simulator TL".into(),
            "Allied Vision Technologies".into(),
            "1.0.0".into(),
            r"C:\Fake\Vimba X\cti\VimbaCameraSimulatorTL.cti".into(),
        ]);
        let vimba = VimbaX::fake(functions(), PathBuf::from(PATH));
        let session = vimba.start(transport).expect("the fake starts");
        Rig {
            vimba,
            session: Some(session),
            _alone: alone,
        }
    }

    /// The session it started.
    pub(crate) fn session(&self) -> &Arc<Session> {
        self.session.as_ref().expect("the rig holds its session")
    }

    /// Lets go of the session it started: VmbC stops once nothing else holds it.
    pub(crate) fn let_go(&mut self) {
        self.session = None;
    }

    /// The session as the core takes it.
    pub(crate) fn sdk(&self) -> Arc<dyn GenicamSdk> {
        Arc::new(Vimba::new(self.session().clone()))
    }

    /// Lists `camera`'s camera, as VmbC lists a camera it finds.
    pub(crate) fn plug(&self, camera: &FakeSdk) {
        state().cameras.push(camera.clone());
    }

    /// Makes `function`'s next call fail with `code`.
    pub(crate) fn fail(&self, function: &'static str, code: i32) {
        state().fail.push((function, code));
    }

    /// Makes VmbC give `code` for a feature a camera hasn't, as a real camera's description
    /// gives `NotImplemented` for one it declares and its model lacks.
    pub(crate) fn absent_as(&self, code: i32) {
        state().absent = code;
    }

    /// Holds VmbC's next shutdown until the sender this gives is sent to, or dropped.
    pub(crate) fn hold_shutdown(&self) -> Sender<()> {
        let (go_on, hold) = channel();
        state().hold = Some(hold);
        go_on
    }

    /// Raises VmbC's discovery event for the camera `id`.
    pub(crate) fn raise(&self, id: &str, kind: &str) {
        raise(id, kind);
    }

    /// Whether the discovery event's callback is registered and the event on, and how many
    /// times it has been registered.
    pub(crate) fn listened(&self) -> (bool, u32) {
        let s = state();
        let on = s.notifying.contains("CameraDiscovery");
        (s.registered.is_some() && on, s.registrations)
    }

    /// The calls of note, and the events raised, in order.
    pub(crate) fn calls(&self) -> Vec<String> {
        state().calls.clone()
    }

    /// How many times VmbC is started, and with what.
    pub(crate) fn started(&self) -> (u32, Vec<Option<String>>) {
        let s = state();
        (s.started, s.startups.clone())
    }

    /// The cameras open.
    pub(crate) fn open(&self) -> usize {
        state().open.len()
    }

    /// The frames the camera `id` has announced, and how many of them are queued.
    pub(crate) fn frames(&self, id: &str) -> Option<(usize, usize)> {
        let s = state();
        let open = s.open.values().find(|open| open.id == id)?;
        Some((open.announced.len(), open.queue.len()))
    }
}
