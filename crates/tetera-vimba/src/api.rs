//! VmbC's types and functions, as Vimba X's `VmbC.h` declares them, and its error codes
//! (P0.05's spike, `vimba.rs`). Nothing here calls VmbC: [`Functions`] is the table its
//! callers go through, loaded from the library, or a test's fake of it.

#![allow(unsafe_code)]

use crate::load::{Library, SDK};
use std::ffi::{CStr, CString, c_char, c_void};
use tetera_genicam::SdkError;

/// A handle of VmbC's (`VmbHandle_t`).
pub(crate) type Handle = *mut c_void;

/// `gVmbHandle`: the handle of VmbC itself, whose features are its own, such as its camera
/// discovery event. The header makes it from the handle's width: a 1 in its top nibble and
/// a 1 at its bottom.
pub(crate) const SYSTEM: Handle = ((1usize << (usize::BITS - 4)) | 1) as Handle;

/// `VmbAccessModeFull`.
pub(crate) const FULL: u32 = 1;

/// `VmbErrorSuccess`.
pub(crate) const SUCCESS: i32 = 0;
/// `VmbErrorNotFound`.
pub(crate) const NOT_FOUND: i32 = -3;
/// `VmbErrorBadHandle`.
#[cfg(test)]
pub(crate) const BAD_HANDLE: i32 = -4;
/// `VmbErrorInvalidAccess`.
#[cfg(test)]
pub(crate) const INVALID_ACCESS: i32 = -6;
/// `VmbErrorBadParameter`.
#[cfg(test)]
pub(crate) const BAD_PARAMETER: i32 = -7;
/// `VmbErrorMoreData`.
pub(crate) const MORE_DATA: i32 = -9;
/// `VmbErrorWrongType`.
#[cfg(test)]
pub(crate) const WRONG_TYPE: i32 = -10;
/// `VmbErrorInvalidValue`.
#[cfg(test)]
pub(crate) const INVALID_VALUE: i32 = -11;
/// `VmbErrorNotImplemented`: what VmbC gives for a feature a camera's description declares
/// but doesn't implement, as the Alvium 1800 U-507m, a mono camera, does its
/// `BalanceWhiteAuto` (P2.26).
pub(crate) const NOT_IMPLEMENTED: i32 = -17;
/// `VmbErrorInUse`.
pub(crate) const IN_USE: i32 = -27;

/// `VmbFeatureDataType`'s values.
pub(crate) const INT: u32 = 1;
/// A float.
pub(crate) const FLOAT: u32 = 2;
/// An enumeration.
pub(crate) const ENUM: u32 = 3;
/// A string.
pub(crate) const STRING: u32 = 4;
/// A boolean.
pub(crate) const BOOL: u32 = 5;
/// A command.
pub(crate) const COMMAND: u32 = 6;
/// Raw data: registers.
pub(crate) const RAW: u32 = 7;
/// No data: a category.
pub(crate) const NONE: u32 = 8;

/// `VmbFrameStatusComplete`.
pub(crate) const COMPLETE: i32 = 0;
/// `VmbFrameStatusIncomplete`.
#[cfg(test)]
pub(crate) const INCOMPLETE: i32 = -1;

/// `VmbFrameFlags`' values: the width and height are given.
#[cfg(test)]
pub(crate) const HAS_DIMENSION: u32 = 1;
/// The frame's ID is given.
pub(crate) const HAS_FRAME_ID: u32 = 4;
/// Its timestamp is given.
pub(crate) const HAS_TIMESTAMP: u32 = 8;
/// Where its image starts is given.
pub(crate) const HAS_IMAGE_DATA: u32 = 16;

/// `VmbVersionInfo_t`.
#[repr(C)]
#[derive(Debug, Default)]
pub(crate) struct VersionInfo {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

/// `VmbTransportLayerInfo_t`.
#[repr(C)]
pub(crate) struct TransportInfoRaw {
    pub id: *const c_char,
    pub name: *const c_char,
    pub model: *const c_char,
    pub vendor: *const c_char,
    pub version: *const c_char,
    pub path: *const c_char,
    pub handle: Handle,
    pub kind: u32,
}

/// `VmbCameraInfo_t`.
#[repr(C)]
pub(crate) struct CameraInfoRaw {
    pub id: *const c_char,
    pub id_extended: *const c_char,
    pub name: *const c_char,
    pub model: *const c_char,
    pub serial: *const c_char,
    pub transport: Handle,
    pub interface: Handle,
    pub local_device: Handle,
    pub streams: *const Handle,
    pub stream_count: u32,
    pub permitted_access: u32,
}

/// `VmbFeatureInfo_t`.
#[repr(C)]
pub(crate) struct FeatureInfoRaw {
    pub name: *const c_char,
    pub category: *const c_char,
    pub display_name: *const c_char,
    pub tooltip: *const c_char,
    pub description: *const c_char,
    pub sfnc_namespace: *const c_char,
    pub unit: *const c_char,
    pub representation: *const c_char,
    pub data_type: u32,
    pub flags: u32,
    pub polling_time: u32,
    pub visibility: u32,
    pub streamable: u8,
    pub has_selected: u8,
}

/// `VmbFrame_t`.
#[repr(C)]
pub(crate) struct Frame {
    pub buffer: *mut c_void,
    pub buffer_size: u32,
    pub context: [*mut c_void; 4],
    pub receive_status: i32,
    pub frame_id: u64,
    pub timestamp: u64,
    pub image_data: *mut u8,
    pub receive_flags: u32,
    pub pixel_format: u32,
    pub width: u32,
    pub height: u32,
    pub offset_x: u32,
    pub offset_y: u32,
    pub payload_type: u32,
    pub chunk_data_present: u8,
}

/// `VmbFrameCallback`: where VmbC hands a filled frame, on a thread of its own.
pub(crate) type FrameCallback = unsafe extern "system" fn(Handle, Handle, *mut Frame);

/// `VmbInvalidationCallback`: where VmbC says a feature changed, or an event came.
pub(crate) type InvalidationCallback =
    unsafe extern "system" fn(Handle, *const c_char, *mut c_void);

macro_rules! functions {
    ($($field:ident: $name:literal fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        /// Vimba X's functions, as `VmbC.h` declares them: loaded from VmbC, or a test's fake.
        pub(crate) struct Functions {
            $(
                #[doc = concat!("`", $name, "`.")]
                pub $field: unsafe extern "system" fn($($arg),*) $(-> $ret)?,
            )*
        }

        impl Functions {
            /// Each function, by its name, from `library`.
            pub(crate) fn load(library: &Library) -> Result<Functions, SdkError> {
                Ok(Functions {
                    // SAFETY: each type is its function's in `VmbC.h`, with VmbError_t an
                    // int32, VmbUint32_t a u32, VmbBool_t a char (u8), the paths wide on
                    // Windows, and pointers for its pointers. `extern "system"` is VMB_CALL,
                    // `__stdcall`, which x64 takes as its one convention.
                    $($field: unsafe { library.function($name) }?,)*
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
    string_max: "VmbFeatureStringMaxlengthQuery" fn(Handle, *const c_char, *mut u32) -> i32;
    bool_get: "VmbFeatureBoolGet" fn(Handle, *const c_char, *mut u8) -> i32;
    bool_set: "VmbFeatureBoolSet" fn(Handle, *const c_char, u8) -> i32;
    command_run: "VmbFeatureCommandRun" fn(Handle, *const c_char) -> i32;
    register: "VmbFeatureInvalidationRegister" fn(Handle, *const c_char, Option<InvalidationCallback>, *mut c_void) -> i32;
    unregister: "VmbFeatureInvalidationUnregister" fn(Handle, *const c_char, Option<InvalidationCallback>) -> i32;
    payload_size: "VmbPayloadSizeGet" fn(Handle, *mut u32) -> i32;
    announce: "VmbFrameAnnounce" fn(Handle, *const Frame, u32) -> i32;
    revoke_all: "VmbFrameRevokeAll" fn(Handle) -> i32;
    capture_start: "VmbCaptureStart" fn(Handle) -> i32;
    capture_end: "VmbCaptureEnd" fn(Handle) -> i32;
    queue: "VmbCaptureFrameQueue" fn(Handle, *const Frame, Option<FrameCallback>) -> i32;
    flush: "VmbCaptureQueueFlush" fn(Handle) -> i32;
}

/// `Ok` if `code`, from `function`, is 0, `VmbErrorSuccess`; else the failure, named.
pub(crate) fn check(function: &'static str, code: i32) -> Result<(), SdkError> {
    match code {
        SUCCESS => Ok(()),
        code => Err(failed(function, code, error_name(code))),
    }
}

/// `function`'s failure with `code`, and what is said of it.
pub(crate) fn failed(function: &'static str, code: i32, detail: impl Into<String>) -> SdkError {
    SdkError::Failed {
        sdk: SDK,
        function,
        code,
        detail: detail.into(),
    }
}

/// `VmbErrorType`'s name for `code`, without its prefix; empty for a code it hasn't.
pub(crate) fn error_name(code: i32) -> &'static str {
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

/// The C string at `text` as text: empty if it's null.
///
/// # Safety
///
/// `text` is null, or a C string that stays valid for the call.
pub(crate) unsafe fn text(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller gives a C string, valid for the call.
    let text = unsafe { CStr::from_ptr(text) };
    text.to_string_lossy().into_owned()
}

/// `text` as a C string, its nulls left out.
pub(crate) fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// The list a `VmbXxxList` function fills, of `T`s, asked for its count first. A list that
/// grows between the two calls, which VmbC says with `MoreData`, is asked for again.
pub(crate) fn list<T>(
    what: &'static str,
    fill: impl Fn(*mut T, u32, *mut u32, u32) -> i32,
) -> Result<Vec<T>, SdkError> {
    let size = size_of::<T>() as u32;
    for _ in 0..4 {
        let mut count = 0;
        check(what, fill(std::ptr::null_mut(), 0, &mut count, size))?;
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut items: Vec<T> = Vec::with_capacity(count as usize);
        let mut found = 0;
        let code = fill(items.as_mut_ptr(), count, &mut found, size);
        if code == MORE_DATA {
            continue;
        }
        check(what, code)?;
        // SAFETY: VmbC wrote `found` items, or as many as there was room for, `count`, the
        // capacity.
        unsafe { items.set_len(found.min(count) as usize) };
        return Ok(items);
    }
    Err(failed(
        what,
        MORE_DATA,
        "the list kept growing as it was read",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_call_is_named_with_vimba_xs_name_for_its_code() {
        let error = check("VmbCameraOpen", IN_USE)
            .expect_err("failed")
            .to_string();
        assert_eq!(
            error,
            "Vimba X's VmbCameraOpen failed with error -27 (0xffffffe5): InUse"
        );
        assert_eq!(error_name(-40), "InsufficientBufferCount");
        assert_eq!(error_name(NOT_FOUND), "NotFound");
        assert_eq!(error_name(-41), "");
        assert_eq!(error_name(1), "");
        assert!(check("VmbStartup", SUCCESS).is_ok());
    }

    #[test]
    fn the_structs_are_the_sizes_vmbc_expects() {
        assert_eq!(size_of::<CameraInfoRaw>(), 80);
        assert_eq!(size_of::<TransportInfoRaw>(), 64);
        assert_eq!(size_of::<FeatureInfoRaw>(), 88);
        assert_eq!(size_of::<Frame>(), 112);
        assert_eq!(size_of::<VersionInfo>(), 12);
    }

    #[test]
    fn vmbcs_own_handle_is_a_one_at_each_end() {
        assert_eq!(SYSTEM as usize, 0x1000_0000_0000_0001);
    }

    #[test]
    fn text_is_read_from_c_strings_and_written_without_nulls() {
        let hello = c("he\0llo");
        assert_eq!(hello.as_bytes(), b"hello");
        // SAFETY: a C string that outlives the call.
        let read = unsafe { text(hello.as_ptr()) };
        // SAFETY: a null.
        let none = unsafe { text(std::ptr::null()) };
        assert_eq!((read.as_str(), none.as_str()), ("hello", ""));
    }

    #[test]
    fn a_list_is_read_as_vmbc_gives_it_and_asked_for_again_while_it_grows() {
        let listed = list::<u32>("a list", |items, length, found, _| {
            // SAFETY: the list's contract: `found` is a count to write.
            unsafe { found.write(3) };
            for i in 0..length.min(3) {
                // SAFETY: the list's contract: `length` items' room at `items`.
                unsafe { items.wrapping_add(i as usize).write(10 + i) };
            }
            SUCCESS
        })
        .expect("listed");
        assert_eq!(listed, [10, 11, 12]);
        let refused = list::<u32>("VmbCamerasList", |_, _, _, _| -2).expect_err("refused");
        assert!(refused.to_string().contains("ApiNotStarted"), "{refused}");
        // A list that grows as it is read is read again; one that keeps growing, refused.
        let asked = std::cell::Cell::new(0);
        let grows = list::<u32>("VmbCamerasList", |items, length, found, _| {
            asked.set(asked.get() + 1);
            // SAFETY: the list's contract: `found` is a count to write.
            unsafe { found.write(asked.get()) };
            if items.is_null() || length < 3 {
                return if items.is_null() { SUCCESS } else { MORE_DATA };
            }
            for i in 0..length {
                // SAFETY: the list's contract: `length` items' room at `items`.
                unsafe { items.wrapping_add(i as usize).write(i) };
            }
            SUCCESS
        })
        .expect("read again");
        assert_eq!((grows, asked.get()), (vec![0, 1, 2], 4));
        let endless = list::<u32>("VmbCamerasList", |items, _, found, _| {
            // SAFETY: the list's contract: `found` is a count to write.
            unsafe { found.write(1) };
            if items.is_null() { SUCCESS } else { MORE_DATA }
        });
        assert!(
            endless
                .expect_err("refused")
                .to_string()
                .contains("kept growing")
        );
        assert_eq!(
            list::<u32>("VmbCamerasList", |_, _, _, _| SUCCESS),
            Ok(vec![])
        );
    }
}
