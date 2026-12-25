//! The host's side of ABI 1 (ADR-0029): the table Tetera lends a library for each call, with
//! the call's context, a [`Call`] that keeps what the library told it.
//!
//! Each function catches its own panics, so that none unwinds into the library's code: a
//! panic is the call's failure, and the server goes on.

use crate::abi::{self, Ctx, Header, HostTable, Status, Str, Value};
use crate::glue::message;
use crate::json::Failure;
use crate::values;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// The most outputs a step's run makes.
pub const MAX_OUTPUTS: usize = 64;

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
    pub outputs: Vec<Option<tetera_node_api::Value>>,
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
}

#[cfg(test)]
thread_local! {
    /// The host's function to panic in, on this thread: for the tests of its guard.
    pub(crate) static PANIC_IN: std::cell::Cell<Option<&'static str>> =
        const { std::cell::Cell::new(None) };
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
};

/// Runs `body` on the call `ctx` is, as the host's function `function`, its panic caught and
/// kept as one of the call's failures.
#[allow(unsafe_code)]
fn guarded(ctx: Ctx, function: &'static str, body: impl FnOnce(&mut Call) -> Status) -> Status {
    // SAFETY: the host lends `ctx` as a `Call` it keeps alive for the length of the call, and
    // the library calls the host's functions one at a time, on the thread the host called it
    // on, so nothing else holds the call.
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
        let made = match unsafe { values::take(spec) } {
            Ok(made) => made,
            Err(why) => return refuse(call, why),
        };
        // A scalar or a table is the host's once taken: nothing is left to fill. Its text is
        // the library's, and gone with the call.
        // SAFETY: checked non-null above; the library lends it for the call.
        unsafe {
            out.write(Value {
                text: Str::EMPTY,
                ..*spec
            });
        }
        if call.outputs.len() <= index {
            call.outputs.resize_with(index + 1, || None);
        }
        call.outputs[index] = Some(made);
        Status::OK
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
