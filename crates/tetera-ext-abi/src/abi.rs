//! ABI 1: the C boundary between Tetera and an extension's library (ADR-0029).
//!
//! - **One symbol,** [`SYMBOL`], an [`Entry`]: it gives the extension's table, which lives as
//!   long as the library.
//! - **The extension's table,** [`ExtensionTable`]: its header first, then `describe`,
//!   `prepare`, `run` and `release`, for its nodes; then `check`, `migrate`, `start`, `work`
//!   and `cancel`, for its workflows (P2.12).
//! - **The host's table,** [`HostTable`], lent to every call with the call's context: its
//!   header first, then `describe`, `output`, `fail`, `log` and `release`; then `answer` and
//!   `call`, for a workflow's run (P2.12).
//! - **Values,** [`Value`]: a node's inputs and outputs, each in one layout, its [`Kind`]
//!   saying which fields it uses. ABI 1 carries every value the pipeline has on the host:
//!   raw mosaics, images, masks, scalars, tables and JPEG images (P2.10b); and bytes, for a
//!   workflow's calls (P2.12).
//! - **Statuses,** [`Status`]: OK, FAILED, PANICKED and CANCELLED.
//! - **What crosses as text** is JSON: the extension's description, each node's parameters,
//!   a table, a failure ([`crate::json`]), and a workflow's settings, calls and result.
//!
//! **A workflow's run** (P2.12) is one call to `work`, on a thread of the host's job, which
//! returns when the run ends. The run asks the host for what it does through `call`, one call
//! at a time: a device's call, a frame, a dataset written or read, the lock, the clock, the
//! settings kept, its progress and its log. The host may cancel it through `cancel`, from any
//! thread, as `start` gives it a handle before `work` runs it.
//!
//! **Ownership:** the host owns every buffer. Inputs are lent for a call, read only, by their
//! address and layout. Outputs are made by the host through `output`, at the sizes the
//! library asks for, and kept by it. Each input lent and each output made with a buffer is
//! given back through the host's `release`, once, before the call returns: one kept past its
//! call fails the call, and its step runs no more. Text, a [`Str`], is borrowed for the call
//! both ways. Nothing is freed across the boundary, but a step, which only the extension's
//! `release` drops.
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
    /// A workflow's run ended as its job was cancelled: what the cancel said given through
    /// the host's `fail` (P2.12).
    pub const CANCELLED: Status = Status(3);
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

/// What a [`Value`] holds. A frame's or an image's kind says its samples' type too. 1 to 4
/// are Tetera's numbers, and the kinds ABI 1 adds come after the last.
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Kind(pub u32);

impl Kind {
    /// Nothing.
    pub const NONE: Kind = Kind(0);
    /// A raw mosaic of 16-bit sites: one channel, its first tile `bayer`, one of [`bayer`]'s,
    /// and `bits` of each site significant, 1 to 16.
    pub const RAW_U16: Kind = Kind(1);
    /// An image of `u8` samples: 1, 3 or 4 channels.
    pub const IMAGE_U8: Kind = Kind(2);
    /// An image of `u16` samples: 1, 3 or 4 channels.
    pub const IMAGE_U16: Kind = Kind(3);
    /// An image of `f32` samples: 1, 3 or 4 channels.
    pub const IMAGE_F32: Kind = Kind(4);
    /// One number, `scalar`.
    pub const SCALAR: Kind = Kind(5);
    /// A table, `text` as a JSON object.
    pub const TABLE: Kind = Kind(6);
    /// A raw mosaic of 8-bit sites: as [`Kind::RAW_U16`]'s, with 1 to 8 bits significant.
    pub const RAW_U8: Kind = Kind(7);
    /// A mask: a byte a pixel, one channel, 0 outside and anything else inside.
    pub const MASK: Kind = Kind(8);
    /// A JPEG image: its `len` bytes at `data`.
    pub const JPEG: Kind = Kind(9);
    /// Bytes, its `len` at `data`, which a workflow's call says what they are: a frame's
    /// samples, as its layout packs them, or an artifact's bytes (P2.12).
    pub const BYTES: Kind = Kind(10);
}

/// A raw mosaic's first 2 × 2 tile, its `bayer`, read across its first row then its second,
/// as Tetera numbered them.
pub mod bayer {
    /// Red, green / green, blue.
    pub const RGGB: u32 = 0;
    /// Blue, green / green, red.
    pub const BGGR: u32 = 1;
    /// Green, red / blue, green.
    pub const GRBG: u32 = 2;
    /// Green, blue / red, green.
    pub const GBRG: u32 = 3;
}

/// A value on a port, in one layout for every [`Kind`], which says the fields it uses; the
/// rest are zero.
///
/// - **A frame or an image:** `channels`, `width`, `height`, `stride`, `data` and `len`, and
///   a raw mosaic's `bayer` and `bits`. Its rows are `stride` bytes apart, whole samples and
///   at least a row's, and its `len` bytes at `data`, aligned for its samples, hold every
///   row.
/// - **A JPEG image,** and **bytes:** its `len` bytes at `data`.
/// - **A scalar:** `scalar`. **A table:** `text`.
///
/// An output's spec, which the library gives the host's `output`, says the sizes it asks for:
/// a frame's or an image's but its `stride`, `data` and `len`, which the host fills; a JPEG
/// image's `len`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Value {
    /// What it holds.
    pub kind: Kind,
    /// An image's samples to a pixel: 1, 3 or 4; a mosaic's and a mask's, 1.
    pub channels: u32,
    /// Pixels, or sites, in a row.
    pub width: u32,
    /// Rows.
    pub height: u32,
    /// Bytes from one row's start to the next's.
    pub stride: usize,
    /// A mosaic's first 2 × 2 tile, one of [`bayer`]'s.
    pub bayer: u32,
    /// A mosaic's significant bits.
    pub bits: u32,
    /// The samples, row after row, or the encoded bytes: the host's, lent for the call, read
    /// only, or made for it.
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
    /// buffer the host's, zeroed, for the library to fill. Each output is made once.
    pub output:
        unsafe extern "C" fn(ctx: Ctx, index: usize, spec: *const Value, out: *mut Value) -> Status,
    /// Takes why the call failed: JSON, a failure's kind, message, context and the pointer to
    /// a parameter, or text, which is an internal error.
    pub fail: unsafe extern "C" fn(ctx: Ctx, why: Str),
    /// Writes `message` into the server's log at `level`, with the extension's ID.
    pub log: unsafe extern "C" fn(ctx: Ctx, level: u32, message: Str),
    /// Gives back `value`, found by its `data`: an input the host lent, or an output it made,
    /// with a buffer. Each is given back once, before the call it is lent to returns: one kept
    /// past its call fails the call, and its step runs no more (P2.10b).
    pub release: unsafe extern "C" fn(ctx: Ctx, value: *const Value) -> Status,
    /// Takes the call's answer, as JSON, once: a workflow's settings migrated, during
    /// `migrate`, or its run's result, during `work` (P2.12).
    pub answer: unsafe extern "C" fn(ctx: Ctx, json: Str) -> Status,
    /// Makes one of a workflow's calls of the host, during its run's `work`: `request`, the
    /// call, as JSON; `given`, unless it is null, the bytes it gives, of kind
    /// [`Kind::BYTES`], lent for the call and read only. `reply` is set to the reply, as
    /// JSON: on OK, the answer; on FAILED, why. `lent` is set to the bytes the reply lends,
    /// of kind [`Kind::BYTES`], read only, or to [`Value::NONE`]. Both stay the host's,
    /// unchanged, until the library's next `call` or the end of `work`: the library copies
    /// what it keeps. Calls come one at a time, from any of the library's threads, while
    /// `work` runs (P2.12).
    pub call: unsafe extern "C" fn(
        ctx: Ctx,
        request: Str,
        given: *const Value,
        reply: *mut Str,
        lent: *mut Value,
    ) -> Status,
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
    /// Checks `values`, as JSON, settings of the workflow `workflow`, by their own check and
    /// the workflow's: OK, or FAILED and why (P2.12).
    pub check: unsafe extern "C" fn(
        host: *const HostTable,
        ctx: Ctx,
        workflow: Str,
        values: Str,
    ) -> Status,
    /// Migrates `stored`, settings of the workflow `workflow` as a store keeps them, as JSON,
    /// to the workflow's version: their values given through the host's `answer` (P2.12).
    pub migrate: unsafe extern "C" fn(
        host: *const HostTable,
        ctx: Ctx,
        workflow: Str,
        stored: Str,
    ) -> Status,
    /// Begins a workflow's run: `run` is set to its handle, which the host gives to `work`
    /// once, and to `cancel` (P2.12).
    pub start: unsafe extern "C" fn(host: *const HostTable, ctx: Ctx, run: *mut u64) -> Status,
    /// Runs `run` as `request`, as JSON, says, on the calling thread, until it ends: OK, its
    /// result given through the host's `answer`; CANCELLED, or FAILED, and why. Its calls of
    /// the host go through `call`. The run ends with it (P2.12).
    pub work:
        unsafe extern "C" fn(host: *const HostTable, ctx: Ctx, run: u64, request: Str) -> Status,
    /// Cancels `run`, from any thread, as its job is cancelled: before `work` runs it, while
    /// it does, or after, when it does nothing. Its waits on the host end, and its checks say
    /// it is cancelled. It takes no host, and answers OK (P2.12).
    pub cancel: unsafe extern "C" fn(run: u64) -> Status,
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
