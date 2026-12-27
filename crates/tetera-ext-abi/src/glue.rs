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
//! - **A workflow** (P2.12): `check` and `migrate` its settings, as its own `Settings` and
//!   check do; `start` a run, for the handle `cancel` finds it by from any thread, and `work`
//!   it, on what [`crate::remote`] lends it, each a proxy whose calls go to the host.
//! - **A device** (P2.25, ADR-0037): `check` and `migrate` its provider's settings, as the
//!   owner `device.<kind>`, which no workflow's ID is, as it has a dot; `create` it, `call`
//!   it, `abort` a call of it from any thread, and `close` it, as the crate's `kept` keeps it.
//! - **Logging** ([`log`]): the library's code logs through the host of the call its thread
//!   is in, if any: a run's calls and its log records go through one lend of the host, one at
//!   a time.
//!
//! Each use of `export!` has a [`Slot`] of its own, a type whose [`State`] its table's
//! functions find: so a library has one extension, and a test may make several.

use crate::abi::{self, Ctx, ExtensionTable, Header, HostTable, Status, Str, Value};
use crate::json::{Description, Failure};
use crate::{kept, remote, values};
use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use tetera_core::ErrorKind;
use tetera_ext_api::job::CancelToken;
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::{Stored, Values};
use tetera_ext_api::workflow::Workflow;
use tetera_ext_api::{Extension, Registrar};
use tetera_node_api::{Context, Step};

/// What a library keeps: its extension, the registrar it was installed in, or why it
/// wasn't, its workflows' runs, and its devices.
pub struct State {
    extension: OnceLock<Box<dyn Extension>>,
    installed: OnceLock<Result<Registrar, Failure>>,
    runs: Mutex<Runs>,
    devices: Mutex<kept::Table>,
}

/// A library's workflows' runs, from `start` to the end of `work`: each one's cancel, by its
/// handle.
struct Runs {
    next: u64,
    live: BTreeMap<u64, CancelToken>,
}

impl State {
    /// Nothing yet: `const`, for a static.
    pub const fn new() -> Self {
        Self {
            extension: OnceLock::new(),
            installed: OnceLock::new(),
            runs: Mutex::new(Runs {
                next: 1,
                live: BTreeMap::new(),
            }),
            devices: Mutex::new(kept::Table::new()),
        }
    }

    /// Its runs, whatever a panic left them as: each is a handle and a cancel.
    fn runs(&self) -> MutexGuard<'_, Runs> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Its devices, whatever a panic left them as: each kept by its handle.
    pub(crate) fn devices(&self) -> MutexGuard<'_, kept::Table> {
        self.devices.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The registrar the extension was installed in, for `what`, a thing called on: refused
    /// if the extension hasn't described itself yet, or its install failed.
    pub(crate) fn registrar(&self, what: &str) -> Result<&Registrar, Failure> {
        match self.installed.get() {
            Some(Ok(registrar)) => Ok(registrar),
            _ => Err(Failure::internal(format!(
                "{what} was called on before the extension described itself"
            ))),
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
        check: check::<S>,
        migrate: migrate::<S>,
        start: start::<S>,
        work: work::<S>,
        cancel: cancel::<S>,
        create: kept::create::<S>,
        call: kept::call::<S>,
        abort: kept::abort::<S>,
        close: kept::close::<S>,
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
pub(crate) struct Host<'a> {
    table: &'a HostTable,
    ctx: Ctx,
}

impl Host<'_> {
    /// The host's table, lent for the call: for a device, until its `close` returns.
    pub(crate) fn table(&self) -> *const HostTable {
        std::ptr::from_ref(self.table)
    }

    /// Gives the call's answer, as JSON.
    #[allow(unsafe_code)]
    pub(crate) fn answer(&self, json: &str) -> Status {
        // SAFETY: as for `describe`.
        unsafe { (self.table.answer)(self.ctx, Str::of(json)) }
    }

    /// The host lent for the call, to lend on to a run's threads through a [`Lend`].
    pub(crate) fn lend(&self) -> Arc<Lend> {
        Arc::new(Lend(Mutex::new(Some(Lent {
            table: std::ptr::from_ref(self.table),
            ctx: self.ctx,
        }))))
    }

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
    pub(crate) fn log(&self, level: u32, message: &str) {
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
pub(crate) unsafe fn host<'a>(table: *const HostTable, ctx: Ctx) -> Option<Host<'a>> {
    if table.is_null() {
        return None;
    }
    // SAFETY: a host's table begins with its version, and its size after it in ABI 1, as the
    // caller promises; checked non-null.
    let (version, size) = unsafe { abi::read_header(table.cast()) };
    if version != abi::ABI || size? < HostTable::FROZEN {
        return None;
    }
    // SAFETY: an ABI 1 table at least as long as it was at the freeze, which is this crate's
    // (`abi`'s assertions), the host's for the call.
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

/// The host's table and context, as a call lends them.
#[derive(Clone, Copy)]
struct Lent {
    table: *const HostTable,
    ctx: Ctx,
}

/// The host a call lends, lent on, until the call ends: to a run's threads, through its
/// proxies, and to the library's log, on the call's thread. Its calls of the host go one at a
/// time, as ABI 1 asks.
pub(crate) struct Lend(Mutex<Option<Lent>>);

// SAFETY: the host's table and context are used only while the call that lent them lasts,
// as `Lend::end` takes them away before it returns, and one at a time, under the mutex: as
// ABI 1 lets a run's calls come from any thread of the library's.
#[allow(unsafe_code)]
unsafe impl Send for Lent {}

impl Lend {
    /// What `f` gives of the host's table and context, called with them while the call lasts,
    /// one at a time: none once it has ended.
    #[allow(unsafe_code)]
    pub(crate) fn with<R>(&self, f: impl FnOnce(&HostTable, Ctx) -> R) -> Option<R> {
        let lent = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Lent { table, ctx } = (*lent)?;
        // SAFETY: the table is the host's for the call that lent it, which hasn't ended, as
        // `end` hasn't taken it away; it is held under the mutex while `f` runs.
        Some(f(unsafe { &*table }, ctx))
    }

    /// Ends the lend, as the call that lent the host returns: once the host's functions that
    /// are running return.
    pub(crate) fn end(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

thread_local! {
    /// The host of each call this thread is in, the innermost last: what the library's
    /// code logs through.
    static CURRENT: RefCell<Vec<Arc<Lend>>> = const { RefCell::new(Vec::new()) };
}

/// The host of a call, current on its thread until this drops, and its lend ended then.
pub(crate) struct Current(Arc<Lend>);

impl Current {
    /// `lend`, current on this thread.
    pub(crate) fn of(lend: Arc<Lend>) -> Self {
        CURRENT.with_borrow_mut(|current| current.push(lend.clone()));
        Self(lend)
    }
}

impl Drop for Current {
    fn drop(&mut self) {
        self.0.end();
        CURRENT.with_borrow_mut(|current| {
            current.pop();
        });
    }
}

/// Writes `message` into the server's log at `level`, one of [`abi::level`]'s, through the
/// host of the call this thread is in: whether there was one, to take it. For
/// `tetera_ext_sdk`'s log.
#[allow(unsafe_code)]
pub fn log(level: u32, message: &str) -> bool {
    let Some(lend) = CURRENT.with_borrow(|current| current.last().cloned()) else {
        return false;
    };
    // SAFETY: the host lent its table and context for the call this thread is in, and the
    // text outlives the call to `log`.
    let logged = lend.with(|table, ctx| unsafe { (table.log)(ctx, level, Str::of(message)) });
    logged.is_some()
}

/// Runs `call`, its panic caught and told to the host as the call's failure.
pub(crate) fn guarded(host: &Host<'_>, call: impl FnOnce() -> Status) -> Status {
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
pub(crate) fn failed(host: &Host<'_>, failure: Failure) -> Status {
    host.fail(&failure);
    Status::FAILED
}

#[allow(unsafe_code)]
unsafe extern "C" fn describe<S: Slot>(table: *const HostTable, ctx: Ctx) -> Status {
    // SAFETY: the host lends its table and context for this call.
    let Some(host) = (unsafe { host(table, ctx) }) else {
        return Status::FAILED;
    };
    let _current = Current::of(host.lend());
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
    let _current = Current::of(host.lend());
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
    let _current = Current::of(host.lend());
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
    // SAFETY: the host lends its table and context for this call.
    let host = unsafe { host(table, ctx) };
    let current = host.as_ref().map(|host| Current::of(host.lend()));
    // SAFETY: the handle is one `prepare` made, and the host releases each once.
    let kept = unsafe { Box::from_raw(step.cast::<Kept>()) };
    let dropped = catch_unwind(AssertUnwindSafe(|| drop(kept)));
    drop(current);
    if let (Err(panic), Some(host)) = (dropped, host) {
        let said = format!("a step panicked as it dropped: {}", message(panic.as_ref()));
        host.log(abi::level::WARN, &said);
    }
}

/// The workflow `id`, from the registrar the extension was installed in.
fn workflow(state: &State, id: &str) -> Result<Arc<dyn Workflow>, Failure> {
    let Some(Ok(registrar)) = state.installed.get() else {
        return Err(Failure::internal(
            "a workflow was called on before the extension described itself",
        ));
    };
    let registered = registrar.workflows().get(id).ok_or_else(|| Failure {
        kind: ErrorKind::NotFound,
        ..Failure::internal(format!("it has no workflow `{id}`"))
    })?;
    Ok(registered.item.clone())
}

#[allow(unsafe_code)]
unsafe extern "C" fn check<S: Slot>(
    table: *const HostTable,
    ctx: Ctx,
    workflow: Str,
    values: Str,
) -> Status {
    // SAFETY: the host lends its table, its context and both texts for this call.
    let (host, texts) = unsafe { (host(table, ctx), [workflow.as_str(), values.as_str()]) };
    let Some(host) = host else {
        return Status::FAILED;
    };
    let _current = Current::of(host.lend());
    guarded(&host, || {
        let [Some(id), Some(values)] = texts else {
            return failed(&host, Failure::internal(not_abi_1("check")));
        };
        match checked(S::state(), id, values) {
            Ok(()) => Status::OK,
            Err(failure) => failed(&host, failure),
        }
    })
}

/// Why a call to `function` isn't ABI 1's: a text that isn't UTF-8.
pub(crate) fn not_abi_1(function: &str) -> String {
    format!("the call to `{function}` isn't ABI 1's: a text that isn't UTF-8")
}

/// Whether `values`, as JSON, pass the check of the settings of `id`, a workflow, and its
/// own; or of `device.<kind>`, the settings of the provider of `kind`.
fn checked(state: &State, id: &str, values: &str) -> Result<(), Failure> {
    let values: Values = serde_json::from_str(values)
        .map_err(|e| Failure::invalid(format!("its settings aren't a JSON object: {e}")))?;
    if let Some(kind) = id.strip_prefix(DEVICE) {
        let provider = kept::provider(state, kind)?;
        return (provider.settings().check(&values)).map_err(|e| Failure::of(&e));
    }
    let workflow = workflow(state, id)?;
    let settings = workflow.settings();
    let checked = settings
        .check(&values)
        .and_then(|()| workflow.check(&values));
    checked.map_err(|e| Failure::of(&e))
}

/// What begins the owner of a device provider's settings, `device.<kind>`: no workflow's ID
/// has a dot.
const DEVICE: &str = "device.";

#[allow(unsafe_code)]
unsafe extern "C" fn migrate<S: Slot>(
    table: *const HostTable,
    ctx: Ctx,
    workflow: Str,
    stored: Str,
) -> Status {
    // SAFETY: the host lends its table, its context and both texts for this call.
    let (host, texts) = unsafe { (host(table, ctx), [workflow.as_str(), stored.as_str()]) };
    let Some(host) = host else {
        return Status::FAILED;
    };
    let _current = Current::of(host.lend());
    guarded(&host, || {
        let [Some(id), Some(stored)] = texts else {
            return failed(&host, Failure::internal(not_abi_1("migrate")));
        };
        match migrated(S::state(), id, stored) {
            Ok(json) => host.answer(&json),
            Err(failure) => failed(&host, failure),
        }
    })
}

/// The values of `stored`, settings of `id`, a workflow or `device.<kind>`, as a store keeps
/// them, as JSON, migrated to their version by their own migrations.
fn migrated(state: &State, id: &str, stored: &str) -> Result<String, Failure> {
    let stored: Stored = serde_json::from_str(stored)
        .map_err(|e| Failure::internal(format!("the settings to migrate aren't ABI 1's: {e}")))?;
    let upgraded = match id.strip_prefix(DEVICE) {
        Some(kind) => kept::provider(state, kind)?.settings().upgrade(stored),
        None => workflow(state, id)?.settings().upgrade(stored),
    };
    let upgraded = upgraded.map_err(|e| Failure::of(&e))?;
    serde_json::to_string(&upgraded.values)
        .map_err(|e| Failure::internal(format!("its settings migrated won't serialise: {e}")))
}

#[allow(unsafe_code)]
unsafe extern "C" fn start<S: Slot>(table: *const HostTable, ctx: Ctx, run: *mut u64) -> Status {
    // SAFETY: the host lends its table and context for this call.
    let Some(host) = (unsafe { host(table, ctx) }) else {
        return Status::FAILED;
    };
    guarded(&host, || {
        if run.is_null() {
            return failed(
                &host,
                Failure::internal("the call to `start` isn't ABI 1's: no place for the run"),
            );
        }
        let handle = {
            let mut runs = S::state().runs();
            let handle = runs.next;
            runs.next += 1;
            runs.live.insert(handle, CancelToken::new());
            handle
        };
        // SAFETY: the host lends the run's place for this call, checked non-null.
        unsafe { run.write(handle) };
        Status::OK
    })
}

/// A run of a library's, let go of as this drops: on every way out of its `work`.
struct Ended<'a> {
    state: &'a State,
    run: u64,
}

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        self.state.runs().live.remove(&self.run);
    }
}

#[allow(unsafe_code)]
unsafe extern "C" fn work<S: Slot>(
    table: *const HostTable,
    ctx: Ctx,
    run: u64,
    request: Str,
) -> Status {
    // SAFETY: the host lends its table, its context and the request for this call.
    let (host, request) = unsafe { (host(table, ctx), request.as_str()) };
    let Some(host) = host else {
        return Status::FAILED;
    };
    let state = S::state();
    guarded(&host, || {
        let _ended = Ended { state, run };
        let Some(request) = request else {
            return failed(&host, Failure::internal(not_abi_1("work")));
        };
        let token = state.runs().live.get(&run).cloned();
        let Some(token) = token else {
            return failed(
                &host,
                Failure::internal(format!(
                    "there is no run {run}: `start` didn't begin it, or it has run"
                )),
            );
        };
        // The host's lend ends as the run returns, before the host is told how it went.
        match remote::work(state.installed.get(), &host, token, request) {
            Ok(json) => host.answer(&json),
            Err(failure) if failure.kind == ErrorKind::Cancelled => {
                host.fail(&failure);
                Status::CANCELLED
            }
            Err(failure) => failed(&host, failure),
        }
    })
}

/// Cancels the run `run` of the extension in slot `S`, if it is one: from any thread, and
/// at any time, as its job is cancelled. It waits for nothing of the run's: its cancel is
/// given on a thread of its own, as what the run does as it is cancelled may call the host,
/// which may be answering one of its calls, waiting for this cancel.
extern "C" fn cancel<S: Slot>(run: u64) -> Status {
    let cancelled = catch_unwind(|| {
        let token = S::state().runs().live.get(&run).cloned();
        if let Some(token) = token {
            let cancel = token.as_cancel().clone();
            let thread = std::thread::Builder::new().name("tetera-ext-cancel".into());
            // With no thread to be had, the run is told with the reply to its next call.
            let _ = thread.spawn(move || cancel.cancel());
        }
    });
    match cancelled {
        Ok(()) => Status::OK,
        Err(_) => Status::PANICKED,
    }
}
