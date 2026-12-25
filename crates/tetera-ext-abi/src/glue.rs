//! The library's side of ABI 1 (ADR-0029): what [`export!`](crate::export) expands into
//! calls. Not for extensions to call.
//!
//! - **The extension** is made the first time the host asks for the table, and kept as long
//!   as the library. If making it panics, no table is given.
//! - **`describe`** installs it in a registrar of the library's own, as the server installs
//!   one built into it, and describes what it registered. The registrar is kept, and every
//!   step is prepared from it.
//! - **`prepare`, `run` and `release`:** a node's step made, run and dropped across the
//!   boundary, on the values ABI 1 carries.
//! - **A run's values:** each input read through a view checked against its layout, copied
//!   into a value of the library's own, and given back to the host at once; each output
//!   asked of the host at its sizes, written into the buffer the host made, and given back.
//!   A step that keeps an input past its call fails the call: a step keeps a copy of what it
//!   is lent, never the value, so that the host may lend its own buffers without a copy, as
//!   ABI 1 lets it.
//! - **Every call is guarded:** a panic is caught, and its message given to the host as the
//!   call's failure. A library built to abort on a panic is refused as it describes itself,
//!   as its panics can't be caught.
//!
//! Each use of `export!` has a [`Slot`] of its own, a type whose [`State`] its table's
//! functions find: so a library has one extension, and a test may make several.

use crate::abi::{self, Ctx, ExtensionTable, Header, HostTable, Status, Str, Value};
use crate::json::{Description, Failure};
use crate::values;
use std::any::Any;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use tetera_core::ErrorKind;
use tetera_ext_api::semver::Version;
use tetera_ext_api::{Extension, Registrar};
use tetera_node_api::{Context, Step};

/// What a library keeps: its extension, and the registrar it was installed in, or why it
/// wasn't.
pub struct State {
    extension: OnceLock<Box<dyn Extension>>,
    installed: OnceLock<Result<Registrar, Failure>>,
}

impl State {
    /// Nothing yet: `const`, for a static.
    pub const fn new() -> Self {
        Self {
            extension: OnceLock::new(),
            installed: OnceLock::new(),
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

/// Where a library's [`State`] is: a type of its own for each use of
/// [`export!`](crate::export).
pub trait Slot: 'static {
    /// Its state.
    fn state() -> &'static State;
}

/// The table of the extension in slot `S`, claiming ABI `abi`.
pub const fn table_of<S: Slot>(abi: u32) -> ExtensionTable {
    ExtensionTable {
        header: Header {
            abi,
            size: ExtensionTable::SIZE,
        },
        describe: describe::<S>,
        prepare: prepare::<S>,
        run,
        release,
    }
}

/// `table`, its extension, made by `make`, kept in `state` first: null if making it
/// panicked.
pub fn entry(
    table: &'static ExtensionTable,
    state: &'static State,
    make: fn() -> Box<dyn Extension>,
) -> *const ExtensionTable {
    let made = catch_unwind(AssertUnwindSafe(|| {
        state.extension.get_or_init(make);
    }));
    match made {
        Ok(()) => table,
        Err(_) => std::ptr::null(),
    }
}

/// A panic's message.
pub fn message(panic: &(dyn Any + Send)) -> String {
    (panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".to_owned())
}

/// Why a library built as it is can't be loaded, if it can't: one built to abort on a panic
/// would end the server at its first, as the glue couldn't catch it.
pub fn refusal(aborts: bool) -> Option<&'static str> {
    aborts.then_some(
        "it is built with `panic = \"abort\"`, so a panic in it would end the server: build it \
         to unwind, as Rust does by default",
    )
}

/// The host, during one call: its functions, safely.
struct Host<'a> {
    table: &'a HostTable,
    ctx: Ctx,
}

impl Host<'_> {
    #[allow(unsafe_code)]
    fn describe(&self, json: &str) -> Status {
        // SAFETY: the table and its context are the host's for this call (`host`), and the
        // text outlives it.
        unsafe { (self.table.describe)(self.ctx, Str::of(json)) }
    }

    /// Output `index`, made as `spec` asks: none if the host refused it, as it knows why.
    #[allow(unsafe_code)]
    fn output(&self, index: usize, spec: &Value) -> Option<Value> {
        let mut made = Value::NONE;
        // SAFETY: as for `describe`; the spec, its text and the value to fill outlive it.
        let status = unsafe { (self.table.output)(self.ctx, index, spec, &raw mut made) };
        (status == Status::OK).then_some(made)
    }

    /// Gives back `value`, lent or made by the host. A release the host refuses fails the
    /// call, as the host knows why.
    #[allow(unsafe_code)]
    fn release(&self, value: &Value) {
        // SAFETY: as for `describe`; the value outlives it.
        unsafe { (self.table.release)(self.ctx, value) };
    }

    #[allow(unsafe_code)]
    fn fail(&self, failure: &Failure) {
        let json = failure.to_json();
        // SAFETY: as for `describe`.
        unsafe { (self.table.fail)(self.ctx, Str::of(&json)) }
    }

    #[allow(unsafe_code)]
    fn log(&self, level: u32, message: &str) {
        // SAFETY: as for `describe`.
        unsafe { (self.table.log)(self.ctx, level, Str::of(message)) }
    }
}

/// The host for this call, from what it lent: none if it lent no table, or one of another
/// ABI, or one too short for this crate's calls. Nothing of such a table is called.
///
/// # Safety
///
/// `table` must be null, or the host's table, which begins with its header, for the length
/// of the call.
#[allow(unsafe_code)]
unsafe fn host<'a>(table: *const HostTable, ctx: Ctx) -> Option<Host<'a>> {
    if table.is_null() {
        return None;
    }
    // SAFETY: a host's table begins with its version, and its size after it in ABI 1, as the
    // caller promises; checked non-null.
    let (version, size) = unsafe { abi::read_header(table.cast()) };
    if version != abi::ABI || size? < HostTable::SIZE {
        return None;
    }
    // SAFETY: an ABI 1 table at least as long as this crate's, the host's for the call.
    let table = unsafe { &*table };
    Some(Host { table, ctx })
}

/// A value the host lent or made, given back to it once, when this drops: on every way out
/// of the call, a panic's too. One without a buffer is the library's, and isn't given back.
struct Loan<'a> {
    host: &'a Host<'a>,
    value: Value,
}

impl Drop for Loan<'_> {
    fn drop(&mut self) {
        if !self.value.data.is_null() {
            self.host.release(&self.value);
        }
    }
}

/// Runs `call`, its panic caught and told to the host as the call's failure.
fn guarded(host: &Host<'_>, call: impl FnOnce() -> Status) -> Status {
    match catch_unwind(AssertUnwindSafe(call)) {
        Ok(status) => status,
        Err(panic) => {
            let said = format!("it panicked: {}", message(panic.as_ref()));
            host.fail(&Failure::internal(said));
            Status::PANICKED
        }
    }
}

/// Tells the host why the call failed.
fn failed(host: &Host<'_>, failure: Failure) -> Status {
    host.fail(&failure);
    Status::FAILED
}

#[allow(unsafe_code)]
unsafe extern "C" fn describe<S: Slot>(table: *const HostTable, ctx: Ctx) -> Status {
    // SAFETY: the host lends its table and context for this call.
    let Some(host) = (unsafe { host(table, ctx) }) else {
        return Status::FAILED;
    };
    guarded(&host, || match described(S::state()) {
        Ok(json) => host.describe(&json),
        Err(failure) => failed(&host, failure),
    })
}

/// The extension's description, as JSON, installed first if it isn't yet.
fn described(state: &State) -> Result<String, Failure> {
    if let Some(why) = refusal(cfg!(panic = "abort")) {
        return Err(Failure::invalid(why));
    }
    let extension = (state.extension.get()).ok_or_else(|| unmade("describe"))?;
    let installed = state.installed.get_or_init(|| install(extension.as_ref()));
    let registrar = installed.as_ref().map_err(Clone::clone)?;
    let about = (registrar.extensions().first().cloned())
        .ok_or_else(|| Failure::internal("its registrar holds no extension"))?;
    let unwritten =
        |e: serde_json::Error| Failure::internal(format!("its description won't serialise: {e}"));
    let description = Description::of(about, registrar).map_err(unwritten)?;
    serde_json::to_string(&description).map_err(unwritten)
}

/// `extension` installed in a registrar of its own, or why it wasn't.
fn install(extension: &dyn Extension) -> Result<Registrar, Failure> {
    let mut registrar = Registrar::new();
    registrar.install(extension).map_err(|e| Failure::of(&e))?;
    Ok(registrar)
}

/// The failure of a call made before the extension was.
fn unmade(function: &str) -> Failure {
    Failure::internal(format!(
        "`{function}` was called before the extension was made"
    ))
}

/// A step, as the glue keeps it behind the handle the host holds.
type Kept = Box<dyn Step>;

#[allow(unsafe_code)]
unsafe extern "C" fn prepare<S: Slot>(
    table: *const HostTable,
    ctx: Ctx,
    node: Str,
    version: Str,
    params: Str,
    step: *mut *mut c_void,
) -> Status {
    // SAFETY: the host lends its table, its context and the three texts for this call.
    let (host, texts) = unsafe {
        (
            host(table, ctx),
            [node.as_str(), version.as_str(), params.as_str()],
        )
    };
    let Some(host) = host else {
        return Status::FAILED;
    };
    guarded(&host, || {
        let ([Some(node), Some(version), Some(params)], false) = (texts, step.is_null()) else {
            return failed(
                &host,
                Failure::internal(
                    "the call to `prepare` isn't ABI 1's: a text that isn't UTF-8, or no \
                     place for the step",
                ),
            );
        };
        match prepared(S::state(), node, version, params) {
            Ok(made) => {
                let kept: *mut Kept = Box::into_raw(Box::new(made));
                // SAFETY: the host lends the step's place for this call, checked non-null.
                unsafe { step.write(kept.cast()) };
                Status::OK
            }
            Err(failure) => failed(&host, failure),
        }
    })
}

/// Node `node` at `version`, from the registrar the extension was installed in, prepared
/// with `params`.
fn prepared(state: &State, node: &str, version: &str, params: &str) -> Result<Kept, Failure> {
    let Some(Ok(registrar)) = state.installed.get() else {
        return Err(Failure::internal(
            "`prepare` was called before the extension described itself",
        ));
    };
    let version = Version::parse(version)
        .map_err(|e| Failure::invalid(format!("`{version}` isn't a version: {e}")))?;
    let parameters: serde_json::Value = serde_json::from_str(params)
        .map_err(|e| Failure::invalid(format!("its parameters aren't JSON: {e}")))?;
    let registered = registrar
        .nodes()
        .get(node, &version)
        .ok_or_else(|| Failure {
            kind: ErrorKind::NotFound,
            ..Failure::internal(format!("it has no node `{node}` version `{version}`"))
        })?;
    registered
        .item
        .prepare(&parameters)
        .map_err(|e| Failure::of(&e))
}

#[allow(unsafe_code)]
unsafe extern "C" fn run(
    table: *const HostTable,
    ctx: Ctx,
    step: *mut c_void,
    inputs: *const Value,
    count: usize,
) -> Status {
    // SAFETY: the host lends its table and context for this call.
    let Some(host) = (unsafe { host(table, ctx) }) else {
        return Status::FAILED;
    };
    guarded(&host, || {
        if step.is_null() || (inputs.is_null() && count > 0) {
            return failed(
                &host,
                Failure::internal("the call to `run` isn't ABI 1's: no step, or no inputs"),
            );
        }
        // SAFETY: the handle is one `prepare` made and the host hasn't released, and the host
        // runs a step from one thread at a time, so nothing else holds it.
        let step = unsafe { &mut *step.cast::<Kept>() };
        let lent: &[Value] = if count == 0 {
            &[]
        } else {
            // SAFETY: the host lends `count` inputs at `inputs` for the call, checked non-null.
            unsafe { std::slice::from_raw_parts(inputs, count) }
        };
        // Each input copied, and given back as its loan drops, before the step runs.
        let mut taken = Vec::with_capacity(lent.len());
        let mut refused = None;
        for (i, value) in lent.iter().enumerate() {
            let _loan = Loan {
                host: &host,
                value: *value,
            };
            // SAFETY: the host lends each input, its bytes and its text, for the call,
            // unchanged.
            match unsafe { values::read(value) } {
                Ok(read) => taken.push(read),
                Err(why) => {
                    refused.get_or_insert_with(|| Failure::internal(format!("input {i}: {why}")));
                }
            }
        }
        if let Some(failure) = refused {
            return failed(&host, failure);
        }
        let inputs: Vec<&tetera_node_api::Value> = taken.iter().map(|read| &read.value).collect();
        let ran = step.run(&Context::cpu(), &inputs);
        drop(inputs);
        let status = match ran {
            Ok(outputs) => give(&host, outputs),
            Err(e) => failed(&host, Failure::of(&e)),
        };
        // The outputs are gone: an input still shared is the step's.
        let kept = (taken.into_iter().enumerate()).find_map(|(i, read)| read.kept().then_some(i));
        match kept {
            Some(i) => failed(
                &host,
                Failure::internal(format!(
                    "it kept input {i} past its call: a step keeps a copy of what it is lent, \
                     never the value"
                )),
            ),
            None => status,
        }
    })
}

/// Gives `outputs` to the host, in order, each written into the buffer the host made for it
/// and given back: FAILED at the first it refuses, as it knows why.
#[allow(unsafe_code)]
fn give(host: &Host<'_>, outputs: Vec<tetera_node_api::Value>) -> Status {
    let mut texts = Vec::with_capacity(outputs.len());
    for (i, output) in outputs.iter().enumerate() {
        let spec = match values::ask(output, &mut texts) {
            Ok(spec) => spec,
            Err(why) => return failed(host, Failure::internal(format!("output {i}: {why}"))),
        };
        let Some(made) = host.output(i, &spec) else {
            return Status::FAILED;
        };
        let loan = Loan { host, value: made };
        // SAFETY: the host made the buffer for this call, writable, and gives each output
        // once, so it is the glue's alone until it is given back.
        if let Err(why) = unsafe { values::fill(&loan.value, &spec, output) } {
            return failed(host, Failure::internal(format!("output {i}: {why}")));
        }
    }
    Status::OK
}

#[allow(unsafe_code)]
unsafe extern "C" fn release(table: *const HostTable, ctx: Ctx, step: *mut c_void) {
    if step.is_null() {
        return;
    }
    // SAFETY: the handle is one `prepare` made, and the host releases each once.
    let kept = unsafe { Box::from_raw(step.cast::<Kept>()) };
    if let Err(panic) = catch_unwind(AssertUnwindSafe(|| drop(kept))) {
        // SAFETY: the host lends its table and context for this call.
        if let Some(host) = unsafe { host(table, ctx) } {
            let said = format!("a step panicked as it dropped: {}", message(panic.as_ref()));
            host.log(abi::level::WARN, &said);
        }
    }
}
