//! The host's table, called as a library calls it: each function takes what it should and
//! refuses the rest, and a panic in any is caught as the call's failure.
//!
//! Ported from Tetera's `tetera-ext/src/tests/loader.rs`: its tests of the host's functions.

use crate::abi::{self, Ctx, Kind, Status, Str, Value};
use crate::host::{Call, HOST, Loaned, MAX_OUTPUTS, PANIC_IN};
use crate::json::Failure;
use crate::values::Output;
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

/// The host's `release` of `value`.
#[allow(unsafe_code)]
fn release(ctx: Ctx, value: *const Value) -> Status {
    // SAFETY: the context is a `Call` that outlives the call, and the value, or null, too.
    unsafe { (HOST.release)(ctx, value) }
}

/// The values a call took at once, by index: none for a buffer, or for an index not made.
fn taken(call: &Call) -> Vec<Option<tetera_node_api::Value>> {
    let taken = call.outputs.iter().map(|made| match made {
        Some(Output::Taken(value)) => Some(value.clone()),
        _ => None,
    });
    taken.collect()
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
        let unknown = Value {
            kind: Kind(99),
            ..Value::NONE
        };
        assert_eq!(output(ctx, 2, &unknown).0, Status::FAILED);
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
        taken(&call),
        [
            Some(tetera_node_api::Value::Table(table)),
            Some(tetera_node_api::Value::Scalar(2.5))
        ]
    );
    assert!(call.kept().is_empty(), "a scalar or a table lends nothing");
    let refused: Vec<&str> = call.failures.iter().map(|f| f.message.as_str()).collect();
    assert_eq!(
        refused,
        [
            "output 1: made twice",
            "output 64: a run makes at most 64 outputs",
            "output 2: its kind is 99, which ABI 1 doesn't have",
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
fn the_hosts_output_makes_a_buffer_of_its_own_at_the_sizes_asked_lent_until_released() {
    let (_, call) = hosted(true, |ctx| {
        let spec = Value {
            kind: Kind::IMAGE_U16,
            channels: 3,
            width: 4,
            height: 2,
            ..Value::NONE
        };
        let (status, made) = output(ctx, 0, &spec);
        assert_eq!(status, Status::OK);
        assert_eq!(
            (made.kind, made.channels, made.width, made.height),
            (Kind::IMAGE_U16, 3, 4, 2)
        );
        assert_eq!((made.stride, made.len), (24, 48), "its rows packed");
        assert!(!made.data.is_null() && (made.data as usize).is_multiple_of(2));
        // Given back once; the second time refused.
        assert_eq!(release(ctx, &made), Status::OK);
        assert_eq!(release(ctx, &made), Status::FAILED);
        // What it wasn't lent, and nothing.
        let stranger = [0_u8; 4];
        let not_lent = Value {
            data: stranger.as_ptr().cast_mut(),
            ..made
        };
        assert_eq!(release(ctx, &not_lent), Status::FAILED);
        assert_eq!(release(ctx, std::ptr::null()), Status::FAILED);
        // A JPEG image's bytes, made and kept.
        let jpeg = Value {
            kind: Kind::JPEG,
            len: 10,
            ..Value::NONE
        };
        let (status, kept) = output(ctx, 1, &jpeg);
        assert_eq!((status, kept.kind, kept.len), (Status::OK, Kind::JPEG, 10));
        // One the host can't make, refused before anything is lent.
        let huge = Value {
            kind: Kind::IMAGE_F32,
            channels: 4,
            width: 1 << 16,
            height: 1 << 16,
            ..Value::NONE
        };
        let (status, refused) = output(ctx, 2, &huge);
        assert!(status == Status::FAILED && refused.data.is_null());
        Status::OK
    });
    assert_eq!(call.kept(), [Loaned::Output(1)], "kept past its call");
    assert!(matches!(call.outputs[0], Some(Output::Made(_))));
    let refused: Vec<&str> = call.failures.iter().map(|f| f.message.as_str()).collect();
    assert_eq!(
        refused,
        [
            "it released output 0 twice",
            "it released a value the host didn't lend it",
            "it released a value the host didn't lend it",
            "output 2: 65536 × 65536 × 4 is larger than 4294967296 bytes"
        ]
    );
}

#[test]
fn an_input_lent_is_given_back_once_and_two_inputs_of_one_buffer_once_each() {
    let samples = [1_u8, 2, 3, 4];
    let image = Value {
        kind: Kind::IMAGE_U8,
        channels: 1,
        width: 2,
        height: 2,
        stride: 2,
        data: samples.as_ptr().cast_mut(),
        len: 4,
        ..Value::NONE
    };
    let mut call = Call::to("org.example.x");
    call.lend(Loaned::Input(0), &image);
    call.lend(Loaned::Input(1), &scalar(1.0));
    call.lend(Loaned::Input(2), &image);
    call.running = true;
    let ctx = call.ctx();
    assert_eq!(release(ctx, &image), Status::OK);
    assert_eq!(call.kept(), [Loaned::Input(2)], "a scalar lends no buffer");
    let ctx = call.ctx();
    assert_eq!(release(ctx, &image), Status::OK);
    assert_eq!(release(ctx, &image), Status::FAILED);
    assert!(call.kept().is_empty());
    assert_eq!(
        call.failures,
        [Failure::internal("it released input 2 twice")]
    );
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
    for function in ["describe", "output", "fail", "log", "release"] {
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
                "release" => release(ctx, &scalar(1.0)),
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
