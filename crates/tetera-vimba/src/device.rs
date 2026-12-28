//! A camera opened through VmbC: [`VimbaDevice`], the core's
//! [`GenicamDevice`](tetera_genicam::GenicamDevice), its features read and written by their
//! GenICam names and types (P0.05's spike, `vimba.rs`).

#![allow(unsafe_code)]

use crate::api::{
    self, BOOL, COMMAND, ENUM, FLOAT, FeatureInfoRaw, Functions, Handle, INT, NONE, NOT_FOUND,
    NOT_IMPLEMENTED, RAW, STRING, SUCCESS, c, check, list,
};
use crate::grab;
use crate::vimba::{Listener, Session};
use std::collections::HashMap;
use std::ffi::{CStr, c_char};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_core::{Error, Result};
use tetera_genicam::{
    CameraInfo, Deliver, FeatureInfo, FeatureType, FeatureValue, GenicamDevice, Grabbing, Lost,
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many ticks a second VmbC's frames are stamped in, where no feature says: nanoseconds,
/// as the Camera Simulator TL, USB3 Vision and MIPI CSI-2 cameras stamp them (P0.05). A GigE
/// Vision camera's are ticks of its `GevTimestampTickFrequency`, which the core reads.
pub const NANOSECONDS: u64 = 1_000_000_000;

/// An integer feature's range, as the HAL checks a value against it: GenApi's widest, all
/// of an i64, narrowed to half of one each way, its least kept on the range's steps. The HAL
/// counts a value's steps from the range's least in an i64, which a wider range overflows,
/// as the simulator's `DeviceSFNCVersionMajor` and others have (docs/notes/P2.05.md).
fn checkable(min: i64, max: i64, inc: i64) -> (i64, i64) {
    if max.checked_sub(min).is_some() {
        return (min, max);
    }
    let (low, inc) = (i128::from(i64::MIN / 2), i128::from(inc.max(1)));
    let steps = ((low - i128::from(min)).max(0) + inc - 1) / inc;
    let least = i64::try_from(i128::from(min) + steps * inc).unwrap_or(i64::MAX);
    let most = max.min(i64::MAX / 2);
    (least.min(most), most)
}

/// An open camera's handle, closed when the last of the camera and its grab has gone.
pub(crate) struct CameraHandle {
    pub(crate) session: Arc<Session>,
    pub(crate) raw: Handle,
}

// SAFETY: VmbC's functions may be called from any thread with a camera's handle, which is an
// opaque value VmbC gives and checks; nothing here reads through it.
unsafe impl Send for CameraHandle {}
// SAFETY: as above.
unsafe impl Sync for CameraHandle {}

impl CameraHandle {
    pub(crate) fn f(&self) -> &Functions {
        self.session.f()
    }
}

impl Drop for CameraHandle {
    fn drop(&mut self) {
        // SAFETY: the camera is open, and nothing uses it any more: the device and its grab
        // have gone.
        let _ = unsafe { (self.f().close)(self.raw) };
    }
}

/// What `VmbFeatureInfoQuery` says of a feature, as text.
#[derive(Debug, Clone, PartialEq)]
struct Described {
    data_type: u32,
    unit: String,
    label: String,
    tooltip: String,
    description: String,
}

/// A camera VmbC opened for full access, until it drops.
pub struct VimbaDevice {
    // Dropped in this order: the camera stops listening for VmbC's news of it, then its
    // handle is let go, which closes it once its grab has gone too. Held for its drop.
    _listener: Listener,
    handle: Arc<CameraHandle>,
    info: CameraInfo,
    /// Each feature's VmbC type, once asked: a feature's type doesn't change while the
    /// camera is open.
    types: Mutex<HashMap<String, u32>>,
    tick_hz: Option<u64>,
}

impl std::fmt::Debug for VimbaDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VimbaDevice")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl VimbaDevice {
    /// Opens `info`, one of `session`'s cameras, for full access; `lost` is told if VmbC
    /// says it has gone. A camera another program holds is refused by VmbC, with `InUse`.
    pub(crate) fn open(session: &Arc<Session>, info: &CameraInfo, lost: Lost) -> Result<Self> {
        let raw = session.open_handle(&info.id)?;
        let handle = Arc::new(CameraHandle {
            session: Arc::clone(session),
            raw,
        });
        let listener = session.listen(&info.id, lost);
        let mut device = Self {
            _listener: listener,
            handle,
            info: info.clone(),
            types: Mutex::new(HashMap::new()),
            tick_hz: None,
        };
        let gige = device.describe("GevTimestampTickFrequency")?.is_some();
        device.tick_hz = (!gige).then_some(NANOSECONDS);
        Ok(device)
    }

    fn f(&self) -> &Functions {
        self.handle.f()
    }

    fn raw(&self) -> Handle {
        self.handle.raw
    }

    /// What VmbC says of the feature `name`, or `None` if the camera hasn't it: VmbC's
    /// `NotFound` for a name its description lacks, and its `NotImplemented` for one it
    /// declares and doesn't implement, as a real camera's description does a feature its
    /// model lacks (P2.26: the Alvium 1800 U-507m's `BalanceWhiteAuto`).
    fn describe(&self, name: &str) -> Result<Option<Described>> {
        // SAFETY: a FeatureInfoRaw is plain data, pointers and numbers; zero is a valid
        // value of each.
        let mut raw: FeatureInfoRaw = unsafe { std::mem::zeroed() };
        let (c_name, size) = (c(name), size_of::<FeatureInfoRaw>() as u32);
        // SAFETY: the camera is open, `c_name` a C string, `raw` a struct of `size` bytes.
        let code = unsafe { (self.f().feature_info)(self.raw(), c_name.as_ptr(), &mut raw, size) };
        if code == NOT_FOUND || code == NOT_IMPLEMENTED {
            return Ok(None);
        }
        check("VmbFeatureInfoQuery", code)?;
        // SAFETY: VmbC gives null or C strings, valid while the camera is open.
        let text = |at| unsafe { api::text(at) };
        let described = Described {
            data_type: raw.data_type,
            unit: text(raw.unit),
            label: text(raw.display_name),
            tooltip: text(raw.tooltip),
            description: text(raw.description),
        };
        lock(&self.types).insert(name.to_owned(), described.data_type);
        Ok(Some(described))
    }

    /// The VmbC type of the feature `name`: [`ErrorKind::NotFound`](tetera_core::ErrorKind)
    /// if the camera hasn't it.
    fn type_of(&self, name: &str) -> Result<u32> {
        if let Some(found) = lock(&self.types).get(name) {
            return Ok(*found);
        }
        match self.describe(name)? {
            Some(described) => Ok(described.data_type),
            None => Err(Error::not_found(format!(
                "the camera {} has no feature {name}",
                self.info.id
            ))),
        }
    }

    /// Whether the feature `name` reads and writes now.
    fn access(&self, name: &CStr) -> Result<(bool, bool)> {
        let (mut readable, mut writable) = (0, 0);
        // SAFETY: the camera is open, `name` a C string, and both flags are to write.
        let code =
            unsafe { (self.f().access)(self.raw(), name.as_ptr(), &mut readable, &mut writable) };
        check("VmbFeatureAccessQuery", code)?;
        Ok((readable != 0, writable != 0))
    }

    /// The entries of the enumeration `name` available now.
    fn choices(&self, name: &CStr) -> Result<Vec<String>> {
        let (f, raw, mut count) = (self.f(), self.raw(), 0);
        // SAFETY: the camera is open; with no array, only `count` is written.
        let code =
            unsafe { (f.enum_range)(raw, name.as_ptr(), std::ptr::null_mut(), 0, &mut count) };
        check("VmbFeatureEnumRangeQuery", code)?;
        let mut names: Vec<*const c_char> = vec![std::ptr::null(); count as usize];
        let length = names.len() as u32;
        // SAFETY: `names` holds `length` pointers to write.
        let code =
            unsafe { (f.enum_range)(raw, name.as_ptr(), names.as_mut_ptr(), length, &mut count) };
        check("VmbFeatureEnumRangeQuery", code)?;
        let mut choices = Vec::new();
        for &choice in names.iter().take(count as usize) {
            let mut available = 0;
            // SAFETY: `choice` is one of the enumeration's names, a C string VmbC keeps.
            let code = unsafe { (f.enum_available)(raw, name.as_ptr(), choice, &mut available) };
            if code == SUCCESS && available != 0 {
                // SAFETY: as above.
                choices.push(unsafe { api::text(choice) });
            }
        }
        Ok(choices)
    }

    /// The type and range of a feature VmbC types `data_type`, as the core takes it. A
    /// number or an enumeration whose range can't be read now is
    /// [`FeatureType::Other`], which the core leaves alone.
    fn kind(&self, name: &CStr, described: &Described) -> FeatureType {
        let (f, raw, at) = (self.f(), self.raw(), name.as_ptr());
        let unavailable =
            |e: tetera_genicam::SdkError| FeatureType::Other(format!("unavailable now: {e}"));
        match described.data_type {
            INT => {
                let (mut min, mut max, mut inc) = (0, 0, 0);
                // SAFETY: the camera is open, `at` a C string, with i64s to write.
                let code = unsafe { (f.int_range)(raw, at, &mut min, &mut max) };
                if let Err(e) = check("VmbFeatureIntRangeQuery", code) {
                    return unavailable(e);
                }
                // SAFETY: as above.
                let code = unsafe { (f.int_inc)(raw, at, &mut inc) };
                let inc = if code == SUCCESS { inc.max(1) } else { 1 };
                let (min, max) = checkable(min, max, inc);
                FeatureType::Integer { min, max, inc }
            }
            FLOAT => {
                let (mut min, mut max, mut has, mut inc) = (0.0, 0.0, 0, 0.0);
                // SAFETY: the camera is open, `at` a C string, with f64s to write.
                let code = unsafe { (f.float_range)(raw, at, &mut min, &mut max) };
                if let Err(e) = check("VmbFeatureFloatRangeQuery", code) {
                    return unavailable(e);
                }
                // SAFETY: as above, with a VmbBool_t and an f64.
                let code = unsafe { (f.float_inc)(raw, at, &mut has, &mut inc) };
                let inc = (code == SUCCESS && has != 0 && inc > 0.0).then_some(inc);
                let unit = described.unit.clone();
                FeatureType::Float {
                    min,
                    max,
                    inc,
                    unit,
                }
            }
            ENUM => match self.choices(name) {
                Ok(choices) => FeatureType::Enumeration { choices },
                Err(e) => FeatureType::Other(format!("unavailable now: {e}")),
            },
            STRING => {
                let mut longest = 0;
                // SAFETY: the camera is open, `at` a C string, with a u32 to write.
                let code = unsafe { (f.string_max)(raw, at, &mut longest) };
                let max_len = (code == SUCCESS && longest > 0).then_some(longest as usize);
                FeatureType::Text { max_len }
            }
            BOOL => FeatureType::Boolean,
            COMMAND => FeatureType::Command,
            RAW => FeatureType::Other("raw data".into()),
            other => FeatureType::Other(format!("VmbC's type {other}")),
        }
    }

    /// The string feature `name`'s text.
    fn string(&self, name: &CStr) -> Result<String> {
        let (f, raw) = (self.f(), self.raw());
        let mut needed = 0;
        // SAFETY: the camera is open, `name` a C string; with no buffer, VmbC writes only
        // the size it needs, its null counted.
        let code =
            unsafe { (f.string_get)(raw, name.as_ptr(), std::ptr::null_mut(), 0, &mut needed) };
        check("VmbFeatureStringGet", code)?;
        let mut buffer = vec![0 as c_char; needed.max(1) as usize];
        let (size, mut filled) = (buffer.len() as u32, 0);
        // SAFETY: VmbC writes at most `size` chars, ended by a null.
        let code =
            unsafe { (f.string_get)(raw, name.as_ptr(), buffer.as_mut_ptr(), size, &mut filled) };
        check("VmbFeatureStringGet", code)?;
        if let Some(last) = buffer.last_mut() {
            *last = 0;
        }
        // SAFETY: the buffer ends with a null, so it holds a C string.
        Ok(unsafe { api::text(buffer.as_ptr()) })
    }
}

/// VmbC's name for its type `data_type`, as an error says it.
fn type_name(data_type: u32) -> &'static str {
    match data_type {
        INT => "an integer",
        FLOAT => "a float",
        ENUM => "an enumeration",
        STRING => "a string",
        BOOL => "a boolean",
        COMMAND => "a command",
        RAW => "raw data",
        NONE => "a category",
        _ => "of a type VmbC doesn't name",
    }
}

impl GenicamDevice for VimbaDevice {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    fn names(&self) -> Result<Vec<String>> {
        let (f, raw) = (self.f(), self.raw());
        let infos: Vec<FeatureInfoRaw> = list("VmbFeaturesList", |items, length, found, size| {
            // SAFETY: the camera is open; the list writes at most the length it's given.
            unsafe { (f.features)(raw, items, length, found, size) }
        })?;
        let mut types = lock(&self.types);
        let mut names = Vec::with_capacity(infos.len());
        for info in infos.iter().filter(|info| info.data_type != NONE) {
            // SAFETY: VmbC gives C strings, valid while the camera is open.
            let name = unsafe { api::text(info.name) };
            types.insert(name.clone(), info.data_type);
            names.push(name);
        }
        Ok(names)
    }

    fn feature(&self, name: &str) -> Result<Option<FeatureInfo>> {
        let Some(described) = self.describe(name)? else {
            return Ok(None);
        };
        let c_name = c(name);
        let (readable, writable) = self.access(&c_name)?;
        let kind = self.kind(&c_name, &described);
        let some = |text: &str| (!text.trim().is_empty()).then(|| text.trim().to_owned());
        let help = some(&described.tooltip).or_else(|| some(&described.description));
        Ok(Some(FeatureInfo {
            name: name.to_owned(),
            kind,
            readable,
            writable,
            label: some(&described.label),
            help,
        }))
    }

    fn get(&self, name: &str) -> Result<FeatureValue> {
        let data_type = self.type_of(name)?;
        let (f, raw, c_name) = (self.f(), self.raw(), c(name));
        let at = c_name.as_ptr();
        // In each call below, the camera is open, `at` is a C string, and the value written is
        // of the type the function names.
        match data_type {
            INT => {
                let mut value = 0;
                // SAFETY: as above; `value` is a VmbInt64_t.
                let code = unsafe { (f.int_get)(raw, at, &mut value) };
                check("VmbFeatureIntGet", code)?;
                Ok(FeatureValue::Integer(value))
            }
            FLOAT => {
                let mut value = 0.0;
                // SAFETY: as above; `value` is a double.
                let code = unsafe { (f.float_get)(raw, at, &mut value) };
                check("VmbFeatureFloatGet", code)?;
                Ok(FeatureValue::Float(value))
            }
            ENUM => {
                let mut value = std::ptr::null();
                // SAFETY: as above; VmbC points `value` at a string it keeps.
                let code = unsafe { (f.enum_get)(raw, at, &mut value) };
                check("VmbFeatureEnumGet", code)?;
                // SAFETY: the entry's name, a C string VmbC keeps, or null.
                Ok(FeatureValue::Enumeration(unsafe { api::text(value) }))
            }
            BOOL => {
                let mut value = 0;
                // SAFETY: as above; `value` is a VmbBool_t, a char.
                let code = unsafe { (f.bool_get)(raw, at, &mut value) };
                check("VmbFeatureBoolGet", code)?;
                Ok(FeatureValue::Boolean(value != 0))
            }
            STRING => Ok(FeatureValue::Text(self.string(&c_name)?)),
            other => Err(Error::invalid_argument(format!(
                "{name} is {}, which has no value to read",
                type_name(other)
            ))),
        }
    }

    /// Sets `name` to `value`: never what the camera keeps through its power
    /// ([`tetera_genicam::kept`]).
    fn set(&self, name: &str, value: &FeatureValue) -> Result<()> {
        tetera_genicam::kept::refuse(name)?;
        let data_type = self.type_of(name)?;
        let (f, raw, c_name) = (self.f(), self.raw(), c(name));
        let at = c_name.as_ptr();
        // In each call below, the camera is open, `at` is a C string, and the value given is
        // of the type the function names.
        match (data_type, value) {
            (INT, FeatureValue::Integer(v)) => {
                // SAFETY: as above.
                let code = unsafe { (f.int_set)(raw, at, *v) };
                Ok(check("VmbFeatureIntSet", code)?)
            }
            (FLOAT, FeatureValue::Float(_) | FeatureValue::Integer(_)) => {
                let v = value.as_f64().unwrap_or_default();
                // SAFETY: as above.
                let code = unsafe { (f.float_set)(raw, at, v) };
                Ok(check("VmbFeatureFloatSet", code)?)
            }
            (ENUM, FeatureValue::Enumeration(v)) => {
                let v = c(v);
                // SAFETY: as above; `v` is a C string that outlives the call.
                let code = unsafe { (f.enum_set)(raw, at, v.as_ptr()) };
                Ok(check("VmbFeatureEnumSet", code)?)
            }
            (BOOL, FeatureValue::Boolean(v)) => {
                // SAFETY: as above.
                let code = unsafe { (f.bool_set)(raw, at, u8::from(*v)) };
                Ok(check("VmbFeatureBoolSet", code)?)
            }
            (STRING, FeatureValue::Text(v)) => {
                let v = c(v);
                // SAFETY: as above; `v` is a C string that outlives the call.
                let code = unsafe { (f.string_set)(raw, at, v.as_ptr()) };
                Ok(check("VmbFeatureStringSet", code)?)
            }
            (other, _) => Err(Error::invalid_argument(format!(
                "{name} is {}, and can't be set to {value}",
                type_name(other)
            ))),
        }
    }

    /// Runs the command `name`: never one that writes what the camera keeps through its
    /// power ([`tetera_genicam::kept`]).
    fn execute(&self, name: &str) -> Result<()> {
        tetera_genicam::kept::refuse(name)?;
        let c_name = c(name);
        // SAFETY: the camera is open, and `c_name` a C string.
        let code = unsafe { (self.f().command_run)(self.raw(), c_name.as_ptr()) };
        Ok(check("VmbFeatureCommandRun", code)?)
    }

    fn tick_hz(&self) -> Option<u64> {
        self.tick_hz
    }

    fn grab(&self, buffers: usize, deliver: Deliver) -> Result<Box<dyn Grabbing>> {
        grab::start(&self.handle, buffers, deliver)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_type_is_named_as_an_error_says_it() {
        assert_eq!(type_name(INT), "an integer");
        assert_eq!(type_name(COMMAND), "a command");
        assert_eq!(type_name(NONE), "a category");
        assert_eq!(type_name(0), "of a type VmbC doesn't name");
        assert_eq!(NANOSECONDS, 1_000_000_000);
    }

    #[test]
    fn a_range_too_wide_to_count_steps_across_is_narrowed_on_its_steps() {
        assert_eq!(checkable(-5, 7, 2), (-5, 7));
        assert_eq!(
            checkable(i64::MIN, -1, 1),
            (i64::MIN, -1),
            "the widest that fits"
        );
        assert_eq!(checkable(i64::MIN, 0, 1), (i64::MIN / 2, 0));
        let (least, most) = checkable(i64::MIN, i64::MAX, 1);
        assert_eq!((least, most), (i64::MIN / 2, i64::MAX / 2));
        assert!(most.checked_sub(least).is_some());
        let (least, most) = checkable(i64::MIN + 1, i64::MAX, 3);
        assert_eq!(
            (i128::from(least) - i128::from(i64::MIN + 1)) % 3,
            0,
            "on its steps"
        );
        assert!(least >= i64::MIN / 2 && most.checked_sub(least).is_some());
    }
}
