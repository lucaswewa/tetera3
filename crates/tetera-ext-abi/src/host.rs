//! The host's side of ABI 1 (ADR-0029): the table Tetera lends a library for each call, with
//! the call's context, a [`Call`] that keeps what the library told it.
//!
//! - **`output`** makes each output the library asks for: a scalar or a table, taken at
//!   once; or a frame's, an image's or a JPEG image's buffer, the host's, at the sizes asked,
//!   its samples zero and a guard after them, for the library to fill.
//! - **`release`** takes back each input the host lent and each output it made with a
//!   buffer, once each: what the library hasn't given back when its call returns, it kept
//!   past its call ([`Call::kept`]).
//! - **`answer`** takes the answer of a call that gives one: a workflow's settings migrated,
//!   or its run's result (P2.12).
//! - **`call`** answers a workflow's call during its run, through what answers them, a
//!   [`Calls`]: the reply, and the bytes lent with it, are kept in the [`Call`] until the
//!   library's next call (P2.12).
//! - **A device's functions,** `stamp`, `begin`, `wait`, `wake`, `event`, `frame`, `deliver`
//!   and `ended`, take the device's own context, not a call's: they are [`crate::side`]'s
//!   (P2.25, ADR-0037).
//!
//! Each function catches its own panics, so that none unwinds into the library's code: a
//! panic is the call's failure, and the server goes on.

use crate::abi::{self, Ctx, Header, HostTable, Kind, Status, Str, Value};
use crate::calls::Reply;
use crate::glue::message;
use crate::json::Failure;
use crate::side;
use crate::values::{self, Output};
use std::ffi::c_void;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use tetera_ext_api::core::Frame;

/// The most outputs a step's run makes.
pub const MAX_OUTPUTS: usize = 64;

/// The largest output the host makes, in bytes: 4 GiB.
pub const MAX_OUTPUT: usize = 4 << 30;

/// What a call lends a library: an input, or an output made, by its index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Loaned {
    /// Input `i`, lent.
    Input(usize),
    /// Output `i`, made.
    Output(usize),
}

impl fmt::Display for Loaned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(i) => write!(f, "input {i}"),
            Self::Output(i) => write!(f, "output {i}"),
        }
    }
}

/// A buffer lent to the library for a call, which it gives back once, by its address.
#[derive(Debug)]
struct Loan {
    what: Loaned,
    data: usize,
    released: bool,
}

/// Bytes the host lends with a reply to a workflow's call, kept until the library's next
/// call.
#[derive(Default)]
pub(crate) enum Bytes {
    /// None.
    #[default]
    None,
    /// A frame's samples, where the frame keeps them.
    Frame(Frame),
    /// Bytes of their own.
    Owned(Vec<u8>),
}

impl Bytes {
    /// The bytes, if there are any.
    pub fn as_slice(&self) -> Option<&[u8]> {
        match self {
            Self::None => None,
            Self::Frame(frame) => Some(frame.data()),
            Self::Owned(bytes) => Some(bytes),
        }
    }

    /// As ABI 1 lends them: of kind [`Kind::BYTES`], or [`Value::NONE`].
    fn lent(&self) -> Value {
        match self.as_slice() {
            None => Value::NONE,
            Some(bytes) => Value {
                kind: Kind::BYTES,
                data: bytes.as_ptr().cast_mut(),
                len: bytes.len(),
                ..Value::NONE
            },
        }
    }
}

impl fmt::Debug for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.as_slice() {
            None => f.write_str("None"),
            Some(bytes) => write!(f, "{} bytes", bytes.len()),
        }
    }
}

/// What answers a workflow's calls while its run lasts: the host's run, or a test's.
pub(crate) trait Calls {
    /// The reply to `request`, given the bytes `given`: its status, OK or FAILED; the reply,
    /// as JSON; and the bytes it lends.
    fn call(&mut self, request: &str, given: Option<&[u8]>) -> (Status, Reply, Bytes);
}

/// What a [`Call`] points at while a run lasts: a thin pointer to it, for its context. It is
/// `Send`, as the run's calls may come from any of its threads, one at a time.
pub(crate) struct Dispatch<'a>(pub &'a mut (dyn Calls + Send));

/// What one call to a library told the host: its context, lent to the host's functions.
#[derive(Debug, Default)]
pub(crate) struct Call {
    /// The extension's ID, for its log records.
    pub id: String,
    /// Its description, given during `describe`.
    pub described: Option<String>,
    /// Why the call failed, as the library and the host's functions said.
    pub failures: Vec<Failure>,
    /// Whether a step is running: outputs are made only then.
    pub running: bool,
    /// The outputs made, by index.
    pub outputs: Vec<Option<Output>>,
    /// The buffers lent, in the order lent.
    loans: Vec<Loan>,
    /// What answers a workflow's calls, while its run lasts: a [`Dispatch`], which outlives
    /// the call to `work`.
    pub calls: Option<*mut c_void>,
    /// The call's answer, given through `answer`.
    pub answered: Option<String>,
    /// The reply to the last of a workflow's calls, as JSON, and the bytes lent with it,
    /// kept until the next.
    reply: String,
    lent: Bytes,
    /// What the library logged, at its level.
    #[cfg(test)]
    pub logged: Vec<(u32, String)>,
}

impl Call {
    /// A call to the library of extension `id`.
    pub fn to(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            ..Self::default()
        }
    }

    /// The context to lend with the host's table.
    pub fn ctx(&mut self) -> Ctx {
        std::ptr::from_mut(self).cast()
    }

    /// Why it failed, as one failure: what it was told, or that it was told nothing.
    pub fn why(&self) -> Failure {
        Failure::joined(&self.failures)
            .unwrap_or_else(|| Failure::internal("it said nothing of why"))
    }

    /// Lends `value` as `what`, to be given back once, if it has a buffer.
    pub fn lend(&mut self, what: Loaned, value: &Value) {
        if !value.data.is_null() {
            self.loans.push(Loan {
                what,
                data: value.data as usize,
                released: false,
            });
        }
    }

    /// Takes back the buffer at `data`, lent once: the first lent there not given back yet,
    /// as two inputs may be one buffer.
    fn release(&mut self, data: *mut u8) -> Result<(), String> {
        let at = data as usize;
        let mut lent = (self.loans.iter_mut()).filter(|loan| !data.is_null() && loan.data == at);
        let Some(first) = lent.next() else {
            return Err("it released a value the host didn't lend it".into());
        };
        let mut last = first.what;
        for loan in std::iter::once(first).chain(lent) {
            if !loan.released {
                loan.released = true;
                return Ok(());
            }
            last = loan.what;
        }
        Err(format!("it released {last} twice"))
    }

    /// What the library didn't give back, in the order lent: each kept past its call, once
    /// the call has returned.
    pub fn kept(&self) -> Vec<Loaned> {
        let kept = self.loans.iter().filter(|loan| !loan.released);
        kept.map(|loan| loan.what).collect()
    }
}

#[cfg(test)]
thread_local! {
    /// The host's function to panic in, on this thread: for the tests of its guard.
    pub(crate) static PANIC_IN: std::cell::Cell<Option<&'static str>> =
        const { std::cell::Cell::new(None) };
    /// The address of each output's buffer the host made on this thread, in order: for the
    /// tests that find an output is the host's.
    pub(crate) static MADE: std::cell::RefCell<Vec<usize>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The host's table, ABI 1's.
pub(crate) static HOST: HostTable = HostTable {
    header: Header {
        abi: abi::ABI,
        size: HostTable::SIZE,
    },
    describe,
    output,
    fail,
    log,
    release,
    answer,
    call,
    stamp: side::stamp,
    begin: side::begin,
    wait: side::wait,
    wake: side::wake,
    event: side::event,
    frame: side::frame,
    deliver: side::deliver,
    ended: side::ended,
};

/// Runs `body` on the call `ctx` is, as the host's function `function`, its panic caught and
/// kept as one of the call's failures.
#[allow(unsafe_code)]
fn guarded(ctx: Ctx, function: &'static str, body: impl FnOnce(&mut Call) -> Status) -> Status {
    // SAFETY: the host lends `ctx` as a `Call` it keeps alive for the length of the call, and
    // the library calls the host's functions one at a time: on the thread the host called it
    // on, or a run's `call` on any of its threads while the host waits in `work`, which
    // touches the call only once `work` returns. So nothing else holds the call.
    let Some(call) = (unsafe { ctx.cast::<Call>().as_mut() }) else {
        return Status::FAILED;
    };
    let ran = catch_unwind(AssertUnwindSafe(|| {
        #[cfg(test)]
        if PANIC_IN.get() == Some(function) {
            panic!("a test's panic in the host's `{function}`");
        }
        body(call)
    }));
    ran.unwrap_or_else(|panic| {
        let said = format!(
            "the host's `{function}` panicked: {}",
            message(panic.as_ref())
        );
        call.failures.push(Failure::internal(said));
        Status::FAILED
    })
}

#[allow(unsafe_code)]
unsafe extern "C" fn describe(ctx: Ctx, json: Str) -> Status {
    guarded(ctx, "describe", |call| {
        // SAFETY: the library lends the text for the call.
        let Some(json) = (unsafe { json.as_str() }) else {
            call.failures
                .push(Failure::internal("its description isn't UTF-8"));
            return Status::FAILED;
        };
        if call.described.is_some() {
            call.failures
                .push(Failure::internal("it gave its description twice"));
            return Status::FAILED;
        }
        call.described = Some(json.to_owned());
        Status::OK
    })
}

#[allow(unsafe_code)]
unsafe extern "C" fn output(ctx: Ctx, index: usize, spec: *const Value, out: *mut Value) -> Status {
    guarded(ctx, "output", |call| {
        let refuse = |call: &mut Call, why: String| {
            (call.failures).push(Failure::internal(format!("output {index}: {why}")));
            Status::FAILED
        };
        if !call.running {
            return refuse(call, "asked for outside a step's run".into());
        }
        // SAFETY: the library lends the spec, and the value to fill, for the call; null is
        // refused.
        let (Some(spec), false) = (unsafe { spec.as_ref() }, out.is_null()) else {
            return refuse(call, "no spec, or no value to fill".into());
        };
        if index >= MAX_OUTPUTS {
            return refuse(call, format!("a run makes at most {MAX_OUTPUTS} outputs"));
        }
        if call.outputs.get(index).is_some_and(Option::is_some) {
            return refuse(call, "made twice".into());
        }
        // SAFETY: the library lends a table's text for the call.
        let made = match unsafe { values::output(spec) } {
            Ok(made) => made,
            Err(why) => return refuse(call, why),
        };
        let given = match &made {
            // A scalar or a table is the host's once taken: nothing is left to fill. Its text
            // is the library's, and gone with the call.
            Output::Taken(_) => Value {
                text: Str::EMPTY,
                ..*spec
            },
            // A buffer, the host's, lent to be filled and given back.
            Output::Made(made) => {
                let lent = made.lent();
                call.lend(Loaned::Output(index), &lent);
                #[cfg(test)]
                MADE.with_borrow_mut(|made| made.push(lent.data as usize));
                lent
            }
        };
        // SAFETY: checked non-null above; the library lends it for the call.
        unsafe { out.write(given) };
        if call.outputs.len() <= index {
            call.outputs.resize_with(index + 1, || None);
        }
        call.outputs[index] = Some(made);
        Status::OK
    })
}

#[allow(unsafe_code)]
unsafe extern "C" fn release(ctx: Ctx, value: *const Value) -> Status {
    guarded(ctx, "release", |call| {
        // SAFETY: the library lends the value for the call; a null one gives back nothing.
        let data = unsafe { value.as_ref() }.map_or(std::ptr::null_mut(), |value| value.data);
        match call.release(data) {
            Ok(()) => Status::OK,
            Err(why) => {
                call.failures.push(Failure::internal(why));
                Status::FAILED
            }
        }
    })
}

#[allow(unsafe_code)]
unsafe extern "C" fn fail(ctx: Ctx, why: Str) {
    guarded(ctx, "fail", |call| {
        // SAFETY: the library lends the text for the call.
        let failure = match unsafe { why.as_str() } {
            Some(text) => Failure::read(text),
            None => Failure::internal("a reason that isn't UTF-8"),
        };
        call.failures.push(failure);
        Status::OK
    });
}

#[allow(unsafe_code)]
unsafe extern "C" fn log(ctx: Ctx, level: u32, message: Str) {
    guarded(ctx, "log", |call| {
        // SAFETY: the library lends the text for the call.
        let message = unsafe { message.as_str() }.unwrap_or("a message that isn't UTF-8");
        let id = call.id.as_str();
        match level {
            abi::level::ERROR => tracing::error!(extension = id, "{message}"),
            abi::level::WARN => tracing::warn!(extension = id, "{message}"),
            abi::level::INFO => tracing::info!(extension = id, "{message}"),
            _ => tracing::debug!(extension = id, "{message}"),
        }
        #[cfg(test)]
        call.logged.push((level, message.to_owned()));
        Status::OK
    });
}

#[allow(unsafe_code)]
unsafe extern "C" fn answer(ctx: Ctx, json: Str) -> Status {
    guarded(ctx, "answer", |call| {
        // SAFETY: the library lends the text for the call.
        let Some(json) = (unsafe { json.as_str() }) else {
            call.failures
                .push(Failure::internal("its answer isn't UTF-8"));
            return Status::FAILED;
        };
        if call.answered.is_some() {
            call.failures.push(Failure::internal("it answered twice"));
            return Status::FAILED;
        }
        call.answered = Some(json.to_owned());
        Status::OK
    })
}

#[allow(unsafe_code)]
unsafe extern "C" fn call(
    ctx: Ctx,
    request: Str,
    given: *const Value,
    reply: *mut Str,
    lent: *mut Value,
) -> Status {
    guarded(ctx, "call", |call| {
        if reply.is_null() || lent.is_null() {
            (call.failures).push(Failure::internal("call: no place for its reply"));
            return Status::FAILED;
        }
        // SAFETY: the library lends both places for the call, checked non-null: each holds
        // something it may read, should what follows panic.
        unsafe {
            reply.write(Str::EMPTY);
            lent.write(Value::NONE);
        }
        // SAFETY: the library lends the request, and what it gives, for the call.
        let (status, said, bytes) = unsafe { answered(call, request, given) };
        call.reply = said.to_json();
        call.lent = bytes;
        // SAFETY: as above; what they point at stays in the call until the next.
        unsafe {
            reply.write(Str::of(&call.reply));
            lent.write(call.lent.lent());
        }
        status
    })
}

/// The reply to the call `request` makes, given `given`, through what answers the run's
/// calls: refused if there is none, as no run lasts, or if the call isn't ABI 1's.
///
/// # Safety
///
/// `request` must be text lent for the call, and `given` null or a value lent for it.
#[allow(unsafe_code)]
unsafe fn answered(call: &mut Call, request: Str, given: *const Value) -> (Status, Reply, Bytes) {
    let refused = |why: String| {
        (
            Status::FAILED,
            Reply::failed(Failure::internal(why), false),
            Bytes::None,
        )
    };
    let Some(calls) = call.calls else {
        let why = "a workflow's call made outside its run";
        call.failures
            .push(Failure::internal(format!("call: {why}")));
        return refused(why.into());
    };
    // SAFETY: the library lends the text for the call.
    let Some(request) = (unsafe { request.as_str() }) else {
        return refused("a call that isn't ABI 1's: a request that isn't UTF-8".into());
    };
    // SAFETY: the library lends what it gives for the call; null gives nothing.
    let given = match unsafe { given.as_ref() } {
        None => None,
        Some(value) if value.kind != Kind::BYTES => {
            return refused(format!(
                "a call that isn't ABI 1's: it gives a value of kind {}, not bytes",
                value.kind.0
            ));
        }
        Some(value) if value.len == 0 => Some(&[][..]),
        Some(value) if value.data.is_null() => {
            return refused("a call that isn't ABI 1's: it gives bytes at no address".into());
        }
        Some(value) => {
            let (data, len) = (value.data.cast_const(), value.len);
            // SAFETY: the library lends `len` bytes at `data`, not null, for the call,
            // unchanged.
            Some(unsafe { std::slice::from_raw_parts(data, len) })
        }
    };
    // SAFETY: what answers the run's calls is a `Dispatch` that outlives the call to `work`
    // this call is made in, and the library makes its calls one at a time.
    let dispatch = unsafe { &mut *calls.cast::<Dispatch<'_>>() };
    dispatch.0.call(request, given)
}
