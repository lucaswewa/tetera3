//! ABI 1: the C boundary between Tetera and an extension's library (ADR-0029).
//!
//! - **One symbol,** [`SYMBOL`], an [`Entry`]: it gives the extension's table, which lives as
//!   long as the library.
//! - **The extension's table,** [`ExtensionTable`]: its header first, then `describe`,
//!   `prepare`, `run` and `release`, for its nodes; then `check`, `migrate`, `start`, `work`
//!   and `cancel`, for its workflows (P2.12); then `create`, `call`, `abort` and `close`, for
//!   its devices (P2.25).
//! - **The host's table,** [`HostTable`], lent to every call with the call's context: its
//!   header first, then `describe`, `output`, `fail`, `log` and `release`; then `answer` and
//!   `call`, for a workflow's run (P2.12); then `stamp`, `begin`, `wait`, `wake`, `event`,
//!   `frame`, `deliver` and `ended`, which take a device's context (P2.25).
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
//! **A device** (P2.25, ADR-0037) is made by `create`, and kept by the library behind a handle
//! the host holds. Each of its calls is one `call` of JSON, from any of the host's threads at
//! once, numbered by the host so that `abort` can end it from any thread. With `create` the
//! host lends a second context, the device's own, which the library gives to the host's
//! device functions from any of its threads at once until `close` returns: the host's clock,
//! its waits, the device's events, and buffers for its camera's frames, which the host lends
//! and the library delivers.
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
//! reads nothing more of a table of another version. ABI 1 froze with the extension API's
//! 1.0 (P2.23, ADR-0035): its tables' layouts, its numbers and its functions are what they
//! were then, for every 1.x. A 1.x may add a function at a table's end alone, so each
//! table's header says its size too. A side refuses a table shorter than it was at the
//! freeze, [`HostTable::FROZEN`] and [`ExtensionTable::FROZEN`], as an alpha's; it takes a
//! longer one, a later 1.x's, and calls a function past the freeze only once the other
//! side's table holds it. Tests pin every layout, number and function.
//!
//! **What crosses as JSON** grows as the tables do: a 1.x may add a field the library reads,
//! which a library built for 1.0 ignores, but no field it must know, and no call or role it
//! doesn't have. The host reads what a library sends strictly, unknown fields refused, as a
//! library built for a later 1.x that sends more asks for that 1.x, and is refused by its
//! range first.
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

/// The host's context, opaque to the extension, given back to each of the host's functions:
/// one call's, or, for the functions that take a device's, the device's own, which lives from
/// the device's `create` until its `close` returns (P2.25).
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
    /// Gives the time on the clock of the device whose context is `dev`, from one reading:
    /// `mono` is set to its monotonic time, and `utc` to UTC, each in nanoseconds. This and
    /// the functions after it take a device's context, from any of the library's threads at
    /// once, until the device's `close` returns (P2.25).
    pub stamp: unsafe extern "C" fn(dev: Ctx, mono: *mut u64, utc: *mut i64) -> Status,
    /// Begins a wait on `dev`'s clock: its number, which `wait` and `wake` take; or 0, once
    /// the device is closing (P2.25).
    pub begin: unsafe extern "C" fn(dev: Ctx) -> u64,
    /// Waits on `dev`'s clock until `deadline`, in nanoseconds of its monotonic time, unless
    /// `wait`, a number `begin` gave, is woken: OK at the deadline, `woke` set to the time it
    /// woke at; CANCELLED if it is woken, before or as it waits, or the device is closing.
    /// Each number is waited on once (P2.25).
    pub wait: unsafe extern "C" fn(dev: Ctx, wait: u64, deadline: u64, woke: *mut u64) -> Status,
    /// Wakes `wait`, a number `begin` gave, from any thread: before it waits, as it does, or
    /// after, when it does nothing (P2.25).
    pub wake: unsafe extern "C" fn(dev: Ctx, wait: u64),
    /// Takes one of `dev`'s device's events, `json`, into its proxy's channel, in the order
    /// they come. CANCELLED once the device has failed: its proxy says why from then on, and
    /// takes no more of its events (P2.25).
    pub event: unsafe extern "C" fn(dev: Ctx, json: Str) -> Status,
    /// Lends a buffer for one frame for `call`, a snap's call or the `start` call that began
    /// a stream, laid out as `layout`, a frame's layout as JSON, says: `out` is set to its
    /// bytes, of kind [`Kind::BYTES`], for the library to fill and give to `deliver`. FAILED
    /// if no buffer is free: the frame is dropped, as a camera's is when it has none;
    /// CANCELLED if the call or the stream has ended, or the device has failed or is closing
    /// (P2.25).
    pub frame: unsafe extern "C" fn(dev: Ctx, call: u64, layout: Str, out: *mut Value) -> Status,
    /// Gives back the buffer at `value`'s `data`, which `frame` lent for `call`, once: as its
    /// frame, `meta` its metadata as JSON, delivered to the stream's sink on the calling
    /// thread, or kept for the snap's call to answer with; or unused, if `meta` is empty.
    /// CANCELLED if the call or the stream has ended: the frame is dropped (P2.25).
    pub deliver:
        unsafe extern "C" fn(dev: Ctx, call: u64, value: *const Value, meta: Str) -> Status,
    /// Says that the stream `call` began has ended, as the library has let go of its sink
    /// (P2.25).
    pub ended: unsafe extern "C" fn(dev: Ctx, call: u64),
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
    /// Makes a device of the provider of `kind`, with its settings, `settings` as JSON,
    /// checked: `device` is set to its handle, which the host gives to `call`, `abort` and
    /// `close`. `dev` is the device's own context, which the library gives to the host's
    /// device functions, from any of its threads, until `close` returns: the host's table,
    /// `host`, is lent as long, for them; `ctx` is the call's alone (P2.25).
    pub create: unsafe extern "C" fn(
        host: *const HostTable,
        ctx: Ctx,
        kind: Str,
        settings: Str,
        dev: Ctx,
        device: *mut u64,
    ) -> Status,
    /// Makes call `number` of device `device`, `request` as JSON, on the calling thread: OK,
    /// its answer given through the host's `answer`; or FAILED or PANICKED, and why. Calls
    /// come from any of the host's threads at once. `number` is the host's, never 0: `abort`
    /// takes it, and the frames given for the call, as a snap's or a stream's (P2.25).
    pub call: unsafe extern "C" fn(
        host: *const HostTable,
        ctx: Ctx,
        device: u64,
        number: u64,
        request: Str,
    ) -> Status,
    /// Ends call `number` of device `device`, from any thread, at any time, as the host's call
    /// is cancelled or abandoned: its waits end, and it ends as cancelled. Before the call
    /// begins, while it runs, or after it has ended, when it does nothing. It takes no host,
    /// and answers OK (P2.25).
    pub abort: unsafe extern "C" fn(device: u64, number: u64) -> Status,
    /// Drops device `device`, once, as the host drops it: its context isn't used once this
    /// returns (P2.25).
    pub close: unsafe extern "C" fn(host: *const HostTable, ctx: Ctx, device: u64),
}

/// A table's size, as its header says it.
const fn size_of<T>() -> u32 {
    std::mem::size_of::<T>() as u32
}

impl HostTable {
    /// Its size in ABI 1, as this crate builds it: [`HostTable::FROZEN`], and more once a
    /// 1.x adds a function at its end.
    pub const SIZE: u32 = size_of::<HostTable>();

    /// Its size when ABI 1 froze, at the extension API's 1.0: a library takes a host's table
    /// at least this long, and calls nothing past it unless the table holds it.
    pub const FROZEN: u32 = 128;
}

impl ExtensionTable {
    /// Its size in ABI 1, as this crate builds it: [`ExtensionTable::FROZEN`], and more once a
    /// 1.x adds a function at its end.
    pub const SIZE: u32 = size_of::<ExtensionTable>();

    /// Its size when ABI 1 froze, at the extension API's 1.0: the host takes a library's
    /// table at least this long, and calls nothing past it unless the table holds it.
    pub const FROZEN: u32 = 112;
}

// Each side takes the other's table as a `&HostTable` or a `&ExtensionTable` whole, which is
// sound only while each is as long as it was at the freeze. A 1.x that adds a function
// keeps those references to the frozen part, reads the new function by its offset once the
// other side's size holds it, and makes these `>=` (ADR-0035).
const _: () = assert!(HostTable::SIZE == HostTable::FROZEN);
const _: () = assert!(ExtensionTable::SIZE == ExtensionTable::FROZEN);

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
