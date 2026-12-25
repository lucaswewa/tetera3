//! Tables made by hand, as no library made with `export!` would make them: a library that
//! describes itself as this thread's test says, and whose steps break ABI 1's rules on
//! purpose, for the host to catch.
//!
//! Ported from Tetera's `tetera-ext/src/tests/raw.rs`, its tables of raw functions.

use crate::abi::{self, Ctx, ExtensionTable, Header, HostTable, Kind, Status, Str, Value};
use crate::library::{self, Library};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::Path;
use tetera_core::Result;
use tetera_ext_api::About;

/// How the crafted library answers `describe`, on this thread.
#[derive(Clone)]
pub(super) enum Describe {
    /// Gives this description, and answers OK.
    Gives(String),
    /// Gives nothing, and answers OK.
    Nothing,
    /// Says this failure, as ABI 1's JSON or not, and answers this status.
    Fails(&'static str, Status),
    /// Gives its description twice, and answers OK.
    Twice(String),
}

/// What a crafted step does as it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Run {
    /// Makes output 1 alone: a gap at 0.
    Gap,
    /// Makes output 0, and output 0 again, and answers as the host answered.
    Twice,
    /// Makes output 0, and output 0 again, and answers OK though the host refused it.
    Ignores,
    /// Answers a status ABI 1 hasn't.
    Status,
    /// Makes output 0, an image, which ABI 1 doesn't carry.
    Image,
    /// Makes nothing, and answers OK.
    Nothing,
}

thread_local! {
    static DESCRIBE: RefCell<Describe> = const { RefCell::new(Describe::Nothing) };
    /// The crafted steps released on this thread, as each is released on the thread that
    /// drops it.
    static RELEASED: Cell<usize> = const { Cell::new(0) };
}

/// Sets how the crafted library describes itself on this thread.
pub(super) fn describing(how: Describe) {
    DESCRIBE.set(how);
}

/// The crafted steps released on this thread so far.
pub(super) fn released() -> usize {
    RELEASED.get()
}

/// The description of extension `about`, as ABI 1 has it, with these nodes.
pub(super) fn description(about: &About, nodes: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "about": about, "nodes": nodes })
}

/// A node's descriptor, 1.0.0, of a scalar in and a scalar out, as JSON.
pub(super) fn scalar_node(id: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "version": "1.0.0",
        "summary": "A crafted node.",
        "inputs": [{ "name": "x", "type": { "kind": "scalar" }, "summary": "A number." }],
        "outputs": [{ "name": "y", "type": { "kind": "scalar" }, "summary": "A number." }],
        "parameters": { "type": "object" },
        "backends": "cpu",
    })
}

/// The host's table, as the crafted functions are lent it.
#[allow(unsafe_code)]
fn host<'a>(host: *const HostTable) -> &'a HostTable {
    // SAFETY: the host lends its static table, never null.
    unsafe { &*host }
}

#[allow(unsafe_code)]
unsafe extern "C" fn describe(h: *const HostTable, ctx: Ctx) -> Status {
    let h = host(h);
    // SAFETY: the context and the texts lent are the host's call's, for the call.
    unsafe {
        match DESCRIBE.with_borrow(Describe::clone) {
            Describe::Gives(json) => (h.describe)(ctx, Str::of(&json)),
            Describe::Nothing => Status::OK,
            Describe::Fails(why, status) => {
                (h.fail)(ctx, Str::of(why));
                status
            }
            Describe::Twice(json) => {
                (h.describe)(ctx, Str::of(&json));
                (h.describe)(ctx, Str::of(&json));
                Status::OK
            }
        }
    }
}

/// A crafted step: what it does as it runs.
type Crafted = Run;

#[allow(unsafe_code)]
unsafe extern "C" fn prepare(
    h: *const HostTable,
    ctx: Ctx,
    node: Str,
    _: Str,
    _: Str,
    step: *mut *mut c_void,
) -> Status {
    let h = host(h);
    // SAFETY: the host lends the texts for the call.
    let node = unsafe { node.as_str() }.unwrap_or_default();
    let made = |run: Run| Box::into_raw(Box::new(run)).cast::<c_void>();
    // SAFETY: the host lends the step's place and the context for the call.
    unsafe {
        match node {
            "crafted.gap" => *step = made(Run::Gap),
            "crafted.twice" => *step = made(Run::Twice),
            "crafted.ignores" => *step = made(Run::Ignores),
            "crafted.status" => *step = made(Run::Status),
            "crafted.image" => *step = made(Run::Image),
            "crafted.nothing" => *step = made(Run::Nothing),
            // A step given, and a failure said: the host releases the step.
            "crafted.given_and_failed" => {
                *step = made(Run::Nothing);
                (h.fail)(ctx, Str::of("it gave a step, and failed"));
                return Status::FAILED;
            }
            // A step given, and a failure said, and OK answered: failed all the same.
            "crafted.ok_and_failed" => {
                *step = made(Run::Nothing);
                (h.fail)(ctx, Str::of("it gave a step, failed, and answered OK"));
            }
            // No step, and OK.
            "crafted.no_step" => {}
            // A status ABI 1 hasn't.
            "crafted.prepare_status" => return Status(9),
            // A failure, said in words alone.
            _ => {
                (h.fail)(ctx, Str::of("no such node"));
                return Status::FAILED;
            }
        }
    }
    Status::OK
}

#[allow(unsafe_code)]
unsafe extern "C" fn run(
    h: *const HostTable,
    ctx: Ctx,
    step: *mut c_void,
    _: *const Value,
    _: usize,
) -> Status {
    let h = host(h);
    let scalar = Value {
        kind: Kind::SCALAR,
        scalar: 1.0,
        ..Value::NONE
    };
    let mut out = Value::NONE;
    // SAFETY: the step is one `prepare` made; the context, and the specs and the value to fill
    // lent, are the call's.
    unsafe {
        match *step.cast::<Crafted>() {
            Run::Gap => (h.output)(ctx, 1, &scalar, &raw mut out),
            Run::Twice => {
                (h.output)(ctx, 0, &scalar, &raw mut out);
                (h.output)(ctx, 0, &scalar, &raw mut out)
            }
            Run::Ignores => {
                (h.output)(ctx, 0, &scalar, &raw mut out);
                (h.output)(ctx, 0, &scalar, &raw mut out);
                Status::OK
            }
            Run::Status => Status(7),
            Run::Image => {
                let image = Value {
                    kind: Kind(2),
                    ..Value::NONE
                };
                (h.output)(ctx, 0, &image, &raw mut out)
            }
            Run::Nothing => Status::OK,
        }
    }
}

#[allow(unsafe_code)]
unsafe extern "C" fn release(_: *const HostTable, _: Ctx, step: *mut c_void) {
    if !step.is_null() {
        // SAFETY: the step is one `prepare` made, released once.
        drop(unsafe { Box::from_raw(step.cast::<Crafted>()) });
        RELEASED.set(RELEASED.get() + 1);
    }
}

/// The crafted library's table, ABI 1's.
pub(super) static TABLE: ExtensionTable = ExtensionTable {
    header: Header {
        abi: abi::ABI,
        size: ExtensionTable::SIZE,
    },
    describe,
    prepare,
    run,
    release,
};

/// The crafted library, `about`, as loaded from a path it doesn't have, from `table`.
#[allow(unsafe_code)]
pub(super) fn from(about: About, table: *const ExtensionTable) -> Result<Library> {
    // SAFETY: each test's table is static: null, or a table of some ABI, which begins with its
    // version; in ABI 1, of the size its header says.
    unsafe { library::from_table(about, Path::new(r"C:\crafted\crafted.dll"), table) }
}
