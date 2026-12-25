//! What a worker's log keeps: each line, read leniently, and the last lines for the error that
//! says why it failed.

use crate::log::{self, Tail};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

#[test]
fn a_tail_keeps_the_last_12_lines_and_4096_bytes_of_them() {
    let mut tail = Tail::default();
    assert_eq!(tail.text(), "");
    for n in 1..=20 {
        tail.push(&format!("line {n}"));
    }
    let kept: Vec<String> = (9..=20).map(|n| format!("line {n}")).collect();
    assert_eq!(tail.text(), kept.join("\n"));
    let mut tail = Tail::default();
    tail.push("first");
    tail.push(&"x".repeat(3000));
    tail.push(&"y".repeat(2000));
    assert_eq!(tail.text(), "y".repeat(2000));
    // A line longer than all is cut, on a character's boundary.
    let mut tail = Tail::default();
    tail.push(&format!("{}é", "z".repeat(4095)));
    assert_eq!(tail.text(), "z".repeat(4095));
}

/// What a log of `bytes` keeps, followed until it closes.
fn followed(bytes: &[u8]) -> String {
    let (reader, mut writer) = io::pipe().unwrap();
    let tail = Arc::new(Mutex::new(Tail::default()));
    let following = log::follow(reader, "fixture.nodes".into(), "worker", tail.clone()).unwrap();
    writer.write_all(bytes).unwrap();
    drop(writer);
    following.join().unwrap();
    log::text(&tail)
}

#[test]
fn a_log_is_followed_line_by_line_leniently_until_it_closes() {
    let text = followed(b"one\r\ntwo\ncaf\xe9 \xc3\xa9\n\nlast, with no end");
    assert_eq!(text, "one\ntwo\ncaf\u{fffd} \u{e9}\n\nlast, with no end");
    assert_eq!(followed(b""), "");
    // A line longer than 8 KiB is logged in parts: the last part is the line's end.
    let mut long = vec![b'w'; 9000];
    long.extend_from_slice(b"\n");
    assert_eq!(followed(&long), "w".repeat(9000 - 8192));
}
