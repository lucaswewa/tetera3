//! The session: every exchange with its time, and the probe's notes, written as plain text,
//! one entry a line.
//!
//! Each line is the time in seconds since the session began, the link's letter, a mark, and
//! the text:
//!
//! ```text
//!      0.012345 a < GrblHAL 1.1f ['$' or '$HELP' for help]
//!      0.020001 a > $I
//!      1.250000 a * \x85
//!      1.250100 a # jog: 0x85 sent
//! ```
//!
//! The marks: `>` a line sent, `*` a real-time byte sent, `<` a line received, `#` a note.
//! A byte outside printable ASCII is written `\xHH`, and a backslash `\\`. Lines that start
//! with `#` and no time are the header.
//!
//! A received line is kept as [`clean`] keeps it: grblHAL's own words on its tables' lines,
//! which are its text, GPL-3.0-or-later, are written `~`.

use std::borrow::Cow;
use std::fmt::{self, Write as _};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Where the session's times come from.
pub trait Clock: Send + Sync {
    /// The time since the session began.
    fn now(&self) -> Duration;
}

/// The system's monotonic clock, from when it was made: the one place the spike reads it.
pub struct SystemClock(Instant);

impl Default for SystemClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

/// The date and time now, in UTC, for the session's header.
pub fn utc_now() -> String {
    utc(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()))
}

/// `secs` after the Unix epoch, in UTC, as `2026-12-22T07:59:59Z`: the civil date from the
/// count of days, as Howard Hinnant's public-domain algorithm works it out.
pub fn utc(secs: u64) -> String {
    let (days, s) = ((secs / 86_400) as i64 + 719_468, secs % 86_400);
    let (era, doe) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        s / 3_600,
        s / 60 % 60,
        s % 60
    )
}

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// A line sent, `>`.
    Sent,
    /// A real-time byte sent, `*`.
    RealTime,
    /// A line received, `<`.
    Received,
    /// The probe's note, `#`.
    Note,
}

impl Mark {
    const CHARS: [(char, Mark); 4] = [
        ('>', Mark::Sent),
        ('*', Mark::RealTime),
        ('<', Mark::Received),
        ('#', Mark::Note),
    ];

    fn char(self) -> char {
        Self::CHARS
            .iter()
            .find(|(_, m)| *m == self)
            .map_or('?', |(c, _)| *c)
    }

    fn of(c: char) -> Option<Mark> {
        Self::CHARS.iter().find(|(m, _)| *m == c).map(|(_, m)| *m)
    }
}

/// One entry of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// When, since the session began; written to the µs.
    pub at: Duration,
    /// Which link: `a` the first, `b` and on for others.
    pub link: char,
    /// What it is.
    pub mark: Mark,
    /// Its bytes, escaped as [`escape`] does.
    pub text: String,
}

impl Entry {
    /// Reads a session's line back; None for the header, or a line that isn't an entry.
    pub fn parse(line: &str) -> Option<Entry> {
        let (time, rest) = line.trim_start().split_once(' ')?;
        let (secs, micros) = time.split_once('.').filter(|(_, m)| m.len() == 6)?;
        let (secs, micros): (u64, u32) = (secs.parse().ok()?, micros.parse().ok()?);
        let mut chars = rest.chars();
        let link = chars.next()?;
        let mark = Mark::of(chars.nth(1)?)?;
        let text = chars.as_str();
        let text = text.strip_prefix(' ').unwrap_or(text).to_string();
        let at = Duration::new(secs, micros.checked_mul(1_000)?);
        Some(Entry {
            at,
            link,
            mark,
            text,
        })
    }
}

impl fmt::Display for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (secs, micros) = (self.at.as_secs(), self.at.subsec_micros());
        write!(
            f,
            "{secs:>6}.{micros:06} {} {}",
            self.link,
            self.mark.char()
        )?;
        if self.text.is_empty() {
            Ok(())
        } else {
            write!(f, " {}", self.text)
        }
    }
}

/// `bytes` as a session writes them: printable ASCII as it is, a backslash as `\\`, any other
/// byte as `\xHH`.
pub fn escape(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            b'\\' => text.push_str("\\\\"),
            0x20..=0x7e => text.push(char::from(b)),
            _ => write!(text, "\\x{b:02x}").unwrap_or_default(),
        }
    }
    text
}

/// The bytes a session's text stands for; None if an escape is broken.
pub fn unescape(text: &str) -> Option<Vec<u8>> {
    let (mut bytes, mut rest) = (Vec::new(), text.as_bytes());
    let hex = |b: u8| char::from(b).to_digit(16);
    while let Some((&b, tail)) = rest.split_first() {
        rest = match (b, tail) {
            (b'\\', [b'\\', tail @ ..]) => {
                bytes.push(b'\\');
                tail
            }
            (b'\\', [b'x', h, l, tail @ ..]) => {
                bytes.push(u8::try_from(hex(*h)? * 16 + hex(*l)?).ok()?);
                tail
            }
            (b'\\', _) => return None,
            _ => {
                bytes.push(b);
                tail
            }
        };
    }
    Some(bytes)
}

/// The lines grblHAL answers `$ES`, `$EA` and `$EE` with, listing its settings, alarms and
/// errors in its own words.
const TABLES: [&[u8]; 3] = [b"[SETTING:", b"[ALARMCODE:", b"[ERRORCODE:"];

/// A setting's unit, such as `mm/min`: the field of a `[SETTING:…]` line, from 0, that keeps
/// its letters.
const UNIT: usize = 3;

/// The header's line for what [`clean`] does, in every session written since.
pub const CLEANED: &str = "~ is grblHAL's own words, left out: the names, descriptions and \
     option labels on its [SETTING:], [ALARMCODE:] and [ERRORCODE:] lines (record::clean)";

/// A received line as the session keeps it.
///
/// grblHAL answers `$ES`, `$EA` and `$EE` with `[SETTING:…]`, `[ALARMCODE:…]` and
/// `[ERRORCODE:…]` lines: an id or code, then fields split by `|`. Their names, descriptions
/// and option labels are grblHAL's own text, GPL-3.0-or-later, so Tetera3 keeps them out as
/// it keeps out grblHAL's code. On those lines every field with a letter in it, or a byte
/// past ASCII, is written `~`, but a setting's unit, its fourth field. What a parser needs
/// stays: the ids and codes, the groups, the units, the types, the numeric formats such as
/// `###0.000`, the limits and the flags, and each line's count of fields. Any other line is
/// kept as it came.
pub fn clean(line: &[u8]) -> Cow<'_, [u8]> {
    let Some(tag) = TABLES.iter().find(|t| line.starts_with(t)) else {
        return Cow::Borrowed(line);
    };
    let rest = &line[tag.len()..];
    let (inner, end) = rest
        .strip_suffix(b"]")
        .map_or((rest, &b""[..]), |inner| (inner, &b"]"[..]));
    let setting = *tag == b"[SETTING:";
    let mut out = tag.to_vec();
    for (i, field) in inner.split(|&b| b == b'|').enumerate() {
        if i > 0 {
            out.push(b'|');
        }
        let words = field
            .iter()
            .any(|b| b.is_ascii_alphabetic() || !b.is_ascii());
        if words && !(setting && i == UNIT) {
            out.push(b'~');
        } else {
            out.extend_from_slice(field);
        }
    }
    out.extend_from_slice(end);
    Cow::Owned(out)
}

/// A session written before [`clean`], cleaned: each line it received as `clean` keeps it,
/// every other line as it was, and [`CLEANED`] added to the end of the header, if it isn't
/// there yet. A clean session comes back as it was.
pub fn clean_session(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut noted = text.lines().any(|l| l.strip_prefix("# ") == Some(CLEANED));
    for line in text.lines() {
        let entry = Entry::parse(line);
        if !noted && entry.is_some() {
            writeln!(out, "# {CLEANED}").unwrap_or_default();
            noted = true;
        }
        let cleaned = entry.filter(|e| e.mark == Mark::Received).and_then(|e| {
            let bytes = unescape(&e.text)?;
            let text = escape(&clean(&bytes));
            (text != e.text).then(|| Entry { text, ..e }.to_string())
        });
        writeln!(out, "{}", cleaned.as_deref().unwrap_or(line)).unwrap_or_default();
    }
    out
}

/// The session being recorded, shared by the links' readers.
pub struct Recorder {
    clock: Arc<dyn Clock>,
    entries: Mutex<Vec<Entry>>,
}

impl Recorder {
    /// A session on `clock`'s time.
    pub fn new(clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Self {
            clock,
            entries: Mutex::new(Vec::new()),
        })
    }

    /// The time now, on the session's clock.
    pub fn now(&self) -> Duration {
        self.clock.now()
    }

    /// Records `bytes` on `link` at the time now, and gives that time; a line received, as
    /// [`clean`] keeps it. The time is read under the lock, so entries are in the order of
    /// their times.
    pub fn add(&self, link: char, mark: Mark, bytes: &[u8]) -> Duration {
        let text = match mark {
            Mark::Received => escape(&clean(bytes)),
            _ => escape(bytes),
        };
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let at = self.clock.now();
        entries.push(Entry {
            at,
            link,
            mark,
            text,
        });
        at
    }

    /// Records a note on `link`.
    pub fn note(&self, link: char, text: &str) {
        self.add(link, Mark::Note, text.as_bytes());
    }

    /// Every entry so far.
    pub fn entries(&self) -> Vec<Entry> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Writes the session: `header`'s lines first, each after `# `, then every entry.
    pub fn write(&self, out: &mut impl Write, header: &[String]) -> io::Result<()> {
        for line in header {
            writeln!(out, "# {line}")?;
        }
        for entry in self.entries() {
            writeln!(out, "{entry}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Manual(Mutex<Duration>);

    impl Clock for Manual {
        fn now(&self) -> Duration {
            *self.0.lock().unwrap()
        }
    }

    #[test]
    fn bytes_are_escaped_and_read_back() {
        assert_eq!(escape(b"$J=G91 X1 F600"), "$J=G91 X1 F600");
        assert_eq!(
            (escape(&[0x85]), escape(&[0x18]), escape(b"a\\b")),
            ("\\x85".into(), "\\x18".into(), "a\\\\b".into())
        );
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(unescape(&escape(&all)), Some(all));
        for broken in ["\\", "\\x8", "\\xg0", "\\q", "a\\x+f"] {
            assert_eq!(unescape(broken), None, "{broken}");
        }
    }

    #[test]
    fn a_session_is_written_and_read_back() {
        let clock = Arc::new(Manual(Mutex::new(Duration::ZERO)));
        let rec = Recorder::new(clock.clone());
        let at = |micros: u64| *clock.0.lock().unwrap() = Duration::from_micros(micros);
        at(12_345);
        rec.add(
            'a',
            Mark::Received,
            b"GrblHAL 1.1f ['$' or '$HELP' for help]",
        );
        at(20_001);
        rec.add('a', Mark::Sent, b"");
        at(1_250_000);
        rec.add('b', Mark::RealTime, &[0x85]);
        at(123_456_789_012);
        rec.note('a', "jog: 0x85 sent\nagain");
        let mut out = Vec::new();
        rec.write(&mut out, &["grbl-probe".into()]).unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "# grbl-probe");
        assert_eq!(
            lines[1],
            "     0.012345 a < GrblHAL 1.1f ['$' or '$HELP' for help]"
        );
        assert_eq!(lines[2], "     0.020001 a >");
        assert_eq!(lines[3], "     1.250000 b * \\x85");
        assert_eq!(lines[4], "123456.789012 a # jog: 0x85 sent\\x0aagain");
        let back: Vec<Entry> = lines.iter().filter_map(|l| Entry::parse(l)).collect();
        assert_eq!(back, rec.entries());
        assert_eq!(Entry::parse("     1.25 a < x"), None);
        assert_eq!(Entry::parse("     1.250000 a ? x"), None);
    }

    // The words in these lines are the tests' own, not grblHAL's.
    #[test]
    fn grblhals_words_are_left_out_of_its_tables_lines() {
        let clean = |l: &str| String::from_utf8(clean(l.as_bytes()).into_owned()).unwrap();
        assert_eq!(
            clean("[SETTING:10|1|Which reports||1|Here,There,Nowhere|||0|1]"),
            "[SETTING:10|1|~||1|~|||0|1]"
        );
        assert_eq!(
            clean("[SETTING:110|21|A fast rate|mm/min|6|#####0.000|-1.5|100|1|0]"),
            "[SETTING:110|21|~|mm/min|6|#####0.000|-1.5|100|1|0]"
        );
        assert_eq!(
            clean("[ALARMCODE:9||Words. More words.]"),
            "[ALARMCODE:9||~]"
        );
        assert_eq!(
            clean("[ERRORCODE:15|Short|Long words]"),
            "[ERRORCODE:15|~|~]"
        );
        // Past ASCII is words too, and a line cut short is cleaned as far as it goes.
        assert_eq!(clean("[ERRORCODE:2||\u{b5}]"), "[ERRORCODE:2||~]");
        assert_eq!(clean("[SETTING:1|2|Cut sh"), "[SETTING:1|2|~");
        for kept in [
            "[MSG:A message]",
            "[VER:1.1f.20261215:]",
            "[SETTING:]",
            "$10=511",
            "ok",
            "",
        ] {
            assert_eq!(clean(kept), kept);
        }
    }

    #[test]
    fn only_a_line_received_is_cleaned() {
        let rec = Recorder::new(Arc::new(Manual(Mutex::new(Duration::ZERO))));
        let line = "[ALARMCODE:1||Words of an alarm]";
        rec.add('a', Mark::Received, line.as_bytes());
        rec.add('a', Mark::Sent, line.as_bytes());
        rec.note('a', line);
        let texts: Vec<String> = rec.entries().into_iter().map(|e| e.text).collect();
        assert_eq!(texts, ["[ALARMCODE:1||~]", line, line]);
    }

    #[test]
    fn a_session_written_before_is_cleaned_and_noted() {
        let old = [
            "# a header",
            "#   and more",
            "     0.000100 a < [SETTING:1|2|A name|ms|0|###0|||0|1]",
            "     0.000200 a > $ES",
            "     0.000300 a < [ERRORCODE:3||\\xb5s]",
            "     0.000400 a # found: [ERRORCODE:3||the probe's own]",
            "     0.000500 a < [MSG:Kept]",
            "",
        ]
        .join("\n");
        let new = clean_session(&old);
        let cleaned = format!("# {CLEANED}");
        assert_eq!(
            new.lines().collect::<Vec<_>>(),
            [
                "# a header",
                "#   and more",
                cleaned.as_str(),
                "     0.000100 a < [SETTING:1|2|~|ms|0|###0|||0|1]",
                "     0.000200 a > $ES",
                "     0.000300 a < [ERRORCODE:3||~]",
                "     0.000400 a # found: [ERRORCODE:3||the probe's own]",
                "     0.000500 a < [MSG:Kept]",
            ]
        );
        assert!(new.ends_with("[MSG:Kept]\n"));
        assert_eq!(clean_session(&new), new);
    }

    #[test]
    fn utc_dates() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_797_897_600 + 3_661), "2026-12-22T01:01:01Z");
    }
}
