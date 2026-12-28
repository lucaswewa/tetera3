//! The session: every exchange with its time, and notes, as plain text, one entry a line;
//! and a session read back, for the parsers' tests and for the [`Player`](crate::Player).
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
//! Ported from P0.06's spike, `spikes/grbl-probe/src/record.rs`, whose sessions this reads
//! as they are. Its times come from a [`Clock`] here, the header's date from the clock's
//! UTC, and a recorder may write each entry as it comes, keeping only the last in memory.
//!
//! **grblHAL's own words are left out,** as the spike left them out (P2.07): each line
//! received is kept as [`clean`] keeps it, and every header says so, with [`CLEANED`].

use std::borrow::Cow;
use std::collections::VecDeque;
use std::fmt::{self, Write as _};
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tetera_core::{Clock, Error, MonoTime, Result, UtcTime};

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// A line sent, `>`.
    Sent,
    /// A real-time byte sent, `*`.
    RealTime,
    /// A line received, `<`.
    Received,
    /// A note, `#`.
    Note,
}

impl Mark {
    const CHARS: [(char, Mark); 4] = [
        ('>', Mark::Sent),
        ('*', Mark::RealTime),
        ('<', Mark::Received),
        ('#', Mark::Note),
    ];

    /// Its character in a session.
    pub fn char(self) -> char {
        Self::CHARS
            .iter()
            .find(|(_, m)| *m == self)
            .map_or('?', |(c, _)| *c)
    }

    /// The mark written `c`, if there is one.
    pub fn of(c: char) -> Option<Mark> {
        Self::CHARS.iter().find(|(m, _)| *m == c).map(|(_, m)| *m)
    }
}

/// One entry of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// When, since the session began, to the µs.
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

    /// The bytes it stands for; None if an escape is broken.
    pub fn bytes(&self) -> Option<Vec<u8>> {
        unescape(&self.text)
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

/// The header's first line: what made the session, and when it began, by the clock's UTC.
fn started_line(utc: UtcTime) -> String {
    format!("tetera-grbl's session, started {utc}")
}

/// The lines grblHAL answers `$ES`, `$EA` and `$EE` with, listing its settings, alarms and
/// errors in its own words.
const TABLES: [&[u8]; 3] = [b"[SETTING:", b"[ALARMCODE:", b"[ERRORCODE:"];

/// A setting's unit, such as `mm/min`: the field of a `[SETTING:…]` line, from 0, that keeps
/// its letters.
const UNIT: usize = 3;

/// The header's line for what [`clean`] does, in every session written.
pub const CLEANED: &str = "~ is grblHAL's own words, left out: the names, descriptions and \
     option labels on its [SETTING:], [ALARMCODE:] and [ERRORCODE:] lines (record::clean)";

/// A received line as a session keeps it.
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

/// A session's text, cleaned: each line it received as [`clean`] keeps it, every other line
/// as it was, and [`CLEANED`] added to the end of the header, if it isn't there yet. A clean
/// session comes back as it was.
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

/// The session being recorded, shared by a link's reader and its writers.
pub struct Recorder {
    clock: Arc<dyn Clock>,
    start: MonoTime,
    utc: UtcTime,
    inner: Mutex<Inner>,
}

struct Inner {
    kept: VecDeque<Entry>,
    /// How many entries to keep in memory.
    keep: usize,
    /// Where each entry is written as it comes, until a write fails.
    out: Option<Box<dyn Write + Send>>,
    /// Why writing stopped, if it did.
    failed: Option<String>,
}

impl fmt::Debug for Recorder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recorder")
            .field("start", &self.start)
            .field("utc", &self.utc)
            .finish_non_exhaustive()
    }
}

impl Recorder {
    fn make(clock: Arc<dyn Clock>, keep: usize, out: Option<Box<dyn Write + Send>>) -> Self {
        let stamp = clock.stamp();
        Self {
            clock,
            start: stamp.mono,
            utc: stamp.utc,
            inner: Mutex::new(Inner {
                kept: VecDeque::new(),
                keep,
                out,
                failed: None,
            }),
        }
    }

    /// A session on `clock`'s time, from now, kept whole in memory: for tests, and for a
    /// session written once it ends, with [`Recorder::write`].
    pub fn new(clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Self::make(clock, usize::MAX, None))
    }

    /// A session that keeps only its last `last` entries in memory, for a link that runs for
    /// days.
    pub fn keeping(clock: Arc<dyn Clock>, last: usize) -> Arc<Self> {
        Arc::new(Self::make(clock, last, None))
    }

    /// A session written to `out` as it goes: its header first, the line saying when it
    /// began and then `header`'s, each after `# `; then each entry as it comes, flushed, so
    /// a crash loses none. It keeps the last `last` entries in memory too. If a write fails,
    /// it stops writing, and [`Recorder::failed`] says why.
    pub fn writing(
        clock: Arc<dyn Clock>,
        mut out: Box<dyn Write + Send>,
        header: &[String],
        last: usize,
    ) -> io::Result<Arc<Self>> {
        let rec = Self::make(clock, last, None);
        for line in rec.header(header) {
            writeln!(out, "# {line}")?;
        }
        out.flush()?;
        lock(&rec.inner).out = Some(out);
        Ok(Arc::new(rec))
    }

    /// A session written to the file at `path`, as [`Recorder::writing`] does, its folder
    /// made if it isn't there.
    pub fn file(
        clock: Arc<dyn Clock>,
        path: &Path,
        header: &[String],
        last: usize,
    ) -> Result<Arc<Self>> {
        let fail = |e: io::Error| {
            let what = format!("couldn't write the session to {}: {e}", path.display());
            Error::internal(what).with_source(e)
        };
        if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(folder).map_err(fail)?;
        }
        let file = std::fs::File::create(path).map_err(fail)?;
        let out = Box::new(io::BufWriter::new(file));
        Self::writing(clock, out, header, last).map_err(fail)
    }

    /// The time now, on the session's clock.
    pub fn now(&self) -> MonoTime {
        self.clock.now()
    }

    /// The session's clock.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// When it began, on its clock.
    pub fn started(&self) -> MonoTime {
        self.start
    }

    /// Its header: the line saying when it began, [`CLEANED`], then `lines`.
    pub fn header(&self, lines: &[String]) -> Vec<String> {
        let mut all = vec![started_line(self.utc), CLEANED.to_string()];
        all.extend(lines.iter().cloned());
        all
    }

    /// Records `bytes` on `link` at the time now, and gives that time; a line received, as
    /// [`clean`] keeps it. The time is read under the lock, so entries are in the order of
    /// their times.
    pub fn add(&self, link: char, mark: Mark, bytes: &[u8]) -> MonoTime {
        let mut inner = lock(&self.inner);
        let now = self.clock.now();
        let since = now.saturating_since(self.start);
        let micros = u64::try_from(since.as_micros()).unwrap_or(u64::MAX);
        let kept = match mark {
            Mark::Received => clean(bytes),
            _ => Cow::Borrowed(bytes),
        };
        let entry = Entry {
            at: Duration::from_micros(micros),
            link,
            mark,
            text: escape(&kept),
        };
        if let Some(out) = inner.out.as_mut() {
            let written = writeln!(out, "{entry}").and_then(|()| out.flush());
            if let Err(e) = written {
                inner.out = None;
                inner.failed = Some(e.to_string());
            }
        }
        if inner.keep > 0 {
            if inner.kept.len() == inner.keep {
                inner.kept.pop_front();
            }
            inner.kept.push_back(entry);
        }
        now
    }

    /// Records a note on `link`, and gives its time.
    pub fn note(&self, link: char, text: &str) -> MonoTime {
        self.add(link, Mark::Note, text.as_bytes())
    }

    /// The entries it keeps, in order.
    pub fn entries(&self) -> Vec<Entry> {
        lock(&self.inner).kept.iter().cloned().collect()
    }

    /// Writes the session as it keeps it: its header, the line saying when it began and then
    /// `header`'s, each after `# `; then every entry kept.
    pub fn write(&self, out: &mut impl Write, header: &[String]) -> io::Result<()> {
        for line in self.header(header) {
            writeln!(out, "# {line}")?;
        }
        for entry in self.entries() {
            writeln!(out, "{entry}")?;
        }
        Ok(())
    }

    /// Why writing the session stopped, if a write failed.
    pub fn failed(&self) -> Option<String> {
        lock(&self.inner).failed.clone()
    }
}

/// A session read back: its header's lines, without their `# `, and its entries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    /// The header, a line each.
    pub header: Vec<String>,
    /// The entries, in order.
    pub entries: Vec<Entry>,
}

impl Session {
    /// Reads a session's text. A line that is neither the header, blank, nor an entry whose
    /// escapes read is refused, naming its number.
    pub fn parse(text: &str) -> Result<Session> {
        let mut session = Session::default();
        for (i, line) in text.lines().enumerate() {
            if let Some(head) = line.strip_prefix('#') {
                session
                    .header
                    .push(head.strip_prefix(' ').unwrap_or(head).into());
                continue;
            }
            if line.trim().is_empty() {
                continue;
            }
            let entry = Entry::parse(line).filter(|e| e.bytes().is_some());
            let Some(entry) = entry else {
                let n = i + 1;
                return Err(Error::invalid_argument(format!(
                    "line {n} of the session isn't an entry: '{line}'"
                )));
            };
            session.entries.push(entry);
        }
        Ok(session)
    }

    /// Reads the session in the file at `path`.
    pub fn read(path: &Path) -> Result<Session> {
        let text = std::fs::read_to_string(path).map_err(|e| {
            let what = format!("couldn't read the session {}: {e}", path.display());
            Error::not_found(what).with_source(e)
        })?;
        Session::parse(&text)
    }

    /// The links it has entries of, in the order they first come.
    pub fn links(&self) -> Vec<char> {
        let mut links = Vec::new();
        for e in &self.entries {
            if !links.contains(&e.link) {
                links.push(e.link);
            }
        }
        links
    }

    /// Each line link `link` received, as text.
    pub fn received(&self, link: char) -> Vec<String> {
        let mine = |e: &&Entry| e.link == link && e.mark == Mark::Received;
        let text = |e: &Entry| String::from_utf8_lossy(&e.bytes().unwrap_or_default()).into();
        self.entries.iter().filter(mine).map(text).collect()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::ManualClock;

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

    fn origin() -> UtcTime {
        "2026-12-25T09:00:00Z".parse().unwrap()
    }

    #[test]
    fn a_session_is_written_and_read_back() {
        let clock = ManualClock::new(origin());
        clock.advance(Duration::from_secs(7));
        let rec = Recorder::new(Arc::new(clock.clone()));
        let at = |micros: u64| {
            clock.advance_to(rec.started().saturating_add(Duration::from_micros(micros)))
        };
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
        let noted = rec.note('a', "jog: 0x85 sent\nagain");
        assert_eq!(noted, clock.now(), "an entry gives its time, on the clock");
        let mut out = Vec::new();
        rec.write(&mut out, &["grbl-probe".into()]).unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "# tetera-grbl's session, started 2026-12-25T09:00:07Z"
        );
        assert_eq!(lines[1], format!("# {CLEANED}"));
        assert_eq!(lines[2], "# grbl-probe");
        assert_eq!(
            lines[3],
            "     0.012345 a < GrblHAL 1.1f ['$' or '$HELP' for help]"
        );
        assert_eq!(lines[4], "     0.020001 a >");
        assert_eq!(lines[5], "     1.250000 b * \\x85");
        assert_eq!(lines[6], "123456.789012 a # jog: 0x85 sent\\x0aagain");
        let back: Vec<Entry> = lines.iter().filter_map(|l| Entry::parse(l)).collect();
        assert_eq!(back, rec.entries());
        assert_eq!(Entry::parse("     1.25 a < x"), None);
        assert_eq!(Entry::parse("     1.250000 a ? x"), None);
        let session = Session::parse(&text).unwrap();
        assert_eq!(session.entries, rec.entries());
        assert_eq!(
            session.header,
            [
                "tetera-grbl's session, started 2026-12-25T09:00:07Z",
                CLEANED,
                "grbl-probe"
            ]
        );
        assert_eq!(session.links(), ['a', 'b']);
        assert_eq!(
            session.received('a'),
            ["GrblHAL 1.1f ['$' or '$HELP' for help]"]
        );
        assert!(session.received('b').is_empty());
    }

    #[test]
    fn times_are_kept_to_the_microsecond_so_a_session_reads_back_as_it_was() {
        let clock = ManualClock::default();
        let rec = Recorder::new(Arc::new(clock.clone()));
        clock.advance(Duration::from_nanos(1_234_567));
        rec.add('a', Mark::Received, b"ok");
        let mut out = Vec::new();
        rec.write(&mut out, &[]).unwrap();
        let back = Session::parse(&String::from_utf8(out).unwrap()).unwrap();
        assert_eq!(back.entries, rec.entries());
        assert_eq!(back.entries[0].at, Duration::from_micros(1_234));
    }

    #[test]
    fn a_line_that_is_no_entry_is_refused_by_its_number() {
        let text = "# a header\n\n     0.000001 a < ok\n     0.000002 a < \\q\n";
        let err = Session::parse(text).unwrap_err();
        assert_eq!(err.kind(), tetera_core::ErrorKind::InvalidArgument);
        assert_eq!(
            err.to_string(),
            "line 4 of the session isn't an entry: '     0.000002 a < \\q'"
        );
        let err = Session::parse("ok\n").unwrap_err();
        assert!(err.to_string().starts_with("line 1 "), "{err}");
    }

    /// A writer that keeps what it is given, and fails once told to.
    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<(Vec<u8>, bool)>>);

    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut s = lock(&self.0);
            if s.1 {
                return Err(io::Error::other("the disk is full"));
            }
            s.0.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_writing_recorder_writes_each_entry_as_it_comes_and_keeps_the_last() {
        let clock = ManualClock::new(origin());
        let out = Shared::default();
        let rec = Recorder::writing(
            Arc::new(clock.clone()),
            Box::new(out.clone()),
            &["the fake".into()],
            2,
        )
        .unwrap();
        let written = || String::from_utf8(lock(&out.0).0.clone()).unwrap();
        assert_eq!(
            written(),
            format!(
                "# tetera-grbl's session, started 2026-12-25T09:00:00Z\n# {CLEANED}\n# the fake\n"
            )
        );
        for text in ["one", "two", "three"] {
            clock.advance(Duration::from_millis(1));
            rec.add('a', Mark::Sent, text.as_bytes());
        }
        assert!(
            written().ends_with("     0.003000 a > three\n"),
            "{}",
            written()
        );
        let kept: Vec<String> = rec.entries().into_iter().map(|e| e.text).collect();
        assert_eq!(kept, ["two", "three"], "the last two");
        lock(&out.0).1 = true;
        rec.add('a', Mark::Sent, b"four");
        assert_eq!(rec.failed().as_deref(), Some("the disk is full"));
        lock(&out.0).1 = false;
        rec.add('a', Mark::Sent, b"five");
        assert!(
            !written().contains("five"),
            "it stops writing once a write fails"
        );
        assert_eq!(rec.entries().last().map(|e| e.text.as_str()), Some("five"));
        let none = Recorder::keeping(Arc::new(clock), 0);
        none.add('a', Mark::Sent, b"gone");
        assert!(none.entries().is_empty());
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
    fn only_a_line_received_is_cleaned_as_it_is_recorded() {
        let rec = Recorder::new(Arc::new(ManualClock::new(origin())));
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
}
