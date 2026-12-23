//! The log's records, and [`LogRing`], the bounded memory that keeps the newest of them for
//! the `logs` Thing to serve, in pages, as a [`LogQuery`] asks. Ported from Tetera's
//! `tetera-core::log`, with the invocation each record was logged in, as microscope's log
//! kept it, and pages that go back from the newest or on from a record already seen.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::str::FromStr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tetera_core::{Error, UtcTime};
use uuid::Uuid;

/// How many records the server's ring keeps: the newest, a few hours of a run at `info`.
pub const RING_CAPACITY: usize = 10_000;

/// How many records a page has, if its query doesn't say.
pub const PAGE: usize = 200;

/// The most records a page has, whatever its query says.
pub const MAX_PAGE: usize = 1_000;

/// How severe a record is, from the least to the most: `tracing`'s levels.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    /// Fine detail, for tracing a problem.
    Trace,
    /// Detail for developers.
    Debug,
    /// What the instrument is doing.
    Info,
    /// Something unexpected that it recovered from.
    Warn,
    /// Something failed.
    Error,
}

impl LogLevel {
    /// Every level, from the least severe.
    pub const ALL: [LogLevel; 5] = [
        Self::Trace,
        Self::Debug,
        Self::Info,
        Self::Warn,
        Self::Error,
    ];

    /// Its name, as it serialises: `trace` to `error`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }

    /// The level of a `tracing` record.
    pub fn of(level: &tracing::Level) -> Self {
        match *level {
            tracing::Level::TRACE => Self::Trace,
            tracing::Level::DEBUG => Self::Debug,
            tracing::Level::INFO => Self::Info,
            tracing::Level::WARN => Self::Warn,
            tracing::Level::ERROR => Self::Error,
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

impl FromStr for LogLevel {
    type Err = Error;

    /// The level named `s`, whatever its case; `warning` is `warn`, as Python names it.
    fn from_str(s: &str) -> Result<Self, Error> {
        if s.eq_ignore_ascii_case("warning") {
            return Ok(Self::Warn);
        }
        Self::ALL
            .into_iter()
            .find(|level| level.name().eq_ignore_ascii_case(s))
            .ok_or_else(|| {
                Error::invalid_argument(format!(
                    "`{s}` isn't a log level: trace, debug, info, warn or error"
                ))
            })
    }
}

/// One log record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LogRecord {
    /// When it was recorded.
    pub time: UtcTime,
    /// How severe it is.
    pub level: LogLevel,
    /// Where it came from: a module path, such as `tetera_sim_camera::camera`.
    pub target: String,
    /// What it says.
    pub message: String,
    /// Its other fields, by name, as text.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, String>,
    /// The invocation of an action it was logged in, if it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation: Option<Uuid>,
    /// The Thing whose action that was, if it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thing: Option<String>,
    /// The action, if it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

impl LogRecord {
    /// A record of `message`, at `level`, from `target`, at `time`, with no other fields
    /// and in no invocation.
    pub fn new(
        time: UtcTime,
        level: LogLevel,
        target: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            time,
            level,
            target: target.into(),
            message: message.into(),
            fields: BTreeMap::new(),
            invocation: None,
            thing: None,
            action: None,
        }
    }
}

/// A record in the ring, with its sequence number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LogEntry {
    /// Its place in the order of records: 1 for the first, one more for each after.
    pub seq: u64,
    /// The record.
    #[serde(flatten)]
    pub record: LogRecord,
}

/// What the ring holds, and has held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RingInfo {
    /// How many records it holds at most: the newest.
    pub capacity: usize,
    /// How many it holds.
    pub held: usize,
    /// How many it has let go, to keep the newest.
    pub dropped: u64,
    /// The newest record's sequence number, or 0 before the first.
    pub last_seq: u64,
}

/// The newest records, up to a capacity. When full, a new record pushes out the oldest,
/// and the count of records pushed out goes up. Safe to share between threads.
#[derive(Debug)]
pub struct LogRing {
    inner: Mutex<Ring>,
}

#[derive(Debug)]
struct Ring {
    entries: VecDeque<LogEntry>,
    capacity: usize,
    last_seq: u64,
    dropped: u64,
}

impl LogRing {
    /// An empty ring that holds up to `capacity` records, and at least one.
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            inner: Mutex::new(Ring {
                entries: VecDeque::with_capacity(capacity.min(1_024)),
                capacity,
                last_seq: 0,
                dropped: 0,
            }),
        }
    }

    /// The ring, even if a thread panicked while holding it: a log must outlive a panic.
    fn lock(&self) -> MutexGuard<'_, Ring> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds `record`, pushing out the oldest if the ring is full: the entry it is kept as.
    pub fn push(&self, record: LogRecord) -> LogEntry {
        let mut ring = self.lock();
        if ring.entries.len() == ring.capacity {
            ring.entries.pop_front();
            ring.dropped += 1;
        }
        ring.last_seq += 1;
        let entry = LogEntry {
            seq: ring.last_seq,
            record,
        };
        ring.entries.push_back(entry.clone());
        entry
    }

    /// What it holds, and has held.
    pub fn info(&self) -> RingInfo {
        let ring = self.lock();
        RingInfo {
            capacity: ring.capacity,
            held: ring.entries.len(),
            dropped: ring.dropped,
            last_seq: ring.last_seq,
        }
    }

    /// Every record it holds, oldest first.
    pub fn snapshot(&self) -> Vec<LogEntry> {
        self.lock().entries.iter().cloned().collect()
    }

    /// The records after sequence number `seq`, oldest first: what a tail hasn't seen yet.
    pub fn since(&self, seq: u64) -> Vec<LogEntry> {
        let ring = self.lock();
        let first = ring.entries.partition_point(|e| e.seq <= seq);
        ring.entries.range(first..).cloned().collect()
    }

    /// The page of its records `query` asks for.
    pub fn page(&self, query: &LogQuery) -> LogPage {
        let ring = self.lock();
        let entries = &ring.entries;
        let from = query
            .after
            .map_or(0, |after| entries.partition_point(|e| e.seq <= after));
        let to = query.before.map_or(entries.len(), |before| {
            entries.partition_point(|e| e.seq < before)
        });
        let within = entries.range(from..to.max(from));
        let limit = query.limit();
        let (mut found, more) = if query.after.is_some() {
            // On from what was seen: the oldest that match.
            let mut matching = within.filter(|e| query.matches(&e.record));
            let found: Vec<LogEntry> = matching.by_ref().take(limit).cloned().collect();
            (found, matching.next().is_some())
        } else {
            // Back from the newest, or from `before`: the newest that match.
            let mut matching = within.rev().filter(|e| query.matches(&e.record));
            let found: Vec<LogEntry> = matching.by_ref().take(limit).cloned().collect();
            (found, matching.next().is_some())
        };
        if query.after.is_none() {
            found.reverse();
        }
        LogPage {
            entries: found,
            more,
            last_seq: ring.last_seq,
        }
    }
}

/// What a page of the log asks for: each part left out matches every record.
///
/// A page goes back from the newest record, or from `before`, and gives the newest that
/// match; with `after`, it goes on from a record already seen, and gives the oldest that
/// match after it, as a client that follows the log asks. Either way its records are oldest
/// first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LogQuery {
    /// The least severe level wanted: this one and those above it.
    pub level: Option<LogLevel>,
    /// A target, as a module path: the records from it and from the modules inside it.
    pub target: Option<String>,
    /// Text the message, or a field's name or value, holds, whatever its case.
    pub text: Option<String>,
    /// The records of this invocation alone.
    pub invocation: Option<Uuid>,
    /// The earliest time wanted.
    pub since: Option<UtcTime>,
    /// The latest time wanted.
    pub until: Option<UtcTime>,
    /// Records before this sequence number alone: the next page back.
    pub before: Option<u64>,
    /// Records after this sequence number alone: the next page on.
    pub after: Option<u64>,
    /// The most records wanted: 200 if not given, and at most 1000.
    #[schemars(range(max = 1000))]
    pub limit: Option<usize>,
}

impl LogQuery {
    /// The most records a page it asks for has.
    pub fn limit(&self) -> usize {
        self.limit.unwrap_or(PAGE).min(MAX_PAGE)
    }

    /// Whether `record` is one it asks for, as its level, target, text, invocation and
    /// times say; `before` and `after` are the page's, not the record's.
    pub fn matches(&self, record: &LogRecord) -> bool {
        let target = |wanted: &String| {
            record.target == *wanted
                || record
                    .target
                    .strip_prefix(wanted.as_str())
                    .is_some_and(|rest| rest.starts_with("::"))
        };
        let text = |wanted: &String| {
            let wanted = wanted.to_lowercase();
            record.message.to_lowercase().contains(&wanted)
                || record.fields.iter().any(|(k, v)| {
                    k.to_lowercase().contains(&wanted) || v.to_lowercase().contains(&wanted)
                })
        };
        self.level.is_none_or(|l| record.level >= l)
            && self.target.as_ref().is_none_or(target)
            && self.text.as_ref().is_none_or(text)
            && self
                .invocation
                .is_none_or(|id| record.invocation == Some(id))
            && self.since.is_none_or(|t| record.time >= t)
            && self.until.is_none_or(|t| record.time <= t)
    }
}

/// A page of the log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LogPage {
    /// Its records, oldest first.
    pub entries: Vec<LogEntry>,
    /// Whether more match beyond it: older ones going back, newer ones going on.
    pub more: bool,
    /// The newest record's sequence number when it was read, to follow the log from.
    pub last_seq: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(message: &str) -> LogRecord {
        LogRecord::new(UtcTime::UNIX_EPOCH, LogLevel::Info, "test", message)
    }

    fn messages(entries: &[LogEntry]) -> Vec<&str> {
        entries.iter().map(|e| e.record.message.as_str()).collect()
    }

    #[test]
    fn levels_order_by_severity_and_read_their_names() {
        assert!(LogLevel::ALL.windows(2).all(|w| w[0] < w[1]));
        for level in LogLevel::ALL {
            assert_eq!(level.name().parse::<LogLevel>().unwrap(), level);
            assert_eq!(
                serde_json::to_string(&level).unwrap(),
                format!("\"{level}\"")
            );
        }
        assert_eq!("WARN".parse::<LogLevel>().unwrap(), LogLevel::Warn);
        assert_eq!("warning".parse::<LogLevel>().unwrap(), LogLevel::Warn);
        assert_eq!(
            format!("[{:<8}]", LogLevel::Info),
            "[info    ]",
            "width and alignment are honoured"
        );
        let err = "fatal".parse::<LogLevel>().unwrap_err();
        assert_eq!(err.kind(), tetera_core::ErrorKind::InvalidArgument);
        assert_eq!(LogLevel::of(&tracing::Level::WARN), LogLevel::Warn);
    }

    #[test]
    fn entries_serialise_flat_without_empty_fields() {
        let mut entry = LogEntry {
            seq: 7,
            record: record("hello"),
        };
        assert_eq!(
            serde_json::to_string(&entry).unwrap(),
            r#"{"seq":7,"time":"1970-01-01T00:00:00Z","level":"info","target":"test","message":"hello"}"#
        );
        entry.record.fields.insert("objective".into(), "10x".into());
        entry.record.invocation = Some(Uuid::nil());
        entry.record.thing = Some("stage".into());
        entry.record.action = Some("move_absolute".into());
        let json = serde_json::to_string(&entry).unwrap();
        assert!(
            json.contains(r#""invocation":"00000000-0000-0000-0000-000000000000","thing":"stage""#),
            "{json}"
        );
        let back: LogEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back, entry);
    }

    #[test]
    fn a_full_ring_pushes_out_its_oldest_and_counts_them() {
        let ring = LogRing::new(3);
        assert_eq!(ring.info().last_seq, 0);
        for m in ["a", "b", "c", "d", "e"] {
            ring.push(record(m));
        }
        assert_eq!(messages(&ring.snapshot()), ["c", "d", "e"]);
        assert_eq!(
            ring.info(),
            RingInfo {
                capacity: 3,
                held: 3,
                dropped: 2,
                last_seq: 5
            }
        );
    }

    #[test]
    fn a_tail_gets_only_what_it_hasnt_seen() {
        let ring = LogRing::new(10);
        let first = ring.push(record("a"));
        ring.push(record("b"));
        ring.push(record("c"));
        assert_eq!(first.seq, 1);
        assert_eq!(messages(&ring.since(1)), ["b", "c"]);
        assert_eq!(messages(&ring.since(0)), ["a", "b", "c"]);
        assert!(ring.since(3).is_empty());
        let small = LogRing::new(2);
        for m in ["a", "b", "c", "d"] {
            small.push(record(m));
        }
        assert_eq!(
            messages(&small.since(1)),
            ["c", "d"],
            "a tail that fell behind gets what's left"
        );
    }

    #[test]
    fn a_ring_holds_at_least_one_record() {
        let ring = LogRing::new(0);
        ring.push(record("a"));
        ring.push(record("b"));
        assert_eq!(messages(&ring.snapshot()), ["b"]);
    }

    #[test]
    fn many_threads_push_without_losing_count() {
        let ring = LogRing::new(100);
        std::thread::scope(|s| {
            for t in 0..8 {
                let ring = &ring;
                s.spawn(move || {
                    for i in 0..1_000 {
                        ring.push(record(&format!("{t}:{i}")));
                    }
                });
            }
        });
        let entries = ring.snapshot();
        let info = ring.info();
        assert_eq!(
            (entries.len(), info.dropped, info.last_seq),
            (100, 7_900, 8_000)
        );
        assert!(entries.windows(2).all(|w| w[1].seq == w[0].seq + 1));
    }

    #[test]
    fn a_panic_while_logging_doesnt_stop_the_log() {
        let ring = LogRing::new(4);
        let _ = std::thread::scope(|s| {
            s.spawn(|| {
                let _guard = ring.inner.lock().unwrap();
                panic!("a thread dies holding the ring");
            })
            .join()
        });
        ring.push(record("after"));
        assert_eq!(messages(&ring.snapshot()), ["after"]);
    }
}

#[cfg(test)]
mod query_tests {
    use super::*;

    fn record(level: LogLevel, target: &str, message: &str, secs: i64) -> LogRecord {
        let mut record = LogRecord::new(
            UtcTime::from_unix_nanos(secs * 1_000_000_000),
            level,
            target,
            message,
        );
        record.fields.insert("objective".into(), "10x".into());
        record
    }

    fn ring() -> LogRing {
        let ring = LogRing::new(10);
        let mut scan = record(LogLevel::Info, "tetera_api::scan", "a scan began", 2);
        scan.invocation = Some(Uuid::from_u128(1));
        ring.push(record(
            LogLevel::Debug,
            "tetera_sim::camera",
            "a frame rendered",
            1,
        ));
        ring.push(scan);
        ring.push(record(
            LogLevel::Warn,
            "tetera_api",
            "the stage was slow",
            3,
        ));
        ring.push(record(LogLevel::Error, "tetera_apix", "Disk FULL", 4));
        ring.push(record(
            LogLevel::Error,
            "tetera_api::scan::engine",
            "lost the camera",
            5,
        ));
        ring
    }

    fn seqs(q: &LogQuery) -> Vec<u64> {
        ring().page(q).entries.into_iter().map(|e| e.seq).collect()
    }

    #[test]
    fn a_page_matches_level_target_time_text_and_invocation() {
        assert_eq!(seqs(&LogQuery::default()), [1, 2, 3, 4, 5]);
        let at_least = |l| LogQuery {
            level: Some(l),
            ..LogQuery::default()
        };
        assert_eq!(seqs(&at_least(LogLevel::Warn)), [3, 4, 5]);
        assert_eq!(seqs(&at_least(LogLevel::Error)), [4, 5]);
        // A target and the modules inside it, not a name it begins.
        let target = |t: &str| LogQuery {
            target: Some(t.into()),
            ..LogQuery::default()
        };
        assert_eq!(seqs(&target("tetera_api")), [2, 3, 5]);
        assert_eq!(seqs(&target("tetera_api::scan")), [2, 5]);
        // Between two times, each included.
        let between = LogQuery {
            since: Some(UtcTime::from_unix_nanos(2_000_000_000)),
            until: Some(UtcTime::from_unix_nanos(4_000_000_000)),
            ..LogQuery::default()
        };
        assert_eq!(seqs(&between), [2, 3, 4]);
        // Text, whatever its case, in the message or a field.
        let text = |t: &str| LogQuery {
            text: Some(t.into()),
            ..LogQuery::default()
        };
        assert_eq!(seqs(&text("disk full")), [4]);
        assert_eq!(seqs(&text("SCAN")), [2]);
        assert_eq!(seqs(&text("10X")).len(), 5, "a field's value");
        assert_eq!(seqs(&text("objective")).len(), 5, "a field's name");
        assert!(seqs(&text("nothing")).is_empty());
        let invocation = LogQuery {
            invocation: Some(Uuid::from_u128(1)),
            ..LogQuery::default()
        };
        assert_eq!(seqs(&invocation), [2]);
        // Every part at once.
        let all_parts = LogQuery {
            level: Some(LogLevel::Info),
            target: Some("tetera_api".into()),
            since: Some(UtcTime::from_unix_nanos(3_000_000_000)),
            text: Some("lost".into()),
            limit: Some(5),
            ..LogQuery::default()
        };
        assert_eq!(seqs(&all_parts), [5]);
    }

    #[test]
    fn pages_go_back_from_the_newest_and_on_from_what_was_seen() {
        let ring = ring();
        let page = |q: LogQuery| {
            let page = ring.page(&q);
            let seqs: Vec<u64> = page.entries.iter().map(|e| e.seq).collect();
            (seqs, page.more)
        };
        let back = |before, limit| LogQuery {
            before,
            limit: Some(limit),
            ..LogQuery::default()
        };
        assert_eq!(page(back(None, 2)), (vec![4, 5], true), "the newest first");
        assert_eq!(page(back(Some(4), 2)), (vec![2, 3], true), "then back");
        assert_eq!(page(back(Some(2), 2)), (vec![1], false), "to the oldest");
        assert_eq!(page(back(Some(1), 2)), (vec![], false));
        let on = |after, limit| LogQuery {
            after,
            limit: Some(limit),
            ..LogQuery::default()
        };
        assert_eq!(page(on(Some(0), 2)), (vec![1, 2], true), "the oldest first");
        assert_eq!(page(on(Some(2), 2)), (vec![3, 4], true), "then on");
        assert_eq!(page(on(Some(4), 2)), (vec![5], false), "to the newest");
        assert_eq!(page(on(Some(5), 2)), (vec![], false), "nothing new");
        let between = LogQuery {
            after: Some(1),
            before: Some(5),
            limit: Some(9),
            ..LogQuery::default()
        };
        assert_eq!(page(between), (vec![2, 3, 4], false));
        // A filter pages over what matches alone.
        let warnings = LogQuery {
            level: Some(LogLevel::Warn),
            limit: Some(1),
            before: Some(5),
            ..LogQuery::default()
        };
        assert_eq!(page(warnings), (vec![4], true));
        let none = LogQuery {
            limit: Some(0),
            ..LogQuery::default()
        };
        assert_eq!(page(none), (vec![], true), "more match than none");
        assert_eq!(ring.page(&LogQuery::default()).last_seq, 5);
    }

    #[test]
    fn a_page_is_200_records_unless_asked_and_never_more_than_1000() {
        let ring = LogRing::new(2_000);
        for i in 0..1_500 {
            ring.push(record(LogLevel::Info, "t", &format!("{i}"), i));
        }
        let all = ring.page(&LogQuery::default());
        assert_eq!((all.entries.len(), all.more), (PAGE, true));
        assert_eq!(all.entries.last().unwrap().seq, 1_500, "the newest");
        let asked = LogQuery {
            limit: Some(5_000),
            ..LogQuery::default()
        };
        assert_eq!(ring.page(&asked).entries.len(), MAX_PAGE);
    }

    #[test]
    fn a_query_with_a_key_it_doesnt_know_is_refused() {
        let known: LogQuery = serde_json::from_str(r#"{"level": "warn", "after": 3}"#).unwrap();
        assert_eq!(known.level, Some(LogLevel::Warn));
        assert!(serde_json::from_str::<LogQuery>(r#"{"levle": "warn"}"#).is_err());
    }
}
