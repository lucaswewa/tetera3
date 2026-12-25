//! The library's side, in the process, against a host of the tests' own that records what it
//! is told: the extension made once, each call guarded, and a host the glue can't trust
//! refused unread.
//!
//! Ported from Tetera's `tetera-ext-sdk/src/tests.rs`: its glue test, here with extensions
//! registered as the server's are, and their steps' values as the pipeline's.

use super::{CALC, Calc, dropped};
use crate::abi::{self, Ctx, ExtensionTable, Header, HostTable, Kind, Status, Str, Value};
use crate::glue;
use crate::json::Failure;
use crate::values;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use tetera_core::ErrorKind;
use tetera_ext_api::Extension;

/// What the test host was told during one call, and the outputs it made.
#[derive(Default)]
struct Told {
    described: Option<String>,
    failed: Vec<Failure>,
    logged: Vec<(u32, String)>,
    outputs: Vec<(usize, tetera_node_api::Value)>,
    /// Refuse every output.
    refuse: bool,
}

#[allow(unsafe_code)]
unsafe extern "C" fn told_describe(ctx: Ctx, json: Str) -> Status {
    // SAFETY: the tests lend a `Told` as the context, and the glue the text, for the call.
    let (told, json) = unsafe { (&mut *ctx.cast::<Told>(), json.as_str()) };
    told.described = json.map(str::to_owned);
    Status::OK
}

#[allow(unsafe_code)]
unsafe extern "C" fn told_output(
    ctx: Ctx,
    index: usize,
    spec: *const Value,
    out: *mut Value,
) -> Status {
    // SAFETY: the tests lend a `Told` as the context; the glue lends the spec, its text and
    // the value to fill for the call.
    let (told, spec) = unsafe { (&mut *ctx.cast::<Told>(), *spec) };
    if told.refuse {
        told.failed
            .push(Failure::internal(format!("output {index}: refused")));
        return Status::FAILED;
    }
    // SAFETY: as above.
    let made = unsafe { values::take(&spec) }.unwrap();
    // SAFETY: as above.
    unsafe { out.write(spec) };
    told.outputs.push((index, made));
    Status::OK
}

#[allow(unsafe_code)]
unsafe extern "C" fn told_fail(ctx: Ctx, why: Str) {
    // SAFETY: as for `told_describe`.
    let (told, why) = unsafe { (&mut *ctx.cast::<Told>(), why.as_str()) };
    told.failed.push(Failure::read(why.unwrap_or("?")));
}

#[allow(unsafe_code)]
unsafe extern "C" fn told_log(ctx: Ctx, level: u32, message: Str) {
    // SAFETY: as for `told_describe`.
    let (told, message) = unsafe { (&mut *ctx.cast::<Told>(), message.as_str()) };
    told.logged.push((level, message.unwrap_or("?").to_owned()));
}

/// The test host, ABI 1's.
static HOST: HostTable = HostTable {
    header: Header {
        abi: abi::ABI,
        size: HostTable::SIZE,
    },
    describe: told_describe,
    output: told_output,
    fail: told_fail,
    log: told_log,
};

/// A host of ABI 2, and one too short: the glue must call nothing of either.
static HOST_ABI_2: HostTable = HostTable {
    header: Header {
        abi: 2,
        size: HostTable::SIZE,
    },
    ..HOST
};
static HOST_SHORT: HostTable = HostTable {
    header: Header {
        abi: abi::ABI,
        size: 32,
    },
    ..HOST
};

/// Calls `f` with a fresh `Told` as the context: what it returned, and what it was told.
fn told(f: impl FnOnce(Ctx) -> Status) -> (Status, Told) {
    told_as(Told::default(), f)
}

/// The same, with `told` as the context.
fn told_as(mut told: Told, f: impl FnOnce(Ctx) -> Status) -> (Status, Told) {
    let status = f((&raw mut told).cast());
    (status, told)
}

/// The table's `describe`, lent `host`.
#[allow(unsafe_code)]
fn describe(table: &ExtensionTable, host: *const HostTable) -> (Status, Told) {
    // SAFETY: `host` is a test's static table, or null; the context a `Told` that outlives
    // the call.
    told(|ctx| unsafe { (table.describe)(host, ctx) })
}

/// The table's `prepare` of `node` 1.0.0 with `params`: the step it set, too.
#[allow(unsafe_code)]
fn prepare(table: &ExtensionTable, node: &str, params: &str) -> (Status, Told, *mut c_void) {
    let mut step = std::ptr::null_mut();
    let (status, said) = told(|ctx| {
        // SAFETY: as for `describe`; the texts and the step's place outlive the call.
        unsafe {
            (table.prepare)(
                &HOST,
                ctx,
                Str::of(node),
                Str::of("1.0.0"),
                Str::of(params),
                &raw mut step,
            )
        }
    });
    (status, said, step)
}

/// The table's `run` of `step` on `inputs`, the test host as `said` is.
#[allow(unsafe_code)]
fn run(table: &ExtensionTable, step: *mut c_void, inputs: &[Value], said: Told) -> (Status, Told) {
    // SAFETY: as for `describe`; the inputs, and their texts, outlive the call.
    told_as(said, |ctx| unsafe {
        (table.run)(&HOST, ctx, step, inputs.as_ptr(), inputs.len())
    })
}

/// The table's `release` of `step`: what the host was told.
#[allow(unsafe_code)]
fn release(table: &ExtensionTable, step: *mut c_void) -> Told {
    let (_, said) = told(|ctx| {
        // SAFETY: as for `describe`; each test releases a step once.
        unsafe { (table.release)(&HOST, ctx, step) };
        Status::OK
    });
    said
}

/// A scalar input.
fn scalar(x: f64) -> Value {
    Value {
        kind: Kind::SCALAR,
        scalar: x,
        ..Value::NONE
    }
}

/// `table`, the glue's.
#[allow(unsafe_code)]
fn of<'a>(table: *const ExtensionTable) -> &'a ExtensionTable {
    assert!(!table.is_null(), "a table");
    // SAFETY: the glue's tables are static.
    unsafe { &*table }
}

/// The test extension's table, in a slot of its own at each use: so each test has its own
/// extension, made and installed afresh.
macro_rules! calc {
    () => {
        of(crate::__table!(|| -> Box<dyn Extension> { Box::new(Calc) }))
    };
}

/// Makes the test extension panic as it is made, while set.
static MAKING_PANICS: AtomicBool = AtomicBool::new(false);

#[test]
fn the_glue_makes_the_extension_once_and_gives_no_table_if_making_it_panics() {
    // One slot, asked for its table three times.
    fn table() -> *const ExtensionTable {
        crate::__table!(|| -> Box<dyn Extension> {
            if MAKING_PANICS.load(Ordering::SeqCst) {
                panic!("the extension couldn't be made");
            }
            Box::new(Calc)
        })
    }
    MAKING_PANICS.store(true, Ordering::SeqCst);
    let refused = table();
    MAKING_PANICS.store(false, Ordering::SeqCst);
    assert!(refused.is_null());
    let made = of(table());
    assert_eq!(
        made.header,
        Header {
            abi: abi::ABI,
            size: ExtensionTable::SIZE
        }
    );
    MAKING_PANICS.store(true, Ordering::SeqCst);
    let again = table();
    MAKING_PANICS.store(false, Ordering::SeqCst);
    assert_eq!(again, std::ptr::from_ref(made), "made once, and kept");
}

/// An extension whose `about` panics while set, in a slot of its own.
struct Shy;

static SHY_PANICS: AtomicBool = AtomicBool::new(false);

impl Extension for Shy {
    fn about(&self) -> tetera_ext_api::About {
        assert!(!SHY_PANICS.load(Ordering::SeqCst), "a test's about panics");
        super::about("org.example.shy")
    }

    fn register(&self, _: &mut tetera_ext_api::Registrar) -> tetera_core::Result<()> {
        Ok(())
    }
}

#[test]
fn describing_installs_the_extension_once_in_a_registrar_of_its_own() {
    let shy = of(crate::__table!(|| -> Box<dyn Extension> { Box::new(Shy) }));
    // A panic as it describes itself: caught, its message the call's failure.
    SHY_PANICS.store(true, Ordering::SeqCst);
    let (status, said) = describe(shy, &HOST);
    SHY_PANICS.store(false, Ordering::SeqCst);
    assert_eq!(status, Status::PANICKED);
    assert!(said.described.is_none());
    assert_eq!(
        said.failed,
        [Failure::internal("it panicked: a test's about panics")]
    );
    // Then installed, and kept: described again without asking it again.
    let (status, said) = describe(shy, &HOST);
    assert_eq!(status, Status::OK, "{:?}", said.failed);
    let expected = r#"{"about":{"id":"org.example.shy","name":"org.example.shy","version":"0.1.0","extension_api":"^1.0.0-alpha.2"},"nodes":[],"devices":[],"workflows":[],"panels":[],"card_types":[]}"#;
    assert_eq!(said.described.as_deref(), Some(expected));
    SHY_PANICS.store(true, Ordering::SeqCst);
    let (status, said) = describe(shy, &HOST);
    SHY_PANICS.store(false, Ordering::SeqCst);
    assert_eq!(status, Status::OK, "{:?}", said.failed);
    assert_eq!(said.described.as_deref(), Some(expected));
}

#[test]
fn each_call_is_guarded_and_its_failures_keep_their_kind() {
    let table = calc!();
    // Nothing is prepared before the extension has described itself.
    let (status, said, step) = prepare(table, "calc.add", "{}");
    assert_eq!((status, step.is_null()), (Status::FAILED, true));
    assert_eq!(
        said.failed,
        [Failure::internal(
            "`prepare` was called before the extension described itself"
        )]
    );
    let (status, said) = describe(table, &HOST);
    assert_eq!(status, Status::OK, "{:?}", said.failed);
    let described: serde_json::Value = serde_json::from_str(&said.described.unwrap()).unwrap();
    assert_eq!(described["about"]["id"], CALC);
    assert_eq!(described["nodes"].as_array().unwrap().len(), 6);

    // A node prepared, run on inputs lent, its outputs given in order, and released once.
    let (status, said, step) = prepare(table, "calc.add", "{}");
    assert_eq!(status, Status::OK, "{:?}", said.failed);
    let (status, said) = run(table, step, &[scalar(2.0), scalar(0.5)], Told::default());
    assert_eq!(status, Status::OK, "{:?}", said.failed);
    assert_eq!(said.outputs, [(0, tetera_node_api::Value::Scalar(2.5))]);
    // An input that isn't ABI 1's: refused before the step sees it.
    let bad = [Value {
        kind: Kind(99),
        ..Value::NONE
    }];
    let (status, said) = run(table, step, &bad, Told::default());
    assert_eq!(status, Status::FAILED);
    assert_eq!(
        said.failed,
        [Failure::internal(
            "input 0: its kind is 99, and ABI 1 carries scalars and tables alone"
        )]
    );
    // The host refusing an output: the run fails, as the host knows why.
    let refusing = Told {
        refuse: true,
        ..Told::default()
    };
    let (status, said) = run(table, step, &[scalar(1.0), scalar(1.0)], refusing);
    assert_eq!(status, Status::FAILED);
    assert_eq!(said.failed, [Failure::internal("output 0: refused")]);
    // The step's own failure: its kind and context kept.
    let before = dropped();
    let said = release(table, step);
    assert_eq!(dropped(), before + 1);
    assert!(said.logged.is_empty());

    let (_, _, failing) = prepare(table, "calc.fail", "{}");
    let (status, said) = run(table, failing, &[scalar(1.0)], Told::default());
    assert_eq!(status, Status::FAILED);
    let [failure] = said.failed.as_slice() else {
        panic!("{:?}", said.failed)
    };
    assert_eq!(failure.kind, ErrorKind::Busy);
    assert_eq!(failure.said(), "failing: it fails on purpose");
    release(table, failing);

    // A parameter refused where it is.
    let (status, said, step) = prepare(table, "calc.scale", r#"{"factor": 0}"#);
    assert_eq!((status, step.is_null()), (Status::FAILED, true));
    assert_eq!(said.failed[0].at.as_deref(), Some("/factor"));
    assert_eq!(said.failed[0].kind, ErrorKind::InvalidArgument);

    // A node it doesn't have, at a version it doesn't have, and parameters that aren't JSON.
    let (status, said, _) = prepare(table, "calc.wave", "{}");
    assert_eq!(status, Status::FAILED);
    assert_eq!(said.failed[0].kind, ErrorKind::NotFound);
    assert_eq!(
        said.failed[0].message,
        "it has no node `calc.wave` version `1.0.0`"
    );
    let (status, said, _) = prepare(table, "calc.add", "{");
    assert_eq!(status, Status::FAILED);
    assert!(
        said.failed[0]
            .message
            .starts_with("its parameters aren't JSON: "),
        "{:?}",
        said.failed
    );
}

#[test]
fn a_panic_in_prepare_run_or_drop_is_caught_and_said() {
    let table = calc!();
    assert_eq!(describe(table, &HOST).0, Status::OK);
    let (status, said, step) = prepare(table, "calc.panic", r#"{"in": "prepare"}"#);
    assert_eq!((status, step.is_null()), (Status::PANICKED, true));
    assert_eq!(
        said.failed,
        [Failure::internal("it panicked: a test's prepare panics")]
    );

    let (_, _, step) = prepare(table, "calc.panic", "{}");
    let (status, said) = run(table, step, &[scalar(1.0)], Told::default());
    assert_eq!(status, Status::PANICKED);
    assert_eq!(
        said.failed,
        [Failure::internal("it panicked: a test's step panics")]
    );
    // The step that panicked is still released, once.
    let before = dropped();
    release(table, step);
    assert_eq!(dropped(), before + 1);

    // A panic as it drops: caught, and logged as a warning, as nothing is failing then.
    let (_, _, step) = prepare(table, "calc.panic", r#"{"in": "drop"}"#);
    let said = release(table, step);
    assert_eq!(dropped(), before + 2);
    assert_eq!(
        said.logged,
        [(
            abi::level::WARN,
            "a step panicked as it dropped: a test's step panics as it drops".to_owned()
        )]
    );
    // Releasing nothing does nothing.
    release(table, std::ptr::null_mut());
    assert_eq!(dropped(), before + 2);
}

#[test]
#[allow(unsafe_code)]
fn a_call_that_isnt_abi_1s_is_refused() {
    let table = calc!();
    assert_eq!(describe(table, &HOST).0, Status::OK);
    let (status, said) = run(table, std::ptr::null_mut(), &[], Told::default());
    assert_eq!(status, Status::FAILED);
    assert_eq!(
        said.failed,
        [Failure::internal(
            "the call to `run` isn't ABI 1's: no step, or no inputs"
        )]
    );
    let latin1 = [0xe9_u8];
    let (status, said) = told(|ctx| {
        let mut step = std::ptr::null_mut();
        let bad = Str {
            ptr: latin1.as_ptr(),
            len: 1,
        };
        // SAFETY: as in `prepare`.
        unsafe {
            (table.prepare)(
                &HOST,
                ctx,
                bad,
                Str::of("1.0.0"),
                Str::of("{}"),
                &raw mut step,
            )
        }
    });
    assert_eq!(status, Status::FAILED);
    assert!(
        said.failed[0]
            .message
            .starts_with("the call to `prepare` isn't ABI 1's")
    );
    let (status, said) = told(|ctx| {
        // SAFETY: as in `prepare`; there is no place for the step, which the glue refuses.
        unsafe {
            (table.prepare)(
                &HOST,
                ctx,
                Str::of("calc.add"),
                Str::of("1.0.0"),
                Str::of("{}"),
                std::ptr::null_mut(),
            )
        }
    });
    assert_eq!(status, Status::FAILED);
    assert!(
        said.failed[0]
            .message
            .starts_with("the call to `prepare` isn't ABI 1's")
    );
}

#[test]
fn a_host_it_cant_trust_is_refused_and_nothing_of_it_called() {
    let table = calc!();
    for host in [
        std::ptr::null(),
        &raw const HOST_ABI_2,
        &raw const HOST_SHORT,
    ] {
        let (status, said) = describe(table, host);
        assert_eq!(status, Status::FAILED);
        assert!(said.described.is_none() && said.failed.is_empty() && said.logged.is_empty());
    }
}

#[test]
fn a_library_built_to_abort_on_a_panic_is_refused_as_it_describes_itself() {
    assert_eq!(glue::refusal(false), None, "Rust unwinds by default");
    let why = glue::refusal(true).unwrap();
    assert!(
        why.starts_with("it is built with `panic = \"abort\"`"),
        "{why}"
    );
    const { assert!(!cfg!(panic = "abort"), "the tests unwind") };
}

#[test]
fn a_panics_message_is_read_whatever_it_holds() {
    let caught = |f: fn()| glue::message(std::panic::catch_unwind(f).unwrap_err().as_ref());
    assert_eq!(caught(|| panic!("a literal")), "a literal");
    assert_eq!(caught(|| panic!("formatted {}", 2)), "formatted 2");
    assert_eq!(
        caught(|| std::panic::panic_any(7_u8)),
        "a panic without a message"
    );
}
