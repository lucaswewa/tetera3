//! The host's table, called as a library calls it: each function takes what it should and
//! refuses the rest, and a panic in any is caught as the call's failure.
//!
//! Ported from Tetera's `tetera-ext/src/tests/loader.rs`: its tests of the host's functions.

use crate::abi::{self, Ctx, Kind, Status, Str, Value};
use crate::host::{Call, HOST, MAX_OUTPUTS, PANIC_IN};
use crate::json::Failure;
use tetera_core::ErrorKind;

/// Calls `f` with a call to `org.example.x` as the context: its status, and the call.
fn hosted(running: bool, f: impl FnOnce(Ctx) -> Status) -> (Status, Call) {
    let mut call = Call::to("org.example.x");
    call.running = running;
    let status = f(call.ctx());
    (status, call)
}

/// The host's `output` of `spec` at `index`, the value it made.
#[allow(unsafe_code)]
fn output(ctx: Ctx, index: usize, spec: &Value) -> (Status, Value) {
    let mut out = Value::NONE;
    // SAFETY: the context is a `Call` that outlives the call, and the spec and its text, and
    // the value to fill, outlive it too.
    let status = unsafe { (HOST.output)(ctx, index, spec, &raw mut out) };
    (status, out)
}

fn scalar(x: f64) -> Value {
    Value {
        kind: Kind::SCALAR,
        scalar: x,
        ..Value::NONE
    }
}

#[test]
#[allow(unsafe_code)]
fn the_hosts_describe_takes_one_description_in_utf8() {
    let json = r#"{"nodes": []}"#;
    // SAFETY: the context is a `Call` that outlives the call, and each text outlives its
    // call; so for each call below.
    let (status, call) = hosted(false, |ctx| unsafe {
        assert_eq!((HOST.describe)(ctx, Str::of(json)), Status::OK);
        (HOST.describe)(ctx, Str::of(json))
    });
    assert_eq!(status, Status::FAILED);
    assert_eq!(call.described.as_deref(), Some(json));
    assert_eq!(
        call.failures,
        [Failure::internal("it gave its description twice")]
    );
    let latin1 = [0xe9_u8];
    let bad = Str {
        ptr: latin1.as_ptr(),
        len: 1,
    };
    // SAFETY: as above.
    let (status, call) = hosted(false, |ctx| unsafe { (HOST.describe)(ctx, bad) });
    assert_eq!(status, Status::FAILED);
    assert_eq!(
        call.failures,
        [Failure::internal("its description isn't UTF-8")]
    );
    // No context: refused, nothing touched.
    // SAFETY: a null context is refused before anything is read.
    let status = unsafe { (HOST.describe)(std::ptr::null_mut(), Str::of(json)) };
    assert_eq!(status, Status::FAILED);
}

#[test]
#[allow(unsafe_code)]
fn the_hosts_output_takes_each_output_once_during_a_run() {
    let table = r#"{"a": 1}"#;
    let (_, call) = hosted(true, |ctx| {
        let (status, made) = output(ctx, 1, &scalar(2.5));
        assert_eq!(
            (status, made.kind, made.scalar),
            (Status::OK, Kind::SCALAR, 2.5)
        );
        let spec = Value {
            kind: Kind::TABLE,
            text: Str::of(table),
            ..Value::NONE
        };
        let (status, made) = output(ctx, 0, &spec);
        assert_eq!((status, made.kind), (Status::OK, Kind::TABLE));
        assert!(
            made.text.ptr.is_null(),
            "the library's text isn't given back"
        );
        assert_eq!(output(ctx, 1, &scalar(1.0)).0, Status::FAILED);
        assert_eq!(output(ctx, MAX_OUTPUTS, &scalar(1.0)).0, Status::FAILED);
        let image = Value {
            kind: Kind(2),
            ..Value::NONE
        };
        assert_eq!(output(ctx, 2, &image).0, Status::FAILED);
        // SAFETY: as in `output`; the null spec and the null value to fill are refused.
        unsafe {
            let mut out = Value::NONE;
            assert_eq!(
                (HOST.output)(ctx, 3, std::ptr::null(), &raw mut out),
                Status::FAILED
            );
            assert_eq!(
                (HOST.output)(ctx, 3, &scalar(1.0), std::ptr::null_mut()),
                Status::FAILED
            );
        }
        Status::OK
    });
    let table: tetera_node_api::Table = serde_json::from_str(table).unwrap();
    assert_eq!(
        call.outputs,
        [
            Some(tetera_node_api::Value::Table(table)),
            Some(tetera_node_api::Value::Scalar(2.5))
        ]
    );
    let refused: Vec<&str> = call.failures.iter().map(|f| f.message.as_str()).collect();
    assert_eq!(
        refused,
        [
            "output 1: made twice",
            "output 64: a run makes at most 64 outputs",
            "output 2: its kind is 2, and ABI 1 carries scalars and tables alone",
            "output 3: no spec, or no value to fill",
            "output 3: no spec, or no value to fill"
        ]
    );
    // Outside a step's run, none is made.
    let (status, call) = hosted(false, |ctx| output(ctx, 0, &scalar(1.0)).0);
    assert_eq!(status, Status::FAILED);
    assert_eq!(
        call.failures,
        [Failure::internal(
            "output 0: asked for outside a step's run"
        )]
    );
    assert!(call.outputs.is_empty());
}

#[test]
#[allow(unsafe_code)]
fn the_hosts_fail_and_log_take_what_they_are_given() {
    let latin1 = [0xe9_u8];
    let bad = Str {
        ptr: latin1.as_ptr(),
        len: 1,
    };
    let busy = r#"{"kind":"busy","message":"in use"}"#;
    // SAFETY: as in the tests above.
    let (_, call) = hosted(false, |ctx| unsafe {
        (HOST.fail)(ctx, Str::of(busy));
        (HOST.fail)(ctx, Str::of("the second reason"));
        (HOST.fail)(ctx, bad);
        for level in [
            abi::level::ERROR,
            abi::level::WARN,
            abi::level::INFO,
            abi::level::DEBUG,
            9,
        ] {
            (HOST.log)(ctx, level, Str::of("a record"));
        }
        (HOST.log)(ctx, abi::level::INFO, bad);
        Status::OK
    });
    assert_eq!(
        call.failures,
        [
            Failure {
                kind: ErrorKind::Busy,
                ..Failure::internal("in use")
            },
            Failure::internal("the second reason"),
            Failure::internal("a reason that isn't UTF-8")
        ]
    );
    let why = call.why();
    assert_eq!(why.kind, ErrorKind::Busy);
    assert_eq!(
        why.message,
        "in use; the second reason; a reason that isn't UTF-8"
    );
    assert_eq!(call.logged.len(), 6);
    assert_eq!(call.logged[4], (9, "a record".to_owned()));
    assert_eq!(
        call.logged[5],
        (abi::level::INFO, "a message that isn't UTF-8".to_owned())
    );
    // The ID the host's log records carry, and the failure of a call told nothing.
    assert_eq!(call.id, "org.example.x");
    assert_eq!(
        Call::to("x").why(),
        Failure::internal("it said nothing of why")
    );
}

#[test]
#[allow(unsafe_code)]
fn a_panic_in_any_of_the_hosts_functions_is_caught_as_the_calls_failure() {
    for function in ["describe", "output", "fail", "log"] {
        PANIC_IN.set(Some(function));
        // SAFETY: as in the tests above.
        let (status, call) = hosted(true, |ctx| unsafe {
            match function {
                "describe" => (HOST.describe)(ctx, Str::of("{}")),
                "output" => output(ctx, 0, &scalar(1.0)).0,
                "fail" => {
                    (HOST.fail)(ctx, Str::of("why"));
                    Status::FAILED
                }
                _ => {
                    (HOST.log)(ctx, abi::level::INFO, Str::of("a record"));
                    Status::FAILED
                }
            }
        });
        PANIC_IN.set(None);
        assert_eq!(status, Status::FAILED, "{function}");
        assert_eq!(
            call.failures,
            [Failure::internal(format!(
                "the host's `{function}` panicked: a test's panic in the host's `{function}`"
            ))],
            "{function}"
        );
        assert!(call.described.is_none() && call.outputs.is_empty() && call.logged.is_empty());
    }
}
