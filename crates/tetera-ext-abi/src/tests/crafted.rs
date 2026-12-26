//! Tables made by hand, as no library made with `export!` would make them: a library that
//! describes itself as this thread's test says, and whose steps, workflow and devices break
//! ABI 1's rules on purpose, for the host to catch.
//!
//! Ported from Tetera's `tetera-ext/src/tests/raw.rs`, its tables of raw functions, and its
//! workflows' (`tetera-ext/src/tests/workflows.rs`, P2.12). Its devices are P2.25's own.

use crate::abi::{self, Ctx, ExtensionTable, Header, HostTable, Kind, Status, Str, Value};
use crate::json::Failure;
use crate::library::{self, Library};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;
use tetera_core::{Error, FrameLayout, FrameMeta, PixelFormat, Result, SystemClock};
use tetera_ext_api::About;
use tetera_ext_api::hal::fake::FakeCamera;
use tetera_ext_api::hal::{Camera, CameraEvent};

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
    /// Asks for output 0, an image of no pixels, which the host can't make.
    Image,
    /// Makes nothing, and answers OK.
    Nothing,
    /// Gives input 0 back, and makes output 0, a 2 × 2 image of `u8`s, writing a byte past
    /// it before it gives it back.
    WritesPast,
    /// Keeps input 0: never gives it back.
    KeepsInput,
    /// Gives input 0 back, and makes output 0, which it keeps.
    KeepsOutput,
    /// Gives input 0 back twice.
    ReleasesTwice,
    /// Gives input 0 back, and then a value the host never lent it.
    ReleasesStranger,
    /// Notes where input 0 was lent, gives it back, and makes output 0, a 2 × 2 image of
    /// 7s, which it gives back.
    Notes,
}

/// What the crafted library's workflow does, on this thread.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Work {
    /// Answers as ABI 1 has it: `check` OK, `migrate` its settings as they were, `start` run
    /// 7, and `work` a result, a summary of "Crafted".
    Keeps,
    /// `check` answers this status.
    Checks(Status),
    /// `check` makes a call of the host's: outside a run.
    ChecksByCalling,
    /// `migrate` answers this JSON.
    Migrates(&'static str),
    /// `migrate` answers OK, and gives nothing.
    MigratesNothing,
    /// `start` fails, saying so.
    StartFails,
    /// `work` answers this status, and gives nothing.
    Answers(Status),
    /// `work` gives this result, and answers OK.
    Gives(&'static str),
    /// `work` gives a result twice, and answers OK.
    GivesTwice,
    /// `work` makes a call with no place for the reply, and answers OK with a result.
    CallsWithNoPlace,
    /// `work` makes each call, of these bytes, noting each reply, and answers OK with a result.
    Calls(Vec<Vec<u8>>),
    /// `work` makes a call of the clock's, giving a value of this kind, of 4 bytes at this
    /// address, and answers OK with a result.
    CallsGiving(Kind, usize),
}

/// A result, as ABI 1 has it.
pub(super) const RESULT: &str = r#"{"summary":"Crafted"}"#;

thread_local! {
    static DESCRIBE: RefCell<Describe> = const { RefCell::new(Describe::Nothing) };
    static WORK: RefCell<Work> = const { RefCell::new(Work::Keeps) };
    /// The replies to the crafted workflow's calls on this thread: their status, their JSON
    /// and the bytes lent with each.
    static REPLIES: RefCell<Vec<Reply>> = const { RefCell::new(Vec::new()) };
    /// The runs the host cancelled on this thread.
    static CANCELLED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    /// How the host started the last run on this thread, as ABI 1's JSON.
    static STARTED: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The calls to `migrate` on this thread.
    static MIGRATIONS: Cell<usize> = const { Cell::new(0) };
    /// Where a step that notes it was lent its input 0, on this thread.
    static LENT: Cell<usize> = const { Cell::new(0) };
    /// The crafted steps released on this thread, as each is released on the thread that
    /// drops it.
    static RELEASED: Cell<usize> = const { Cell::new(0) };
}

/// Sets how the crafted library describes itself on this thread.
pub(super) fn describing(how: Describe) {
    DESCRIBE.set(how);
}

/// Sets what the crafted library's workflow does on this thread.
pub(super) fn working(how: Work) {
    WORK.set(how);
}

/// A reply to one of the crafted workflow's calls: its status, its JSON, and the bytes lent
/// with it.
pub(super) type Reply = (Status, String, Option<Vec<u8>>);

/// The replies to the crafted workflow's calls on this thread so far, taken.
pub(super) fn replies() -> Vec<Reply> {
    REPLIES.take()
}

/// The calls to the crafted library's `migrate` on this thread so far.
pub(super) fn migrations() -> usize {
    MIGRATIONS.get()
}

/// How the host started the last run on this thread, as ABI 1's JSON.
pub(super) fn started() -> Option<serde_json::Value> {
    STARTED.with_borrow(|started| {
        started
            .as_deref()
            .map(|json| serde_json::from_str(json).unwrap())
    })
}

/// The runs the host cancelled on this thread so far.
pub(super) fn cancelled() -> Vec<u64> {
    CANCELLED.with_borrow(Clone::clone)
}

/// The crafted steps released on this thread so far.
pub(super) fn released() -> usize {
    RELEASED.get()
}

/// Where the last step that notes it was lent its input 0 on this thread.
pub(super) fn lent() -> usize {
    LENT.get()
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

/// A node's descriptor, 1.0.0, of any image in and the same out, as JSON.
pub(super) fn image_node(id: &str) -> serde_json::Value {
    let input =
        serde_json::json!({ "name": "image", "type": { "kind": "image" }, "summary": "An image." });
    let output = serde_json::json!({
        "name": "image", "type": { "kind": "image" }, "follows": "image", "summary": "An image."
    });
    serde_json::json!({
        "id": id,
        "version": "1.0.0",
        "summary": "A crafted node.",
        "inputs": [input],
        "outputs": [output],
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
            "crafted.writes_past" => *step = made(Run::WritesPast),
            "crafted.keeps_input" => *step = made(Run::KeepsInput),
            "crafted.keeps_output" => *step = made(Run::KeepsOutput),
            "crafted.releases_twice" => *step = made(Run::ReleasesTwice),
            "crafted.releases_stranger" => *step = made(Run::ReleasesStranger),
            "crafted.notes" => *step = made(Run::Notes),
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

/// A 2 × 2 image of `u8`s, as a crafted step asks for it.
const SMALL: Value = Value {
    kind: Kind::IMAGE_U8,
    channels: 1,
    width: 2,
    height: 2,
    ..Value::NONE
};

#[allow(unsafe_code)]
unsafe extern "C" fn run(
    h: *const HostTable,
    ctx: Ctx,
    step: *mut c_void,
    inputs: *const Value,
    count: usize,
) -> Status {
    let h = host(h);
    let scalar = Value {
        kind: Kind::SCALAR,
        scalar: 1.0,
        ..Value::NONE
    };
    let mut out = Value::NONE;
    // SAFETY: the step is one `prepare` made; the context, the inputs, and the specs and the
    // value to fill lent, are the call's. A step that writes does so within the buffer the
    // host made, or, past it, within the guard the host allocated after it.
    unsafe {
        let first = (count > 0).then(|| &*inputs);
        let give_back = |value: Option<&Value>| match value {
            Some(value) => (h.release)(ctx, value),
            None => Status::FAILED,
        };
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
                let none = Value {
                    width: 0,
                    height: 0,
                    ..SMALL
                };
                (h.output)(ctx, 0, &none, &raw mut out)
            }
            Run::Nothing => Status::OK,
            Run::WritesPast => {
                give_back(first);
                if (h.output)(ctx, 0, &SMALL, &raw mut out) != Status::OK {
                    return Status::FAILED;
                }
                out.data.add(out.len).write(0);
                (h.release)(ctx, &out)
            }
            Run::KeepsInput => Status::OK,
            Run::KeepsOutput => {
                give_back(first);
                (h.output)(ctx, 0, &SMALL, &raw mut out)
            }
            Run::ReleasesTwice => {
                give_back(first);
                give_back(first);
                Status::OK
            }
            Run::ReleasesStranger => {
                give_back(first);
                let stranger = [0_u8; 4];
                let not_lent = Value {
                    data: stranger.as_ptr().cast_mut(),
                    len: 4,
                    ..SMALL
                };
                (h.release)(ctx, &not_lent);
                Status::OK
            }
            Run::Notes => {
                LENT.set(first.map_or(0, |value| value.data as usize));
                give_back(first);
                if (h.output)(ctx, 0, &SMALL, &raw mut out) != Status::OK {
                    return Status::FAILED;
                }
                std::slice::from_raw_parts_mut(out.data, out.len).fill(7);
                (h.release)(ctx, &out)
            }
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

/// Makes the call `request`, giving `given`: its reply's status, JSON and bytes, noted.
///
/// # Safety
///
/// `h` and `ctx` must be the host's, lent for a call of the crafted library's.
#[allow(unsafe_code)]
unsafe fn call(h: &HostTable, ctx: Ctx, request: &[u8], given: Option<&Value>) {
    let (mut reply, mut lent) = (Str::EMPTY, Value::NONE);
    let request = Str {
        ptr: request.as_ptr(),
        len: request.len(),
    };
    let given = given.map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: as the caller promises; the request, what it gives and the places outlive it.
    let status = unsafe { (h.call)(ctx, request, given, &raw mut reply, &raw mut lent) };
    // SAFETY: the reply, and what is lent with it, are the host's until its next call.
    let (reply, bytes) = unsafe {
        let reply = reply.as_str().unwrap_or("?").to_owned();
        let bytes = (lent.kind == Kind::BYTES).then(|| {
            if lent.len == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(lent.data.cast_const(), lent.len).to_vec()
            }
        });
        (reply, bytes)
    };
    REPLIES.with_borrow_mut(|replies| replies.push((status, reply, bytes)));
}

#[allow(unsafe_code)]
unsafe extern "C" fn check(h: *const HostTable, ctx: Ctx, _: Str, _: Str) -> Status {
    match WORK.with_borrow(Work::clone) {
        Work::Checks(status) => status,
        Work::ChecksByCalling => {
            // SAFETY: the host lends its table and context for the call.
            unsafe { call(host(h), ctx, br#"{"call":"clock.now"}"#, None) };
            Status::OK
        }
        _ => Status::OK,
    }
}

#[allow(unsafe_code)]
unsafe extern "C" fn migrate(h: *const HostTable, ctx: Ctx, _: Str, stored: Str) -> Status {
    MIGRATIONS.set(MIGRATIONS.get() + 1);
    let h = host(h);
    // SAFETY: the host lends its context and the text for the call.
    unsafe {
        match WORK.with_borrow(Work::clone) {
            Work::Migrates(json) => (h.answer)(ctx, Str::of(json)),
            Work::MigratesNothing => Status::OK,
            _ => {
                let stored: serde_json::Value =
                    serde_json::from_str(stored.as_str().unwrap_or("?")).unwrap();
                (h.answer)(ctx, Str::of(&stored["values"].to_string()))
            }
        }
    }
}

#[allow(unsafe_code)]
unsafe extern "C" fn start(h: *const HostTable, ctx: Ctx, run: *mut u64) -> Status {
    if WORK.with_borrow(Work::clone) == Work::StartFails {
        let why = Failure::of(&tetera_core::Error::busy(
            "the crafted workflow won't start",
        ));
        // SAFETY: the host lends its context and the text for the call.
        unsafe { (host(h).fail)(ctx, Str::of(&why.to_json())) };
        return Status::FAILED;
    }
    // SAFETY: the host lends the run's place for the call.
    unsafe { run.write(7) };
    Status::OK
}

#[allow(unsafe_code)]
unsafe extern "C" fn work(h: *const HostTable, ctx: Ctx, _: u64, request: Str) -> Status {
    let h = host(h);
    // SAFETY: the host lends the text for the call.
    let request = unsafe { request.as_str() }.map(str::to_owned);
    STARTED.set(request);
    // SAFETY: the host lends its table, its context and each text for the call.
    unsafe {
        match WORK.with_borrow(Work::clone) {
            Work::Answers(status) => status,
            Work::Gives(json) => (h.answer)(ctx, Str::of(json)),
            Work::GivesTwice => {
                (h.answer)(ctx, Str::of(RESULT));
                (h.answer)(ctx, Str::of(RESULT))
            }
            Work::CallsWithNoPlace => {
                let request = Str::of(r#"{"call":"clock.now"}"#);
                let mut lent = Value::NONE;
                let ptr = std::ptr::null_mut();
                let status = (h.call)(ctx, request, std::ptr::null(), ptr, &raw mut lent);
                REPLIES.with_borrow_mut(|replies| replies.push((status, String::new(), None)));
                (h.answer)(ctx, Str::of(RESULT))
            }
            Work::Calls(requests) => {
                for request in requests {
                    call(h, ctx, &request, None);
                }
                (h.answer)(ctx, Str::of(RESULT))
            }
            Work::CallsGiving(kind, data) => {
                let given = Value {
                    kind,
                    data: data as *mut u8,
                    len: 4,
                    ..Value::NONE
                };
                call(h, ctx, br#"{"call":"clock.now"}"#, Some(&given));
                (h.answer)(ctx, Str::of(RESULT))
            }
            _ => (h.answer)(ctx, Str::of(RESULT)),
        }
    }
}

extern "C" fn cancel(run: u64) -> Status {
    CANCELLED.with_borrow_mut(|cancelled| cancelled.push(run));
    Status::OK
}

/// What a crafted device does, by the kind it is made of: each a camera that breaks one of
/// ABI 1's rules for devices, or keeps them in a way to test, its calls answered from any
/// thread. Each answers its capabilities as the HAL's fake camera does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dev {
    /// Its snap is lent a buffer, and keeps it: never gives it back.
    KeepsBuffer,
    /// Its snap delivers its buffer twice.
    DeliversTwice,
    /// Its snap delivers a buffer the host didn't lend it.
    DeliversStranger,
    /// Its snap asks for a frame laid out as no frame is.
    BadLayout,
    /// Its stream is lent a buffer, and lets go of its sink keeping it.
    StreamKeeps,
    /// Its snap waits for its abort, and ends cancelled, as ABI 1 has it.
    WaitsForAbort,
    /// Its snap ends only when the test lets it, whatever its timeout or its abort.
    Hangs,
    /// Its `config` answers a status ABI 1 hasn't.
    Status,
    /// Its `config` answers what isn't JSON.
    NotJson,
    /// Its `config` answers JSON that isn't a configuration.
    NotConfig,
    /// Its `configure` gives an event that isn't JSON, then `Started`, and answers.
    Events,
    /// Its `config` reads the host's clock, on the calling thread, and answers the fake's
    /// default configuration.
    Stamps,
    /// Its stream runs until its `stop`, which lets go of its sink: not as it is closed, as
    /// a device's own drop may not stop it.
    Streams,
}

impl Dev {
    /// Every one.
    pub(super) const ALL: [Dev; 13] = [
        Dev::KeepsBuffer,
        Dev::DeliversTwice,
        Dev::DeliversStranger,
        Dev::BadLayout,
        Dev::StreamKeeps,
        Dev::WaitsForAbort,
        Dev::Hangs,
        Dev::Status,
        Dev::NotJson,
        Dev::NotConfig,
        Dev::Events,
        Dev::Stamps,
        Dev::Streams,
    ];

    /// Its kind.
    pub(super) fn kind(self) -> &'static str {
        match self {
            Dev::KeepsBuffer => "crafted-keeps",
            Dev::DeliversTwice => "crafted-twice",
            Dev::DeliversStranger => "crafted-stranger",
            Dev::BadLayout => "crafted-layout",
            Dev::StreamKeeps => "crafted-stream-keeps",
            Dev::WaitsForAbort => "crafted-aborts",
            Dev::Hangs => "crafted-hangs",
            Dev::Status => "crafted-status",
            Dev::NotJson => "crafted-not-json",
            Dev::NotConfig => "crafted-not-config",
            Dev::Events => "crafted-events",
            Dev::Stamps => "crafted-stamps",
            Dev::Streams => "crafted-streams",
        }
    }
}

/// What the crafted devices share across the host's threads: each one made, by its handle
/// less one, with its context's address; the calls aborted, and those under way, each as
/// its device's handle and its number; the streams running, by handle, each as the number
/// of the call that started it; the handles closed, and those closed while they streamed;
/// and whether a hung snap may end.
#[derive(Default)]
struct Devs {
    made: Vec<(Dev, usize)>,
    aborted: HashSet<(u64, u64)>,
    under_way: HashSet<(u64, u64)>,
    streams: HashMap<u64, u64>,
    closed: Vec<u64>,
    closed_streaming: Vec<u64>,
    let_go: bool,
}

/// The crafted devices' state, and its changes.
static DEVS: (Mutex<Option<Devs>>, Condvar) = (Mutex::new(None), Condvar::new());

/// The crafted devices' state, whatever a panic left it as.
fn devs() -> MutexGuard<'static, Option<Devs>> {
    DEVS.0.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What `f` gives of the crafted devices' state, changed and said so.
fn changing<R>(f: impl FnOnce(&mut Devs) -> R) -> R {
    let said = f(devs().get_or_insert_with(Devs::default));
    DEVS.1.notify_all();
    said
}

/// Waits, past `net` a failure, until `done` holds of the crafted devices' state.
fn waiting_until(net: Duration, done: impl Fn(&Devs) -> bool) -> bool {
    let devs = devs();
    let (devs, _) = (DEVS.1)
        .wait_timeout_while(devs, net, |d| !d.as_ref().is_some_and(&done))
        .unwrap_or_else(PoisonError::into_inner);
    devs.as_ref().is_some_and(done)
}

/// Whether call `number` of the crafted device `device` is under way, waited for past `net`.
pub(super) fn under_way(device: u64, number: u64, net: Duration) -> bool {
    waiting_until(net, |d| d.under_way.contains(&(device, number)))
}

/// Whether the crafted device `device` has been closed, waited for past `net`.
pub(super) fn closed(device: u64, net: Duration) -> bool {
    waiting_until(net, |d| d.closed.contains(&device))
}

/// Whether the crafted device `device` was closed while it streamed, its `stop` never called.
pub(super) fn closed_streaming(device: u64) -> bool {
    (devs().as_ref()).is_some_and(|d| d.closed_streaming.contains(&device))
}

/// Lets each hung snap end.
pub(super) fn let_go() {
    changing(|d| d.let_go = true);
}

/// The handle of the last crafted device made of `dev`, if one was.
pub(super) fn handle_of(dev: Dev) -> Option<u64> {
    let devs = devs();
    let made = devs
        .as_ref()?
        .made
        .iter()
        .rposition(|(made, _)| *made == dev)?;
    Some(made as u64 + 1)
}

/// The capabilities of the HAL's fake camera, and its default configuration, as JSON: each
/// crafted device's.
fn capabilities() -> &'static (String, String) {
    static CAPABILITIES: OnceLock<(String, String)> = OnceLock::new();
    CAPABILITIES.get_or_init(|| {
        let caps = FakeCamera::new(std::sync::Arc::new(SystemClock::new()), 30.0).capabilities();
        let config = serde_json::to_string(&caps.default_config()).unwrap();
        (serde_json::to_string(&caps).unwrap(), config)
    })
}

/// A buffer the host lends for call `number`'s frame, a 4 × 4 frame of bytes: what `frame`
/// answered, and the buffer.
///
/// # Safety
///
/// `h` and `dev` must be the host's table and a crafted device's context, lent until its
/// `close` returns.
#[allow(unsafe_code)]
unsafe fn lend(h: &HostTable, dev: Ctx, number: u64, layout: &str) -> (Status, Value) {
    let mut out = Value::NONE;
    // SAFETY: as the caller promises; the layout and the buffer's place outlive the call.
    let status = unsafe { (h.frame)(dev, number, Str::of(layout), &raw mut out) };
    (status, out)
}

/// A 4 × 4 frame of bytes' layout, as JSON.
fn small_layout() -> String {
    let layout = FrameLayout::new(PixelFormat::Mono8, 4, 4).unwrap();
    serde_json::to_string(&layout).unwrap()
}

#[allow(unsafe_code)]
unsafe extern "C" fn create(
    h: *const HostTable,
    ctx: Ctx,
    kind: Str,
    _: Str,
    dev: Ctx,
    device: *mut u64,
) -> Status {
    // SAFETY: the host lends the text for the call.
    let kind = unsafe { kind.as_str() }.unwrap_or_default();
    let Some(made) = Dev::ALL.into_iter().find(|d| d.kind() == kind) else {
        let why = Failure::of(&Error::not_found(format!("no crafted device `{kind}`")));
        // SAFETY: the host lends its table, its context and the text for the call.
        unsafe { (host(h).fail)(ctx, Str::of(&why.to_json())) };
        return Status::FAILED;
    };
    let handle = changing(|d| {
        d.made.push((made, dev as usize));
        d.made.len() as u64
    });
    // SAFETY: the host lends the handle's place for the call.
    unsafe { device.write(handle) };
    Status::OK
}

#[allow(unsafe_code)]
unsafe extern "C" fn call_device(
    h: *const HostTable,
    ctx: Ctx,
    device: u64,
    number: u64,
    request: Str,
) -> Status {
    let h = host(h);
    let Some((made, dev)) = devs()
        .as_ref()
        .and_then(|d| d.made.get(device as usize - 1).copied())
    else {
        return Status::FAILED;
    };
    let dev = dev as Ctx;
    // SAFETY: the host lends the text for the call.
    let request = unsafe { request.as_str() }.unwrap_or_default();
    let request: serde_json::Value = serde_json::from_str(request).unwrap();
    let name = request["call"].as_str().unwrap_or_default().to_owned();
    let meta = serde_json::to_string(&FrameMeta::default()).unwrap();
    // SAFETY: the host lends its table and the call's context for the call, and the device's
    // context until it is closed; each text and value outlives the call it is lent to.
    unsafe {
        let answer = |json: &str| (h.answer)(ctx, Str::of(json));
        match (made, name.as_str()) {
            (_, "camera.capabilities") => answer(&capabilities().0),
            (Dev::KeepsBuffer, "camera.snap") => {
                lend(h, dev, number, &small_layout());
                answer("null")
            }
            (Dev::DeliversTwice, "camera.snap") => {
                let (_, out) = lend(h, dev, number, &small_layout());
                (h.deliver)(dev, number, &raw const out, Str::of(&meta));
                (h.deliver)(dev, number, &raw const out, Str::of(&meta));
                answer("null")
            }
            (Dev::DeliversStranger, "camera.snap") => {
                let mut stranger = [0_u8; 16];
                let not_lent = Value {
                    kind: Kind::BYTES,
                    data: stranger.as_mut_ptr(),
                    len: stranger.len(),
                    ..Value::NONE
                };
                (h.deliver)(dev, number, &raw const not_lent, Str::of(&meta));
                answer("null")
            }
            (Dev::BadLayout, "camera.snap") => {
                lend(h, dev, number, r#"{"format":"mono8","width":4}"#);
                answer("null")
            }
            (Dev::StreamKeeps, "camera.start") => {
                lend(h, dev, number, &small_layout());
                (h.ended)(dev, number);
                answer("null")
            }
            (Dev::WaitsForAbort | Dev::Hangs, "camera.snap") => {
                let call = (device, number);
                changing(|d| d.under_way.insert(call));
                let aborts = made == Dev::WaitsForAbort;
                let forever = Duration::from_secs(3600);
                waiting_until(forever, |d| {
                    (aborts && d.aborted.contains(&call)) || (!aborts && d.let_go)
                });
                if aborts {
                    let why = Failure::of(&Error::cancelled("the crafted snap was aborted"));
                    (h.fail)(ctx, Str::of(&why.to_json()));
                    return Status::FAILED;
                }
                answer("null")
            }
            (Dev::Status, "camera.config") => Status(9),
            (Dev::NotJson, "camera.config") => answer("not JSON"),
            (Dev::NotConfig, "camera.config") => answer(r#""a configuration""#),
            (Dev::Stamps, "camera.config") => {
                let (mut mono, mut utc) = (0, 0);
                (h.stamp)(dev, &raw mut mono, &raw mut utc);
                answer(&capabilities().1)
            }
            (Dev::Streams, "camera.start") => {
                changing(|d| d.streams.insert(device, number));
                answer("null")
            }
            (Dev::Streams, "camera.stop") => {
                if let Some(stream) = changing(|d| d.streams.remove(&device)) {
                    (h.ended)(dev, stream);
                }
                answer("null")
            }
            (Dev::Events, "camera.configure") => {
                (h.event)(dev, Str::of("not JSON"));
                let started = serde_json::to_string(&CameraEvent::Started).unwrap();
                (h.event)(dev, Str::of(&started));
                answer("null")
            }
            _ => answer("null"),
        }
    }
}

extern "C" fn abort(device: u64, number: u64) -> Status {
    changing(|d| d.aborted.insert((device, number)));
    Status::OK
}

#[allow(unsafe_code)]
unsafe extern "C" fn close(_: *const HostTable, _: Ctx, device: u64) {
    changing(|d| {
        if d.streams.remove(&device).is_some() {
            d.closed_streaming.push(device);
        }
        d.closed.push(device);
    });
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
    check,
    migrate,
    start,
    work,
    cancel,
    create,
    call: call_device,
    abort,
    close,
};

/// The crafted library, `about`, as loaded from a path it doesn't have, from `table`.
#[allow(unsafe_code)]
pub(super) fn from(about: About, table: *const ExtensionTable) -> Result<Library> {
    // SAFETY: each test's table is static: null, or a table of some ABI, which begins with its
    // version; in ABI 1, of the size its header says.
    unsafe { library::from_table(about, Path::new(r"C:\crafted\crafted.dll"), table) }
}
