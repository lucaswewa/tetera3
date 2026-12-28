//! The session P0.06 recorded on grblHAL's simulator, `session.txt`: every line it received,
//! on every link, parses, and each kind of line the parser knows is among them.

use grbl_probe::parse::{self, Line};
use grbl_probe::record::{Entry, Mark, unescape};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// A line's kind, by the parser's name for it.
fn kind(line: &Line) -> &'static str {
    match line {
        Line::Ok => "ok",
        Line::Error(_) => "error",
        Line::Alarm(_) => "alarm",
        Line::Welcome(_) => "welcome",
        Line::Report(_) => "report",
        Line::Message { .. } => "message",
        Line::Setting { .. } => "setting",
        Line::Other(_) => "other",
    }
}

#[test]
fn every_line_the_session_received_parses() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("session.txt");
    let text = fs::read_to_string(&path).expect("session.txt, which `cargo run` writes");
    let entries: Vec<Entry> = text.lines().filter_map(Entry::parse).collect();
    let received: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.mark == Mark::Received)
        .collect();
    // The build's axes, from `$I`'s `[AXS:N:…]`: every link is to the same build.
    let axs = |e: &&Entry| {
        e.text
            .strip_prefix("[AXS:")?
            .split(':')
            .next()?
            .parse()
            .ok()
    };
    let axes: usize = received.iter().find_map(axs).expect("$I's AXS line");
    let (mut kinds, mut links, mut others) = (BTreeMap::new(), BTreeMap::new(), Vec::new());
    for e in received {
        let bytes = unescape(&e.text).unwrap_or_else(|| panic!("{e}: a broken escape"));
        let text = String::from_utf8(bytes).unwrap_or_else(|_| panic!("{e}: not UTF-8"));
        let line = parse::line(&text, axes).unwrap_or_else(|why| panic!("{e}: refused: {why}"));
        *kinds.entry(kind(&line)).or_insert(0) += 1;
        *links.entry(e.link).or_insert(0) += 1;
        if let Line::Other(text) = line {
            others.push(text);
        }
    }
    let every = [
        "ok", "error", "alarm", "welcome", "report", "message", "setting", "other",
    ];
    for k in every {
        assert!(kinds.contains_key(k), "no {k} line: {kinds:?}");
    }
    // a, the probe's link; b, a second client; c, a second simulator: each heard something.
    assert_eq!(links.keys().collect::<String>(), "abc", "{links:?}");
    // The one line of no kind is the empty line before each welcome.
    assert!(others.iter().all(String::is_empty), "{others:?}");
}
