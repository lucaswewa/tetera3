//! A camera pylon has open: its handle, shared by the camera and its grab, and the camera as
//! `tetera-genicam`'s [`GenicamDevice`], its features read and written by their GenICam
//! names through its node map, in their own types.
//!
//! pylon's text for a value is its own (`0.000e+00`, `1`), so values are read and written
//! with GenApi's typed calls: integers, floats and booleans as numbers, enumerations by
//! their entries' symbolic names, and strings as text.

#![allow(unsafe_code)]

use crate::pylon::{Functions, Handle, Pylon, RemovalCallback, Session, name};
use std::collections::BTreeSet;
use std::ffi::c_char;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tetera_ext_api::core::{Cancel, Clock, Error, Result};
use tetera_genicam::{
    CameraInfo, Deliver, FeatureInfo, FeatureType, FeatureValue, GenicamDevice, Grabbing, SdkError,
};

/// GenApi's node types, `EGenApiNodeType`.
const INTEGER: i32 = 0;
const BOOLEAN: i32 = 1;
const FLOAT: i32 = 2;
const COMMAND: i32 = 3;
const STRING: i32 = 4;
const ENUMERATION: i32 = 5;
const CATEGORY: i32 = 7;

/// GenApi's access modes, `EGenApiAccessMode`: not implemented, not available, write
/// only, read only, read and write.
const NOT_IMPLEMENTED: i32 = 0;
const WRITE_ONLY: i32 = 2;
const READ_ONLY: i32 = 3;
const READ_WRITE: i32 = 4;

/// The deepest the categories are walked, past which a node map's categories would loop.
const DEEPEST: usize = 16;

/// How long a camera may take to wait for a trigger, beyond its exposure.
const READY_WITHIN: Duration = Duration::from_secs(5);
/// How often a camera is asked whether it waits for a trigger.
const READY_POLL: Duration = Duration::from_millis(1);

/// An integer feature's range, as the HAL checks a value against it: GenApi's widest, all
/// of an i64, narrowed to half of one each way. The HAL counts a value's steps from the
/// range's least in an i64, which a wider range overflows (docs/notes/P2.04.md, "Left").
fn checkable(min: i64, max: i64) -> (i64, i64) {
    match max.checked_sub(min) {
        Some(_) => (min, max),
        None => (min.max(i64::MIN / 2), max.min(i64::MAX / 2)),
    }
}

/// How many ticks a second a camera of the device class `class` stamps its frames in,
/// where pylon's class says: Basler's USB3 Vision cameras count nanoseconds. A GigE
/// camera's rate is its `GevTimestampTickFrequency`, which the core reads; the emulator
/// stamps nothing, so its frames are stamped as they come.
pub(crate) fn tick_hz(class: &str) -> Option<u64> {
    match class {
        "BaslerUsb" => Some(1_000_000_000),
        _ => None,
    }
}

/// An open camera's handle and node map, closed and destroyed when the last of the camera
/// and its grab has gone, its removal callback first unregistered.
pub(crate) struct Device {
    session: Arc<Session>,
    handle: Handle,
    /// Its node map, which lives as long as the device is open; null until it is.
    map: Handle,
    opened: bool,
    /// The removal callback's handle, while it's registered.
    removal: Mutex<Option<usize>>,
    /// Whether the emulator's faults may reach it: true once it's open, and set false
    /// first as it closes, which waits for a fault under way.
    reachable: Arc<Mutex<bool>>,
    /// Its place among the cameras this process has open, given up as it closes.
    entry: Option<crate::sdk::Entry>,
}

/// An open camera as the emulator's faults reach it, without holding it open: its handle
/// and node map, used only while its lock is held and says it's open.
#[derive(Clone)]
pub(crate) struct Reach {
    handle: usize,
    map: usize,
    open: Arc<Mutex<bool>>,
}

impl Reach {
    /// No camera: one not yet open.
    pub fn none() -> Self {
        Self {
            handle: 0,
            map: 0,
            open: Arc::new(Mutex::new(false)),
        }
    }

    /// A camera pylon's handle is `handle`, closed: its removal callback's call alone.
    #[cfg(test)]
    pub fn at(handle: usize) -> Self {
        Self {
            handle,
            ..Self::none()
        }
    }

    /// pylon's handle of the camera, to know its removal callback's call by: 0 if it
    /// isn't open.
    pub fn handle(&self) -> usize {
        self.handle
    }

    /// Runs `fault` on the camera, given its handle and node map, if it's still open:
    /// `None` if it has closed. The camera doesn't close until it's done.
    pub fn with<T>(&self, fault: impl FnOnce(Handle, Handle) -> T) -> Option<T> {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        (*open).then(|| fault(self.handle as Handle, self.map as Handle))
    }
}

/// Runs the command `feature` of the open camera `handle`.
pub(crate) fn execute(pylon: &Pylon, handle: Handle, feature: &str) -> Result<(), SdkError> {
    let name = name(feature);
    // SAFETY: the device is open, and `name` a C string.
    let code = unsafe { (pylon.f.execute)(handle, name.as_ptr()) };
    pylon.check("PylonDeviceExecuteCommandFeature", code)
}

/// The node `feature` of the open camera's node map `map`, or `None` if it hasn't it.
pub(crate) fn node(pylon: &Pylon, map: Handle, feature: &str) -> Result<Option<Handle>, SdkError> {
    let (name, mut node) = (name(feature), std::ptr::null_mut());
    // SAFETY: `map` is an open device's node map, `name` a C string; an unknown name
    // leaves `node` null.
    let code = unsafe { (pylon.f.node)(map, name.as_ptr(), &mut node) };
    pylon.check("GenApiNodeMapGetNode", code)?;
    Ok((!node.is_null()).then_some(node))
}

/// Sets the integer feature `feature` of the open camera's node map `map` to `value`.
pub(crate) fn set_integer(
    pylon: &Pylon,
    map: Handle,
    feature: &str,
    value: i64,
) -> Result<(), SdkError> {
    let node = node(pylon, map, feature)?.ok_or_else(|| SdkError::Failed {
        sdk: crate::pylon::SDK,
        function: "GenApiNodeMapGetNode",
        code: 0,
        detail: format!("the camera has no {feature}"),
    })?;
    // SAFETY: `node` is an integer's, of an open device's map.
    let code = unsafe { (pylon.f.int_set)(node, value) };
    pylon.check("GenApiIntegerSetValue", code)
}

// SAFETY: pylon's handles may be used from any thread. The grab's thread uses the device's
// stream grabber, which nothing else does, and asks the device only to start and stop
// acquiring; the emulator's faults run commands on it from another.
unsafe impl Send for Device {}
// SAFETY: as above: pylon's device functions may be called from several threads, and its
// node map locks itself.
unsafe impl Sync for Device {}

impl Device {
    /// Makes the device at `index` of pylon's last listing, and opens it to control it and
    /// grab from it, holding `entry` until it closes.
    pub fn open(session: Arc<Session>, index: usize, entry: crate::sdk::Entry) -> Result<Self> {
        /// `PYLONC_ACCESS_MODE_CONTROL | PYLONC_ACCESS_MODE_STREAM`.
        const CONTROL_AND_STREAM: i32 = 1 | 2;
        let pylon = session.pylon().clone();
        let mut handle = std::ptr::null_mut();
        // SAFETY: `index` is a camera's, of those just listed, under the listing's lock;
        // `handle` is a handle to write.
        let made = unsafe { (pylon.f.create)(index, &mut handle) };
        pylon.check("PylonCreateDeviceByIndex", made)?;
        let mut device = Device {
            session,
            handle,
            map: std::ptr::null_mut(),
            opened: false,
            removal: Mutex::new(None),
            reachable: Arc::new(Mutex::new(false)),
            entry: Some(entry),
        };
        // SAFETY: the device was just made, and isn't open.
        let opened = unsafe { (pylon.f.open)(device.handle, CONTROL_AND_STREAM) };
        pylon.check("PylonDeviceOpen", opened)?;
        device.opened = true;
        let mut map = std::ptr::null_mut();
        // SAFETY: the device is open; `map` is a handle to write.
        let got = unsafe { (pylon.f.node_map)(device.handle, &mut map) };
        pylon.check("PylonDeviceGetNodeMap", got)?;
        device.map = map;
        *device
            .reachable
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        Ok(device)
    }

    /// The camera as the emulator's faults reach it.
    pub fn reach(&self) -> Reach {
        Reach {
            handle: self.handle as usize,
            map: self.map as usize,
            open: Arc::clone(&self.reachable),
        }
    }

    /// pylon's library.
    pub fn pylon(&self) -> &Pylon {
        self.session.pylon()
    }

    /// Its functions.
    pub fn f(&self) -> &Functions {
        &self.pylon().f
    }

    /// pylon's handle of it.
    pub fn handle(&self) -> Handle {
        self.handle
    }

    /// Asks pylon to call `callback` with its handle if the camera goes, until it closes.
    pub fn watch_removal(&self, callback: RemovalCallback) -> Result<(), SdkError> {
        let mut removal = self.removal.lock().unwrap_or_else(PoisonError::into_inner);
        if removal.is_some() {
            return Ok(());
        }
        let mut registered = std::ptr::null_mut();
        // SAFETY: the device is open; the callback has pylon's type and lives as long as
        // the program; `registered` is a handle to write, deregistered as the device closes.
        let code = unsafe { (self.f().watch_removal)(self.handle, callback, &mut registered) };
        self.pylon()
            .check("PylonDeviceRegisterRemovalCallback", code)?;
        *removal = Some(registered as usize);
        Ok(())
    }

    /// Runs the command `feature`.
    pub fn execute(&self, feature: &str) -> Result<(), SdkError> {
        execute(self.pylon(), self.handle, feature)
    }

    /// The node `feature`, or `None` if the camera hasn't it.
    pub fn node(&self, feature: &str) -> Result<Option<Handle>, SdkError> {
        node(self.pylon(), self.map, feature)
    }

    /// The value GenApi's `get` writes, of type `T`, for `node`, as `function` gives it.
    pub fn number<T: Default>(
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

    /// The text GenApi's `get` writes for `node`, as `function` gives it.
    pub fn node_text(
        &self,
        function: &'static str,
        node: Handle,
        get: unsafe extern "system" fn(Handle, *mut c_char, *mut usize) -> i32,
    ) -> Result<String, SdkError> {
        // SAFETY: `node` is a node of the open device's map, and `text` writes no more than
        // the length it's given.
        (self.pylon()).text(function, |buffer, length| unsafe {
            get(node, buffer, length)
        })
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // Out of the faults' reach first, once one under way is done.
        *self
            .reachable
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = false;
        let removal = (self.removal.get_mut())
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(registered) = removal {
            // SAFETY: the callback was registered on this device, which is still open; once
            // this returns, pylon calls it no more.
            let _ = unsafe { (self.f().unwatch_removal)(self.handle, registered as Handle) };
        }
        // Its place given up before its handle is, which another camera may be given.
        drop(self.entry.take());
        if self.opened {
            // SAFETY: the device is open, and nothing uses it any more.
            let _ = unsafe { (self.f().close)(self.handle) };
        }
        // SAFETY: it was made, is closed, and is destroyed once.
        let _ = unsafe { (self.f().destroy)(self.handle) };
    }
}

/// A camera pylon has open, as the core drives it, its waits on `clock`.
pub(crate) struct PylonDevice {
    device: Arc<Device>,
    info: CameraInfo,
    clock: Arc<dyn Clock>,
}

impl PylonDevice {
    /// `device`, the camera `info` describes, waiting on `clock`.
    pub fn new(device: Arc<Device>, info: CameraInfo, clock: Arc<dyn Clock>) -> Self {
        Self {
            device,
            info,
            clock,
        }
    }

    /// Waits until the camera waits for a frame's trigger, where it says so, as pylon's
    /// own instant camera does: a camera drops a trigger it isn't waiting for, as the
    /// emulator does one that comes as its stream starts. `Timeout` if it doesn't within
    /// [`READY_WITHIN`] beyond its exposure.
    fn ready_for_trigger(&self) -> Result<()> {
        let (device, f) = (&self.device, self.device.f());
        let (Some(selector), Some(status)) = (
            device.node("AcquisitionStatusSelector")?,
            device.node("AcquisitionStatus")?,
        ) else {
            return Ok(());
        };
        if !self
            .choices(selector)?
            .iter()
            .any(|c| c == "FrameTriggerWait")
        {
            return Ok(());
        }
        let wait = name("FrameTriggerWait");
        // SAFETY: `selector` is an enumeration's, of the open device's map, and `wait` a C
        // string, one of its entries.
        let code = unsafe { (f.node_from_text)(selector, wait.as_ptr()) };
        device.pylon().check("GenApiNodeFromString", code)?;
        let exposure = ["ExposureTime", "ExposureTimeAbs"]
            .iter()
            .find_map(|feature| {
                let node = device.node(feature).ok()??;
                let us = device
                    .number("GenApiFloatGetValue", node, f.float_get)
                    .ok()?;
                (us.is_finite() && us > 0.0).then(|| Duration::from_secs_f64(us / 1e6))
            });
        let within = READY_WITHIN.saturating_add(exposure.unwrap_or_default());
        let deadline = self.clock.now().saturating_add(within);
        let cancel = Cancel::new();
        loop {
            if device.number("GenApiBooleanGetValue", status, f.bool_get)? {
                return Ok(());
            }
            if self.clock.now() >= deadline {
                return Err(Error::timeout(format!(
                    "the camera wasn't waiting for a trigger within {within:?}, and drops one \
                     it isn't waiting for"
                )));
            }
            let _ = self.clock.wait_for(READY_POLL, &cancel);
        }
    }

    /// The node `feature`: [`ErrorKind::NotFound`](tetera_ext_api::core::ErrorKind) if
    /// the camera hasn't it.
    fn found(&self, feature: &str) -> Result<Handle> {
        self.device
            .node(feature)?
            .ok_or_else(|| Error::not_found(format!("the camera has no feature {feature}")))
    }

    /// `node`'s type, `EGenApiNodeType`.
    fn kind(&self, node: Handle) -> Result<i32, SdkError> {
        (self.device).number("GenApiNodeGetType", node, self.device.f().node_type)
    }

    /// The node's value as text: an enumeration's entry, a string.
    fn text_of(&self, node: Handle) -> Result<String, SdkError> {
        (self.device).node_text("GenApiNodeToString", node, self.device.f().node_text)
    }

    /// The entries of the enumeration `node` available now, by their symbolic names.
    fn choices(&self, node: Handle) -> Result<Vec<String>, SdkError> {
        let (device, f) = (&self.device, self.device.f());
        let count = device.number("GenApiEnumerationGetNumEntries", node, f.entries)?;
        let mut choices = Vec::new();
        for index in 0..count {
            let (mut entry, mut available) = (std::ptr::null_mut(), false);
            // SAFETY: `index` is below the count; `entry` a handle to write.
            let code = unsafe { (f.entry)(node, index, &mut entry) };
            device
                .pylon()
                .check("GenApiEnumerationGetEntryByIndex", code)?;
            // SAFETY: `entry` is the entry's handle; `available` a _Bool to write.
            let code = unsafe { (f.node_available)(entry, &mut available) };
            device.pylon().check("GenApiNodeIsAvailable", code)?;
            if available {
                let symbolic =
                    device.node_text("GenApiEnumerationEntryGetSymbolic", entry, f.symbolic)?;
                choices.push(symbolic);
            }
        }
        Ok(choices)
    }

    /// The most characters the string `node` holds, where GenApi says: a string register's
    /// length, which is the longest it holds. A string that isn't a register has none.
    fn longest(&self, node: Handle) -> Option<usize> {
        let f = self.device.f();
        let length = self
            .device
            .number("GenApiRegisterGetLength", node, f.register_length);
        length.ok().filter(|&length| length > 0)
    }

    /// The node's name for people, and what it does, where its node map says.
    fn words(&self, node: Handle) -> (Option<String>, Option<String>) {
        let (device, f) = (&self.device, self.device.f());
        let said = |function, get| {
            let text = device.node_text(function, node, get).ok()?;
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        let label = said("GenApiNodeGetDisplayName", f.display_name);
        let help = said("GenApiNodeGetToolTip", f.tool_tip)
            .or_else(|| said("GenApiNodeGetDescription", f.description));
        (label, help)
    }

    /// Walks the category `category`, adding each feature's name in it to `names` once,
    /// its categories in their places.
    fn walk(
        &self,
        category: Handle,
        depth: usize,
        names: &mut Vec<String>,
        seen: &mut BTreeSet<String>,
    ) -> Result<(), SdkError> {
        let (device, f) = (&self.device, self.device.f());
        let count = device.number("GenApiCategoryGetNumFeatures", category, f.category_count)?;
        for index in 0..count {
            let mut node = std::ptr::null_mut();
            // SAFETY: `index` is below the category's count; `node` a handle to write.
            let code = unsafe { (f.category_at)(category, index, &mut node) };
            device
                .pylon()
                .check("GenApiCategoryGetFeatureByIndex", code)?;
            if self.kind(node)? == CATEGORY {
                if depth < DEEPEST {
                    self.walk(node, depth + 1, names, seen)?;
                }
                continue;
            }
            let name = device.node_text("GenApiNodeGetName", node, f.node_name)?;
            if seen.insert(name.clone()) {
                names.push(name);
            }
        }
        Ok(())
    }
}

/// What a node of type `kind` is, in words.
fn type_name(kind: i32) -> &'static str {
    match kind {
        INTEGER => "an integer",
        BOOLEAN => "a boolean",
        FLOAT => "a float",
        COMMAND => "a command",
        STRING => "a string",
        ENUMERATION => "an enumeration",
        CATEGORY => "a category",
        _ => "a node with no value",
    }
}

/// The error of `value` given to the feature `name`, a node of type `kind` it isn't one of.
fn wrong_type(name: &str, kind: i32, value: &FeatureValue) -> Error {
    Error::invalid_argument(format!(
        "{name} is {}, and {value} isn't one",
        type_name(kind)
    ))
}

impl GenicamDevice for PylonDevice {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    /// The features under the `Root` category, as a viewer shows them, in its order: the
    /// node map holds the registers, converters and aliases behind them too.
    fn names(&self) -> Result<Vec<String>> {
        let (mut names, mut seen) = (Vec::new(), BTreeSet::new());
        if let Some(root) = self.device.node("Root")? {
            self.walk(root, 0, &mut names, &mut seen)?;
        }
        Ok(names)
    }

    fn feature(&self, name: &str) -> Result<Option<FeatureInfo>> {
        let Some(node) = self.device.node(name)? else {
            return Ok(None);
        };
        let (device, f) = (&self.device, self.device.f());
        let access = device.number("GenApiNodeGetAccessMode", node, f.node_access)?;
        if access == NOT_IMPLEMENTED {
            return Ok(None);
        }
        let readable = access == READ_ONLY || access == READ_WRITE;
        let writable = access == WRITE_ONLY || access == READ_WRITE;
        let kind = match self.kind(node)? {
            INTEGER if readable => {
                let (min, max) = checkable(
                    device.number("GenApiIntegerGetMin", node, f.int_min)?,
                    device.number("GenApiIntegerGetMax", node, f.int_max)?,
                );
                let inc = device.number("GenApiIntegerGetInc", node, f.int_inc)?;
                FeatureType::Integer { min, max, inc }
            }
            FLOAT if readable => FeatureType::Float {
                min: device.number("GenApiFloatGetMin", node, f.float_min)?,
                max: device.number("GenApiFloatGetMax", node, f.float_max)?,
                // GenApi's C API gives a float no increment.
                inc: None,
                unit: device.node_text("GenApiFloatGetUnit", node, f.float_unit)?,
            },
            ENUMERATION if readable => FeatureType::Enumeration {
                choices: self.choices(node)?,
            },
            INTEGER | FLOAT | ENUMERATION => FeatureType::Other("unavailable now".into()),
            BOOLEAN => FeatureType::Boolean,
            COMMAND => FeatureType::Command,
            STRING => FeatureType::Text {
                max_len: self.longest(node),
            },
            other => FeatureType::Other(type_name(other).into()),
        };
        let (label, help) = self.words(node);
        Ok(Some(FeatureInfo {
            name: name.to_owned(),
            kind,
            readable,
            writable,
            label,
            help,
        }))
    }

    fn get(&self, name: &str) -> Result<FeatureValue> {
        let node = self.found(name)?;
        let (device, f) = (&self.device, self.device.f());
        Ok(match self.kind(node)? {
            INTEGER => {
                FeatureValue::Integer(device.number("GenApiIntegerGetValue", node, f.int_get)?)
            }
            FLOAT => {
                FeatureValue::Float(device.number("GenApiFloatGetValue", node, f.float_get)?)
            }
            BOOLEAN => {
                FeatureValue::Boolean(device.number("GenApiBooleanGetValue", node, f.bool_get)?)
            }
            ENUMERATION => FeatureValue::Enumeration(self.text_of(node)?),
            STRING => FeatureValue::Text(self.text_of(node)?),
            other => {
                return Err(Error::invalid_argument(format!(
                    "{name} is {}, which has no value",
                    type_name(other)
                )));
            }
        })
    }

    /// Sets `name` to `value`: never what the camera keeps through its power
    /// ([`tetera_genicam::kept`]).
    fn set(&self, name: &str, value: &FeatureValue) -> Result<()> {
        tetera_genicam::kept::refuse(name)?;
        let node = self.found(name)?;
        let (pylon, f) = (self.device.pylon(), self.device.f());
        let kind = self.kind(node)?;
        match (kind, value) {
            (INTEGER, FeatureValue::Integer(v)) => {
                // SAFETY: `node` is an integer's, of the open device's map.
                let code = unsafe { (f.int_set)(node, *v) };
                pylon.check("GenApiIntegerSetValue", code)?;
            }
            (FLOAT, FeatureValue::Float(_) | FeatureValue::Integer(_)) => {
                let v = value.as_f64().unwrap_or_default();
                // SAFETY: `node` is a float's, of the open device's map.
                let code = unsafe { (f.float_set)(node, v) };
                pylon.check("GenApiFloatSetValue", code)?;
            }
            (BOOLEAN, FeatureValue::Boolean(v)) => {
                // SAFETY: `node` is a boolean's, of the open device's map.
                let code = unsafe { (f.bool_set)(node, *v) };
                pylon.check("GenApiBooleanSetValue", code)?;
            }
            (ENUMERATION, FeatureValue::Enumeration(text)) | (STRING, FeatureValue::Text(text)) => {
                let text = crate::pylon::c(text).ok_or_else(|| {
                    Error::invalid_argument(format!("{name} takes no text with a null in it"))
                })?;
                // SAFETY: `node` is an enumeration's or a string's, of the open device's
                // map, and `text` a C string: an entry's symbolic name, or the string.
                let code = unsafe { (f.node_from_text)(node, text.as_ptr()) };
                pylon.check("GenApiNodeFromString", code)?;
            }
            (kind, value) => return Err(wrong_type(name, kind, value)),
        }
        Ok(())
    }

    /// Runs the command `name`: `TriggerSoftware` once the camera waits for a trigger, and
    /// never one that writes what the camera keeps through its power
    /// ([`tetera_genicam::kept`]).
    fn execute(&self, name: &str) -> Result<()> {
        tetera_genicam::kept::refuse(name)?;
        self.found(name)?;
        if name == "TriggerSoftware" {
            self.ready_for_trigger()?;
        }
        Ok(self.device.execute(name)?)
    }

    fn tick_hz(&self) -> Option<u64> {
        tick_hz(&self.info.transport)
    }

    fn grab(&self, buffers: usize, deliver: Deliver) -> Result<Box<dyn Grabbing>> {
        crate::grab::start(&self.device, buffers, deliver)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usb_cameras_stamps_count_nanoseconds_and_others_are_left_to_the_core() {
        assert_eq!(tick_hz("BaslerUsb"), Some(1_000_000_000));
        // A GigE camera's rate is its GevTimestampTickFrequency; the emulator stamps 0.
        for class in ["BaslerGigE", "BaslerCamEmu", "BaslerGTC/Basler/CXP", ""] {
            assert_eq!(tick_hz(class), None, "{class}");
        }
    }

    #[test]
    fn a_range_of_all_an_i64_is_narrowed_so_that_its_steps_count_and_others_are_kept() {
        let (min, max) = checkable(i64::MIN, i64::MAX);
        assert_eq!((min, max), (i64::MIN / 2, i64::MAX / 2));
        assert!(
            max.checked_sub(min).is_some(),
            "a value's steps from the least count"
        );
        assert_eq!(checkable(-10, i64::MAX), (-10, i64::MAX / 2));
        assert_eq!(checkable(i64::MIN, 0), (i64::MIN / 2, 0));
        for kept in [(0, 4_294_967_295), (192, 1023), (i64::MAX - 5, i64::MAX)] {
            assert_eq!(checkable(kept.0, kept.1), kept);
        }
    }

    #[test]
    fn a_value_of_the_wrong_type_says_what_the_feature_is() {
        let e = wrong_type("Width", INTEGER, &FeatureValue::Text("wide".into()));
        assert_eq!(e.kind(), tetera_ext_api::core::ErrorKind::InvalidArgument);
        assert_eq!(e.message(), "Width is an integer, and \"wide\" isn't one");
        assert_eq!(type_name(COMMAND), "a command");
        assert_eq!(type_name(42), "a node with no value");
    }
}
