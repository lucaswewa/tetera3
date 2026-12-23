//! [`Logs`]: the server's log as the `logs` Thing reads it, the file the server writes and
//! the ring of the newest records, and the `tracing` layer that fills the ring. The layer is
//! Tetera's `RecordLayer` (its `tetera-log`), each record credited to the invocation it was
//! logged in, as microscope's log layer credited it (its ADR-0008).
//!
//! - **Each event is one record,** its message, its other fields as text, its level and its
//!   target, at the time its clock says.
//! - **A record logged in an action's invocation** carries the invocation's ID, and, once
//!   the server has [attached](Logs::attach) its invocations, the Thing and the action.
//! - **Followers** get each record as it is kept, from a channel of their own, as the `logs`
//!   Thing passes them on as its `record` event. One that falls behind misses records, which
//!   the ring still has; one that is dropped is let go.
//! - **Nothing it does logs,** so it never waits on itself. What passing a record on logs
//!   (teta-wot warns of a subscriber whose buffer is full) is kept, but [`quietly`] keeps it
//!   from being passed on again, which would pass on a warning of each warning.

use crate::ring::{LogEntry, LogLevel, LogRecord, LogRing, RING_CAPACITY};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, Weak};
use teta_wot::{InvocationManager, InvocationScope};
use tetera_core::{Clock, SystemClock};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::Context;
use tracing_subscriber::{Layer, Registry};

/// How many records a follower's channel holds before it misses some.
pub const FOLLOW_BUFFER: usize = 1_024;

thread_local! {
    /// Whether this thread is passing a record on, so that what it logs meanwhile isn't.
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// Runs `pass` with what this thread logs meanwhile kept in the ring but passed to no
/// follower: for passing a record on, whose own warnings would otherwise be passed on in
/// turn, without end.
pub(crate) fn quietly<R>(pass: impl FnOnce() -> R) -> R {
    let was = QUIET.with(|quiet| quiet.replace(true));
    let passed = pass();
    QUIET.with(|quiet| quiet.set(was));
    passed
}

/// What the log, its layer and its followers share.
struct Shared {
    /// The file the server writes its records to, if it does.
    file: Option<PathBuf>,
    /// The newest records.
    ring: LogRing,
    /// What times each record.
    clock: Arc<dyn Clock>,
    /// The invocations of each server that has attached them, which name each record's
    /// Thing and action: one, but in a test that serves several.
    invocations: RwLock<Vec<Weak<InvocationManager>>>,
    /// Who follows the records as they are kept.
    followers: Mutex<Vec<SyncSender<LogEntry>>>,
}

/// The server's log, as the `logs` Thing reads it: the file the server writes, and a ring
/// of the newest records, which its [`layer`](Logs::layer) fills. Clones share them.
///
/// ```
/// use tetera_api_system::Logs;
/// use tracing_subscriber::layer::SubscriberExt;
///
/// let logs = Logs::new(None);
/// let subscriber = tracing_subscriber::registry().with(logs.layer());
/// tracing::subscriber::with_default(subscriber, || tracing::warn!(objective = "10x", "slow"));
/// let entry = &logs.ring().snapshot()[0];
/// assert_eq!((entry.seq, entry.record.message.as_str()), (1, "slow"));
/// assert_eq!(entry.record.fields["objective"], "10x");
/// ```
#[derive(Clone)]
pub struct Logs {
    shared: Arc<Shared>,
}

impl Logs {
    /// The log of a server that writes its records to `file`, if it writes them to one:
    /// [`RING_CAPACITY`] records kept, timed by the system's clock.
    pub fn new(file: Option<PathBuf>) -> Self {
        Self::keeping(file, Arc::new(SystemClock::new()), RING_CAPACITY)
    }

    /// The same, `capacity` records kept, and at least one, timed by `clock`.
    pub fn keeping(file: Option<PathBuf>, clock: Arc<dyn Clock>, capacity: usize) -> Self {
        Self {
            shared: Arc::new(Shared {
                file,
                ring: LogRing::new(capacity),
                clock,
                invocations: RwLock::new(Vec::new()),
                followers: Mutex::new(Vec::new()),
            }),
        }
    }

    /// The file the server writes its records to, if it writes them to one.
    pub fn file(&self) -> Option<&Path> {
        self.shared.file.as_deref()
    }

    /// The layer that keeps the records for the `logs` Thing, for the server to add to its
    /// subscriber. Each layer it gives keeps them in the same ring.
    pub fn layer(&self) -> Option<Box<dyn Layer<Registry> + Send + Sync>> {
        Some(Box::new(RecordLayer {
            shared: self.shared.clone(),
        }))
    }

    /// Names the Thing and the action of each record logged from now on in one of
    /// `invocations`, a server's: teta-wot's `ThingServer::runtime().invocations()` gives
    /// them once the server is built. They are kept while the server keeps them.
    pub fn attach(&self, invocations: &Arc<InvocationManager>) {
        let mut known = (self.shared.invocations.write()).unwrap_or_else(PoisonError::into_inner);
        known.retain(|kept| kept.strong_count() > 0);
        known.push(Arc::downgrade(invocations));
    }

    /// Whether a server's invocations are attached, and kept.
    pub fn is_attached(&self) -> bool {
        let known = (self.shared.invocations.read()).unwrap_or_else(PoisonError::into_inner);
        known.iter().any(|kept| kept.strong_count() > 0)
    }

    /// The newest records.
    pub fn ring(&self) -> &LogRing {
        &self.shared.ring
    }

    /// Each record kept from now on, as it is kept, but those [`quietly`] logs: at most
    /// [`FOLLOW_BUFFER`] of them waiting, and those after missed until some are taken.
    /// Dropping it lets it go.
    pub fn follow(&self) -> Receiver<LogEntry> {
        let (follower, followed) = sync_channel(FOLLOW_BUFFER);
        self.followers().push(follower);
        followed
    }

    /// Keeps `record`, and passes it to its followers unless it was logged `quietly`.
    fn keep(&self, record: LogRecord) -> LogEntry {
        let entry = self.shared.ring.push(record);
        if !QUIET.with(Cell::get) {
            self.followers()
                .retain(|follower| match follower.try_send(entry.clone()) {
                    Ok(()) | Err(TrySendError::Full(_)) => true,
                    Err(TrySendError::Disconnected(_)) => false,
                });
        }
        entry
    }

    fn followers(&self) -> MutexGuard<'_, Vec<SyncSender<LogEntry>>> {
        (self.shared.followers.lock()).unwrap_or_else(PoisonError::into_inner)
    }

    /// The record `event` makes, now, in the invocation it was logged in.
    fn record(&self, event: &Event<'_>) -> LogRecord {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let meta = event.metadata();
        let mut record = LogRecord::new(
            self.shared.clock.utc(),
            LogLevel::of(meta.level()),
            meta.target(),
            fields.message,
        );
        record.fields = fields.rest;
        if let Some(scope) = InvocationScope::current() {
            let id = scope.id();
            record.invocation = Some(id);
            let known = (self.shared.invocations.read()).unwrap_or_else(PoisonError::into_inner);
            let invocation = (known.iter())
                .filter_map(Weak::upgrade)
                .find_map(|invocations| invocations.get(id));
            if let Some(invocation) = invocation {
                record.thing = Some(invocation.thing().to_owned());
                record.action = Some(invocation.action().to_owned());
            }
        }
        record
    }
}

impl Default for Logs {
    /// The log of a server that writes no file.
    fn default() -> Self {
        Self::new(None)
    }
}

impl fmt::Debug for Logs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Logs")
            .field("file", &self.shared.file)
            .field("ring", &self.shared.ring.info())
            .field("attached", &self.is_attached())
            .finish_non_exhaustive()
    }
}

/// The layer that keeps each event as a record.
struct RecordLayer {
    shared: Arc<Shared>,
}

impl<S: Subscriber> Layer<S> for RecordLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let logs = Logs {
            shared: self.shared.clone(),
        };
        let record = logs.record(event);
        logs.keep(record);
    }
}

/// An event's fields: its message, and the rest as text, by name.
#[derive(Default)]
struct Fields {
    message: String,
    rest: BTreeMap<String, String>,
}

impl Fields {
    fn put(&mut self, field: &Field, value: String) {
        if field.name() == "message" {
            self.message = value;
        } else {
            self.rest.insert(field.name().to_owned(), value);
        }
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.put(field, format!("{value:?}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tetera_core::{ManualClock, UtcTime};
    use tracing_subscriber::layer::SubscriberExt;

    fn logs() -> (Logs, Arc<ManualClock>) {
        let clock = Arc::new(ManualClock::new(UtcTime::from_unix_nanos(1_000_000_000)));
        (Logs::keeping(None, clock.clone(), 100), clock)
    }

    fn capture(logs: &Logs, emit: impl FnOnce()) -> Vec<LogRecord> {
        let subscriber = tracing_subscriber::registry().with(logs.layer());
        tracing::subscriber::with_default(subscriber, emit);
        let records = logs.ring().snapshot();
        records.into_iter().map(|e| e.record).collect()
    }

    #[test]
    fn each_level_becomes_its_record_level() {
        let (logs, _) = logs();
        let records = capture(&logs, || {
            tracing::trace!("t");
            tracing::debug!("d");
            tracing::info!("i");
            tracing::warn!("w");
            tracing::error!("e");
        });
        let levels: Vec<LogLevel> = records.iter().map(|r| r.level).collect();
        assert_eq!(levels, LogLevel::ALL);
    }

    #[test]
    fn messages_fields_and_targets_are_kept_as_text() {
        let (logs, _) = logs();
        let records = capture(&logs, || {
            tracing::info!(target: "tetera::stage", objective = "10x", z_um = 12.5, homed = true, count = 3u32, "moved {} µm", 40);
        });
        let r = &records[0];
        assert_eq!(r.target, "tetera::stage");
        assert_eq!(r.message, "moved 40 µm");
        let fields: Vec<(&str, &str)> = (r.fields.iter())
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            fields,
            [
                ("count", "3"),
                ("homed", "true"),
                ("objective", "10x"),
                ("z_um", "12.5")
            ]
        );
        assert_eq!(r.invocation, None, "it was logged in no invocation");
    }

    #[test]
    fn records_carry_the_time_their_clock_says() {
        let (logs, clock) = logs();
        let records = capture(&logs, || {
            tracing::info!("first");
            clock.advance(Duration::from_millis(1_500));
            tracing::info!("then");
        });
        let times: Vec<i64> = records.iter().map(|r| r.time.unix_nanos()).collect();
        assert_eq!(times, [1_000_000_000, 2_500_000_000]);
    }

    #[test]
    fn a_record_logged_in_an_invocation_carries_its_id() {
        let (logs, _) = logs();
        let scope = InvocationScope::fake();
        let id = scope.id();
        let records = capture(&logs, || {
            scope.run_blocking(|| tracing::info!("in it"));
            tracing::info!("out of it");
        });
        assert_eq!(records[0].invocation, Some(id));
        assert_eq!(records[1].invocation, None);
        assert_eq!(
            records[0].thing, None,
            "no invocations are attached to name it"
        );
    }

    #[test]
    fn followers_get_each_record_kept_and_those_dropped_are_let_go() {
        let (logs, _) = logs();
        let follower = logs.follow();
        let dropped = logs.follow();
        drop(dropped);
        capture(&logs, || {
            tracing::info!("one");
            quietly(|| tracing::warn!("said while passing a record on"));
            tracing::info!("two");
        });
        let got: Vec<(u64, String)> = (follower.try_iter())
            .map(|e| (e.seq, e.record.message))
            .collect();
        assert_eq!(got, [(1, "one".into()), (3, "two".into())]);
        assert_eq!(
            logs.ring().info().held,
            3,
            "the ring keeps what was said quietly"
        );
        assert_eq!(logs.followers().len(), 1, "the dropped follower is kept");
    }

    #[test]
    fn a_follower_that_falls_behind_misses_records_and_holds_up_no_one() {
        let (logs, _) = logs();
        let slow = logs.follow();
        let n = FOLLOW_BUFFER + 10;
        capture(&logs, || {
            for i in 0..n {
                tracing::info!("{i}");
            }
        });
        assert_eq!(slow.try_iter().count(), FOLLOW_BUFFER);
        assert_eq!(logs.ring().info().last_seq, n as u64);
        capture(&logs, || tracing::info!("caught up"));
        let next: Vec<String> = slow.try_iter().map(|e| e.record.message).collect();
        assert_eq!(
            next,
            ["caught up"],
            "once it has caught up, it gets each record"
        );
    }

    #[test]
    fn quietly_restores_what_was_and_logs_are_shared_by_clones() {
        let (logs, _) = logs();
        let clone = logs.clone();
        quietly(|| {
            quietly(|| {});
            assert!(QUIET.with(Cell::get), "the inner one ended the outer");
        });
        assert!(!QUIET.with(Cell::get));
        capture(&clone, || tracing::info!("one"));
        assert_eq!(logs.ring().info().held, 1);
        assert_eq!(logs.file(), None);
        let debug = format!("{logs:?}");
        assert!(debug.contains("attached: false"), "{debug}");
    }
}
