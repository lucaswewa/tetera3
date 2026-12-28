//! The session P0.06 recorded on grblHAL's simulator, `session.txt`: every line it received,
//! on every link, parses, and each kind of line the parser knows is among them; and grblHAL's
//! own words are left out of it.

use grbl_probe::parse::{self, Line};
use grbl_probe::record::{CLEANED, Entry, Mark, unescape};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The session's text.
fn session() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("session.txt");
    fs::read_to_string(&path).expect("session.txt, which `cargo run` writes")
}

/// grblHAL's `$ES`, `$EA` and `$EE` lines are all there, each with as many fields as it came
/// with, but none of grblHAL's words: no field has a letter in it, or a byte past ASCII, but
/// a setting's unit, its fourth. The header says what the `~` in their place is.
#[test]
fn the_session_keeps_none_of_grblhals_words() {
    let text = session();
    let note = format!("# {CLEANED}");
    assert!(text.lines().any(|l| l == note), "no header line for ~");
    // Each kind's tag, its count of fields, and how many of its lines the session holds.
    let mut tables = [
        ("[SETTING:", 10, 0),
        ("[ALARMCODE:", 3, 0),
        ("[ERRORCODE:", 3, 0),
    ];
    let received = text.lines().filter_map(Entry::parse);
    for e in received.filter(|e| e.mark == Mark::Received) {
        let bytes = unescape(&e.text).unwrap_or_else(|| panic!("{e}: a broken escape"));
        let line = String::from_utf8_lossy(&bytes);
        let Some((tag, count, seen)) = tables.iter_mut().find(|(t, ..)| line.starts_with(*t))
        else {
            continue;
        };
        let inner = line[tag.len()..].strip_suffix(']');
        let fields: Vec<&str> = inner
            .unwrap_or_else(|| panic!("{e}: no ]"))
            .split('|')
            .collect();
        assert_eq!(fields.len(), *count, "{e}: its fields");
        for (i, field) in fields.iter().enumerate() {
            let unit = *tag == "[SETTING:" && i == 3;
            let words = field
                .bytes()
                .any(|b| b.is_ascii_alphabetic() || !b.is_ascii());
            assert!(
                unit || !words,
                "{e}: grblHAL's words in field {i}, {field:?}"
            );
        }
        *seen += 1;
    }
    assert_eq!(tables.map(|(_, _, seen)| seen), [84, 22, 68]);
}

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
    let text = session();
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
