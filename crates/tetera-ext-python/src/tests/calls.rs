//! The bytes of a part as a workflow's call gives them (P4.11, ADR-0047): in base64, and at
//! most 8 MiB, so that a message of at most 16 MiB holds them. The SDK refuses more before it
//! asks; the host refuses them again, from a worker that doesn't.

use crate::calls::{MAX_PART, decoded};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use tetera_core::ErrorKind;

#[test]
fn a_parts_bytes_are_read_from_base64() {
    assert_eq!(decoded("dG9w", "part").unwrap(), b"top");
    assert_eq!(decoded("", "part").unwrap(), b"");
    let e = decoded("t*p", "part \"a_files/0.jpeg\"").unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert!(
        e.message()
            .starts_with("part \"a_files/0.jpeg\" isn't given in base64: "),
        "{e}"
    );
}

#[test]
fn a_part_of_more_than_8_mib_is_refused_and_one_of_8_taken() {
    let most = BASE64.encode(vec![7u8; MAX_PART]);
    assert_eq!(decoded(&most, "part").unwrap().len(), MAX_PART);
    let more = BASE64.encode(vec![7u8; MAX_PART + 1]);
    let e = decoded(&more, "the artifact's own bytes").unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.message(),
        "the artifact's own bytes is 8388609 bytes, and a call gives at most 8388608: 8 MiB"
    );
}
