//! ABI 1's layouts, numbers and functions, pinned: a change to any is a change of ABI. Until
//! the extension API's 1.0 freezes it (P2.23), ABI 1 grows at its tables' ends alone, so a
//! function added changes a table's size here, and nothing before it.

use crate::abi::{self, Ctx, ExtensionTable, Header, HostTable, Kind, Status, Str, Value};
use std::ffi::c_void;
use std::mem::{align_of, offset_of, size_of};

/// A table whose function takes another argument, or the same ones in another order, doesn't
/// compile here.
#[test]
fn abi_1s_functions_are_pinned() {
    type Host = *const HostTable;
    let host = |t: &HostTable| {
        let _: unsafe extern "C" fn(Ctx, Str) -> Status = t.describe;
        let _: unsafe extern "C" fn(Ctx, usize, *const Value, *mut Value) -> Status = t.output;
        let _: unsafe extern "C" fn(Ctx, Str) = t.fail;
        let _: unsafe extern "C" fn(Ctx, u32, Str) = t.log;
        let _: unsafe extern "C" fn(Ctx, *const Value) -> Status = t.release;
        let _: unsafe extern "C" fn(Ctx, Str) -> Status = t.answer;
        let _: unsafe extern "C" fn(Ctx, Str, *const Value, *mut Str, *mut Value) -> Status =
            t.call;
        // A device's, from P2.25: each takes the device's context.
        let _: unsafe extern "C" fn(Ctx, *mut u64, *mut i64) -> Status = t.stamp;
        let _: unsafe extern "C" fn(Ctx) -> u64 = t.begin;
        let _: unsafe extern "C" fn(Ctx, u64, u64, *mut u64) -> Status = t.wait;
        let _: unsafe extern "C" fn(Ctx, u64) = t.wake;
        let _: unsafe extern "C" fn(Ctx, Str) -> Status = t.event;
        let _: unsafe extern "C" fn(Ctx, u64, Str, *mut Value) -> Status = t.frame;
        let _: unsafe extern "C" fn(Ctx, u64, *const Value, Str) -> Status = t.deliver;
        let _: unsafe extern "C" fn(Ctx, u64) = t.ended;
        t.header
    };
    let extension = |t: &ExtensionTable| {
        let _: unsafe extern "C" fn(Host, Ctx) -> Status = t.describe;
        let _: unsafe extern "C" fn(Host, Ctx, Str, Str, Str, *mut *mut c_void) -> Status =
            t.prepare;
        let _: unsafe extern "C" fn(Host, Ctx, *mut c_void, *const Value, usize) -> Status = t.run;
        let _: unsafe extern "C" fn(Host, Ctx, *mut c_void) = t.release;
        let _: unsafe extern "C" fn(Host, Ctx, Str, Str) -> Status = t.check;
        let _: unsafe extern "C" fn(Host, Ctx, Str, Str) -> Status = t.migrate;
        let _: unsafe extern "C" fn(Host, Ctx, *mut u64) -> Status = t.start;
        let _: unsafe extern "C" fn(Host, Ctx, u64, Str) -> Status = t.work;
        let _: unsafe extern "C" fn(u64) -> Status = t.cancel;
        // A device's, from P2.25.
        let _: unsafe extern "C" fn(Host, Ctx, Str, Str, Ctx, *mut u64) -> Status = t.create;
        let _: unsafe extern "C" fn(Host, Ctx, u64, u64, Str) -> Status = t.call;
        let _: unsafe extern "C" fn(u64, u64) -> Status = t.abort;
        let _: unsafe extern "C" fn(Host, Ctx, u64) = t.close;
        t.header
    };
    let _: fn(&HostTable) -> Header = host;
    let _: fn(&ExtensionTable) -> Header = extension;
    let _: fn(abi::Entry) -> unsafe extern "C" fn() -> *const ExtensionTable = |e| e;
}

#[test]
fn abi_1s_layouts_and_numbers_are_pinned() {
    assert_eq!(abi::ABI, 1);
    assert_eq!(abi::SYMBOL, b"tetera_extension\0");
    assert_eq!((size_of::<Header>(), align_of::<Header>()), (8, 4));
    assert_eq!((offset_of!(Header, abi), offset_of!(Header, size)), (0, 4));
    assert_eq!((size_of::<Status>(), align_of::<Status>()), (4, 4));
    assert_eq!((size_of::<Kind>(), align_of::<Kind>()), (4, 4));
    assert_eq!((size_of::<Str>(), align_of::<Str>()), (16, 8));
    assert_eq!((offset_of!(Str, ptr), offset_of!(Str, len)), (0, 8));
    // Tetera's layout, its frames' and images' fields used from P2.10b.
    assert_eq!((size_of::<Value>(), align_of::<Value>()), (72, 8));
    assert_eq!(
        [
            offset_of!(Value, kind),
            offset_of!(Value, channels),
            offset_of!(Value, width),
            offset_of!(Value, height),
            offset_of!(Value, stride),
            offset_of!(Value, bayer),
            offset_of!(Value, bits),
            offset_of!(Value, data),
            offset_of!(Value, len),
            offset_of!(Value, scalar),
            offset_of!(Value, text),
        ],
        [0, 4, 8, 12, 16, 24, 28, 32, 40, 48, 56]
    );
    // `release` at its end from P2.10b; `answer` and `call` after it from P2.12; a device's
    // functions after them from P2.25.
    assert_eq!((size_of::<HostTable>(), align_of::<HostTable>()), (128, 8));
    assert_eq!(
        [
            offset_of!(HostTable, header),
            offset_of!(HostTable, describe),
            offset_of!(HostTable, output),
            offset_of!(HostTable, fail),
            offset_of!(HostTable, log),
            offset_of!(HostTable, release),
            offset_of!(HostTable, answer),
            offset_of!(HostTable, call),
            offset_of!(HostTable, stamp),
            offset_of!(HostTable, begin),
            offset_of!(HostTable, wait),
            offset_of!(HostTable, wake),
            offset_of!(HostTable, event),
            offset_of!(HostTable, frame),
            offset_of!(HostTable, deliver),
            offset_of!(HostTable, ended),
        ],
        [
            0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 96, 104, 112, 120
        ]
    );
    // A workflow's functions after `release`, from P2.12; a device's after them, from P2.25.
    assert_eq!(
        (size_of::<ExtensionTable>(), align_of::<ExtensionTable>()),
        (112, 8)
    );
    assert_eq!(
        [
            offset_of!(ExtensionTable, header),
            offset_of!(ExtensionTable, describe),
            offset_of!(ExtensionTable, prepare),
            offset_of!(ExtensionTable, run),
            offset_of!(ExtensionTable, release),
            offset_of!(ExtensionTable, check),
            offset_of!(ExtensionTable, migrate),
            offset_of!(ExtensionTable, start),
            offset_of!(ExtensionTable, work),
            offset_of!(ExtensionTable, cancel),
            offset_of!(ExtensionTable, create),
            offset_of!(ExtensionTable, call),
            offset_of!(ExtensionTable, abort),
            offset_of!(ExtensionTable, close),
        ],
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 96, 104]
    );
    assert_eq!((HostTable::SIZE, ExtensionTable::SIZE), (128, 112));
    // As they froze at the extension API's 1.0, for every 1.x.
    assert_eq!((HostTable::FROZEN, ExtensionTable::FROZEN), (128, 112));
    assert_eq!((crate::POOL, crate::GRACE.as_secs()), (4, 10));
    // The numbers each side agrees on.
    assert_eq!(
        [
            Status::OK.0,
            Status::FAILED.0,
            Status::PANICKED.0,
            Status::CANCELLED.0
        ],
        [0, 1, 2, 3]
    );
    // 1 to 4 as Tetera numbered them; those ABI 1 adds after its last.
    assert_eq!(
        [
            Kind::NONE,
            Kind::RAW_U16,
            Kind::IMAGE_U8,
            Kind::IMAGE_U16,
            Kind::IMAGE_F32,
            Kind::SCALAR,
            Kind::TABLE,
            Kind::RAW_U8,
            Kind::MASK,
            Kind::JPEG,
            Kind::BYTES,
        ]
        .map(|kind| kind.0),
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    );
    assert_eq!(
        [
            abi::bayer::RGGB,
            abi::bayer::BGGR,
            abi::bayer::GRBG,
            abi::bayer::GBRG
        ],
        [0, 1, 2, 3]
    );
    assert_eq!((crate::MAX_OUTPUTS, crate::MAX_OUTPUT), (64, 4 << 30));
    assert_eq!(
        [
            abi::level::ERROR,
            abi::level::WARN,
            abi::level::INFO,
            abi::level::DEBUG
        ],
        [1, 2, 3, 4]
    );
    let none = Value::NONE;
    assert_eq!(none.kind, Kind::NONE);
    assert!(none.data.is_null() && none.text.ptr.is_null());
    assert_eq!(
        (
            none.channels,
            none.width,
            none.height,
            none.stride,
            none.len
        ),
        (0, 0, 0, 0, 0)
    );
    assert_eq!(
        (none.bayer, none.bits, none.scalar, none.text.len),
        (0, 0, 0.0, 0)
    );
}

#[test]
#[allow(unsafe_code)]
fn text_is_borrowed_and_read_only_if_it_is_utf8() {
    let text = "Größe";
    let lent = Str::of(text);
    assert_eq!(lent.len, text.len());
    // SAFETY: `text` outlives the read.
    assert_eq!(unsafe { lent.as_str() }, Some("Größe"));
    // SAFETY: nothing is read of an empty text.
    assert_eq!(unsafe { Str::EMPTY.as_str() }, Some(""));
    let null = Str {
        ptr: std::ptr::null(),
        len: 3,
    };
    // SAFETY: a null pointer is refused before anything is read.
    assert_eq!(unsafe { null.as_str() }, None);
    let latin1 = [b'c', b'a', b'f', 0xe9];
    let bad = Str {
        ptr: latin1.as_ptr(),
        len: latin1.len(),
    };
    // SAFETY: `latin1` outlives the read.
    assert_eq!(unsafe { bad.as_str() }, None);
}

#[test]
#[allow(unsafe_code)]
fn a_tables_header_is_read_field_by_field_its_size_only_in_abi_1() {
    let abi1 = [1_u32, 40];
    let abi2 = [2_u32];
    // SAFETY: each array is aligned for a `u32` and holds what its version says it has.
    let (one, two) = unsafe {
        (
            abi::read_header(abi1.as_ptr().cast()),
            abi::read_header(abi2.as_ptr().cast()),
        )
    };
    assert_eq!(one, (1, Some(40)));
    assert_eq!(two, (2, None), "nothing past another ABI's version is read");
}

/// What `export!` expands into, and every macro it uses, is the symbol's attribute,
/// `#[unsafe(no_mangle)]`, and calls into this crate's own functions. The lints don't look
/// inside the expansion of another crate's macro, nor see a comment in a macro's body: an
/// unsafe block there would escape `unsafe_code` and the rule that each has its `// SAFETY:`
/// comment. So every unsafe block is in this crate's functions, where both apply.
#[test]
fn the_macros_expand_to_no_unsafe_code_but_the_symbols_attribute() {
    let source = include_str!("../lib.rs");
    let macros = &source[source.find("macro_rules!").expect("the crate's macros")..];
    let code: Vec<&str> = (macros.lines())
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    let code = code.join("\n");
    let attribute = "#[unsafe(no_mangle)]";
    assert_eq!(
        code.matches("unsafe").count(),
        code.matches(attribute).count(),
        "a macro's expansion holds unsafe code beyond `{attribute}`: move it into a function \
         of this crate, where the lints see it"
    );
    assert_eq!(
        code.matches(attribute).count(),
        2,
        "`export!`'s symbol and `__export_abi!`'s"
    );
}
