//! ABI 1: the C boundary between Tetera and an extension's library (ADR-0029).
//!
//! - **One symbol,** [`SYMBOL`], an [`Entry`]: it gives the extension's table, which lives as
//!   long as the library.
//! - **The extension's table,** [`ExtensionTable`]: its header first, then `describe`,
//!   `prepare`, `run` and `release`.
//! - **The host's table,** [`HostTable`], lent to every call with the call's context: its
//!   header first, then `describe`, `output`, `fail` and `log`.
//! - **Values,** [`Value`]: a node's inputs and outputs, each in one layout, its [`Kind`]
//!   saying which fields it uses. ABI 1 carries data alone so far: a scalar and a table.
//!   Frames and images come in the same layout (P2.10b), so it is fixed now.
//! - **Statuses,** [`Status`]: OK, FAILED and PANICKED.
//! - **What crosses as text** is JSON: the extension's description, each node's parameters,
//!   a table, and a failure ([`crate::json`]).
//!
//! **Ownership:** the host owns every buffer. Inputs are lent for a call; outputs are made by
//! the host through `output`, and kept by it. Text, a [`Str`], is borrowed for the call both
//! ways. Nothing is freed across the boundary, but a step, which only `release` drops.
//!
//! **Versions:** every table starts with its [`Header`], the ABI's version first: a side
//! reads nothing more of a table of another version. Until the extension API's 1.0 freezes
//! it (P2.23), ABI 1 grows at its tables' ends alone, so each table's header says its size
//! too: a side refuses a table too short for what it calls. Tests pin every layout, number
//! and function.
//!
//! **Kinds and statuses are numbers,** not Rust enums: a value the other side sends that this
//! one doesn't know must be refused, never read as a variant that isn't there.

use std::ffi::c_void;

/// This crate's ABI version.
pub const ABI: u32 = 1;

/// The name of the one symbol an extension's library exports, with its nul.
pub const SYMBOL: &[u8] = b"tetera_extension\0";

/// What [`SYMBOL`] is: it gives the extension's table, or null if it can't.
pub type Entry = unsafe extern "C" fn() -> *const ExtensionTable;

/// The host's context for one call, opaque to the extension, given back to each of the
/// host's functions.
pub type Ctx = *mut c_void;

/// What every table starts with, in every ABI: its version, then, in ABI 1, its size.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// The ABI it is built for. A side reads nothing more of a table of another.
    pub abi: u32,
    /// Its size in bytes, as it was built: a side calls only what lies within it.
    pub size: u32,
}

/// How a call ended.
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Status(pub u32);

impl Status {
    /// It did what it was asked.
    pub const OK: Status = Status(0);
    /// It failed, and said why through the host's `fail`.
    pub const FAILED: Status = Status(1);
    /// It panicked: the panic was caught, and its message given through the host's `fail`.
    pub const PANICKED: Status = Status(2);
}

/// Text borrowed for a call: UTF-8, not nul-terminated.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Str {
    /// Its first byte; anything, if `len` is 0.
    pub ptr: *const u8,
    /// Its length in bytes.
    pub len: usize,
}

impl Str {
    /// No text.
    pub const EMPTY: Str = Str {
        ptr: std::ptr::null(),
        len: 0,
    };

    /// `text`, borrowed: it must outlive the call it is lent to.
    pub fn of(text: &str) -> Self {
        Self {
            ptr: text.as_ptr(),
            len: text.len(),
        }
    }

    /// The text, if it is UTF-8.
    ///
    /// # Safety
    ///
    /// `ptr` must point at `len` readable bytes that stay unchanged for `'a`, or `len` must
    /// be 0.
    #[allow(unsafe_code)]
    pub unsafe fn as_str<'a>(self) -> Option<&'a str> {
        if self.len == 0 {
            return Some("");
        }
        if self.ptr.is_null() {
            return None;
        }
        // SAFETY: the caller promises `len` readable bytes at `ptr`, unchanged for `'a`.
        let bytes = unsafe { std::slice::from_raw_parts(self.ptr, self.len) };
        std::str::from_utf8(bytes).ok()
    }
}

/// What a [`Value`] holds. 1 to 4 are kept for frames and images, as Tetera numbered them: a
/// raw mosaic, and images of `u8`, `u16` and `f32` samples (P2.10b).
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Kind(pub u32);

impl Kind {
    /// Nothing.
    pub const NONE: Kind = Kind(0);
    /// One number, `scalar`.
    pub const SCALAR: Kind = Kind(5);
    /// A table, `text` as a JSON object.
    pub const TABLE: Kind = Kind(6);
}

/// A value on a port, in one layout for every [`Kind`]. A scalar uses `scalar`, and a table
/// `text`; the fields of a frame or an image wait for them (P2.10b).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Value {
    /// What it holds; the fields it doesn't use are zero.
    pub kind: Kind,
    /// An image's samples to a pixel.
    pub channels: u32,
    /// Pixels, or sites, in a row.
    pub width: u32,
    /// Rows.
    pub height: u32,
    /// Bytes from one row's start to the next's.
    pub stride: usize,
    /// A mosaic's first 2 × 2 tile.
    pub bayer: u32,
    /// A mosaic's significant bits.
    pub bits: u32,
    /// The samples, row after row, owned by the host.
    pub data: *mut u8,
    /// The bytes at `data`.
    pub len: usize,
    /// A scalar's number.
    pub scalar: f64,
    /// A table's JSON.
    pub text: Str,
}

impl Value {
    /// Nothing: every field zero.
    pub const NONE: Value = Value {
        kind: Kind::NONE,
        channels: 0,
        width: 0,
        height: 0,
        stride: 0,
        bayer: 0,
        bits: 0,
        data: std::ptr::null_mut(),
        len: 0,
        scalar: 0.0,
        text: Str::EMPTY,
    };
}

/// A log record's level, for the host's `log`.
pub mod level {
    /// An error.
    pub const ERROR: u32 = 1;
    /// A warning.
    pub const WARN: u32 = 2;
    /// Information.
    pub const INFO: u32 = 3;
    /// Detail, for debugging.
    pub const DEBUG: u32 = 4;
}

/// The host's functions, lent to every call. Each catches its own panics: none unwinds into
/// the extension.
#[repr(C)]
#[derive(Debug)]
pub struct HostTable {
    /// Its version and size.
    pub header: Header,
    /// Takes the extension's description, as JSON, during `describe`, once.
    pub describe: unsafe extern "C" fn(ctx: Ctx, json: Str) -> Status,
    /// Makes output `index` as `spec` says, during a step's run: `out` is the value made, its
    /// buffers the host's. Each output is made once.
    pub output:
        unsafe extern "C" fn(ctx: Ctx, index: usize, spec: *const Value, out: *mut Value) -> Status,
    /// Takes why the call failed: JSON, a failure's kind, message, context and the pointer to
    /// a parameter, or text, which is an internal error.
    pub fail: unsafe extern "C" fn(ctx: Ctx, why: Str),
    /// Writes `message` into the server's log at `level`, with the extension's ID.
    pub log: unsafe extern "C" fn(ctx: Ctx, level: u32, message: Str),
}

/// The extension's functions. Each catches its own panics: none unwinds into the host.
#[repr(C)]
#[derive(Debug)]
pub struct ExtensionTable {
    /// Its version and size, read before anything else.
    pub header: Header,
    /// Gives the extension's description, as JSON, through the host's `describe`.
    pub describe: unsafe extern "C" fn(host: *const HostTable, ctx: Ctx) -> Status,
    /// Prepares node `node` at `version` with its parameters, `params` as JSON: `step` is set
    /// to the step, which may keep state between runs.
    pub prepare: unsafe extern "C" fn(
        host: *const HostTable,
        ctx: Ctx,
        node: Str,
        version: Str,
        params: Str,
        step: *mut *mut c_void,
    ) -> Status,
    /// Runs `step` on `count` inputs at `inputs`, lent for the call: its outputs made through
    /// the host's `output`, in order.
    pub run: unsafe extern "C" fn(
        host: *const HostTable,
        ctx: Ctx,
        step: *mut c_void,
        inputs: *const Value,
        count: usize,
    ) -> Status,
    /// Drops `step`, once.
    pub release: unsafe extern "C" fn(host: *const HostTable, ctx: Ctx, step: *mut c_void),
}

/// A table's size, as its header says it.
const fn size_of<T>() -> u32 {
    std::mem::size_of::<T>() as u32
}

impl HostTable {
    /// Its size in ABI 1, as this crate builds it: a host's table must be at least this.
    pub const SIZE: u32 = size_of::<HostTable>();
}

impl ExtensionTable {
    /// Its size in ABI 1, as this crate builds it: a library's table must be at least this.
    pub const SIZE: u32 = size_of::<ExtensionTable>();
}

/// The header of the table at `table`, read field by field: its size only if its version
/// is this crate's, as a table of another ABI may have none.
///
/// # Safety
///
/// `table` must be non-null, aligned for a `u32`, and point at a table of some ABI, which
/// begins with its version: and, if that is ABI 1's, with its size after it.
#[allow(unsafe_code)]
pub(crate) unsafe fn read_header(table: *const c_void) -> (u32, Option<u32>) {
    let fields = table.cast::<u32>();
    // SAFETY: every table of every ABI begins with its version, a `u32`, as the caller
    // promises.
    let abi = unsafe { fields.read() };
    if abi != ABI {
        return (abi, None);
    }
    // SAFETY: an ABI 1 table's size follows its version, in its `Header`.
    let size = unsafe { fields.add(1).read() };
    (abi, Some(size))
}
