//! Logging (ADR-0015), on `tracing`: readable lines to standard error and to a file in the
//! data root, `logs\tetera-server.log`, the previous run's kept beside it as
//! `tetera-server.previous.log`; and, once P1.18 fills it, the ring the `logs` Thing reads,
//! through the layer [`Logs`](tetera_api_system::Logs) gives. Each is filtered as the
//! configuration's `[log] filter` says, or `RUST_LOG` over it. Their times come from the
//! clock, in UTC.
//!
//! A run's log entries come through [`TracingLog`], with their job and workflow. Each
//! action's invocation keeps its own log too, as teta-wot's layer copies what is logged
//! while it runs, at INFO and over, whatever the filter says: so a run's progress lines,
//! its job and its outputs reach its invocation's log, which its client reads.

use std::fmt;
use std::fs::File;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tetera_ext_api::core::{Clock, Error, Result};
use tetera_ext_api::workflow::{Level, Log, LogEntry};
use tracing::Subscriber;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{EnvFilter, Layer, Registry};

/// The log file's name, in the data root's `logs`.
pub const FILE: &str = "tetera-server.log";

/// The previous run's log file, beside it.
pub const PREVIOUS: &str = "tetera-server.previous.log";

/// A layer of the server's subscriber.
pub type BoxedLayer = Box<dyn Layer<Registry> + Send + Sync>;

/// The filter's directives: `RUST_LOG`'s, when it is set and not empty, else the
/// configuration's.
pub fn directives(configured: &str, rust_log: Option<&str>) -> String {
    match rust_log.map(str::trim) {
        Some(set) if !set.is_empty() => set.to_owned(),
        _ => configured.to_owned(),
    }
}

/// The log file in `folder`, made if it isn't there, with the previous run's moved aside
/// to [`PREVIOUS`]: its path, and the file, open for writing.
pub fn open_file(folder: &Path) -> Result<(PathBuf, File)> {
    let failed = |what: &str, path: &Path, e: std::io::Error| {
        Error::internal(format!("the log {what} {}: {e}", path.display()))
    };
    std::fs::create_dir_all(folder).map_err(|e| failed("folder can't be made:", folder, e))?;
    let path = folder.join(FILE);
    if path.is_file() {
        let previous = folder.join(PREVIOUS);
        std::fs::rename(&path, &previous)
            .map_err(|e| failed("file can't be moved aside:", &path, e))?;
    }
    let file = File::create(&path).map_err(|e| failed("file can't be made:", &path, e))?;
    Ok((path, file))
}

/// The subscriber: readable lines to standard error, to `file` if it is given, and to
/// `extra` if it is given, each filtered by `directives`, their times from `clock`; and
/// teta-wot's invocation logs, filtered by their own level, INFO.
pub fn subscriber(
    directives: &str,
    clock: Arc<dyn Clock>,
    file: Option<File>,
    extra: Option<BoxedLayer>,
) -> Result<impl Subscriber + Send + Sync> {
    let filter = || {
        EnvFilter::try_new(directives).map_err(|e| {
            Error::invalid_argument(format!("the log filter `{directives}` won't do: {e}"))
        })
    };
    let mut layers: Vec<BoxedLayer> = Vec::new();
    let stderr = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_timer(ClockTime(clock.clone()));
    layers.push(Box::new(stderr.with_filter(filter()?)));
    if let Some(file) = file {
        let lines = tracing_subscriber::fmt::layer()
            .with_writer(Arc::new(file))
            .with_ansi(false)
            .with_timer(ClockTime(clock));
        layers.push(Box::new(lines.with_filter(filter()?)));
    }
    if let Some(extra) = extra {
        layers.push(Box::new(extra.with_filter(filter()?)));
    }
    // Outside the filter: an invocation's log has what its run logged, whatever the
    // server's own log keeps.
    layers.push(Box::new(teta_wot::logging::invocation_log_layer(false)));
    Ok(tracing_subscriber::registry().with(layers))
}

/// Starts logging for the whole process, as [`subscriber`] gives it.
pub fn init(
    directives: &str,
    clock: Arc<dyn Clock>,
    file: Option<File>,
    extra: Option<BoxedLayer>,
) -> Result<()> {
    let subscriber = subscriber(directives, clock, file, extra)?;
    tracing::subscriber::set_global_default(subscriber)
        .map_err(|e| Error::internal(format!("logging won't start: {e}")))
}

/// A log line's time: the clock's, in UTC, as RFC 3339.
struct ClockTime(Arc<dyn Clock>);

impl FormatTime for ClockTime {
    fn format_time(&self, w: &mut Writer<'_>) -> fmt::Result {
        write!(w, "{}", self.0.utc())
    }
}

/// Where runs' log entries go: the server's log, through `tracing`, as records of the
/// target `tetera::run`, with their job and workflow.
#[derive(Debug, Default)]
pub struct TracingLog;

impl Log for TracingLog {
    fn log(&self, entry: LogEntry) {
        let LogEntry {
            level,
            job,
            workflow,
            message,
            ..
        } = entry;
        match level {
            Level::Debug => tracing::debug!(target: "tetera::run", %job, workflow, "{message}"),
            Level::Info => tracing::info!(target: "tetera::run", %job, workflow, "{message}"),
            Level::Warn => tracing::warn!(target: "tetera::run", %job, workflow, "{message}"),
            Level::Error => tracing::error!(target: "tetera::run", %job, workflow, "{message}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::{Id, ManualClock, Timestamp};

    /// A folder of the test's own, removed when it drops.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("tetera-logging-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn rust_log_is_read_over_the_configuration() {
        assert_eq!(directives("info", None), "info");
        assert_eq!(directives("info", Some("  ")), "info");
        assert_eq!(directives("info", Some("tetera=debug")), "tetera=debug");
    }

    #[test]
    fn each_run_has_a_file_of_its_own_and_the_previous_one_is_kept() {
        let scratch = Scratch::new("files");
        let folder = scratch.0.join("logs");
        let (path, file) = open_file(&folder).unwrap();
        assert_eq!(path, folder.join(FILE));
        drop(file);
        std::fs::write(&path, "the first run\n").unwrap();
        let (again, _file) = open_file(&folder).unwrap();
        assert_eq!(again, path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
        let previous = std::fs::read_to_string(folder.join(PREVIOUS)).unwrap();
        assert_eq!(previous, "the first run\n");
    }

    #[test]
    fn records_go_to_the_file_filtered_with_the_clocks_time() {
        let scratch = Scratch::new("records");
        let (path, file) = open_file(&scratch.0).unwrap();
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let subscriber = subscriber("info", clock.clone(), Some(file), None).unwrap();
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(kind = "sim-camera", "a device was made");
            tracing::debug!("filtered out");
            TracingLog.log(LogEntry {
                at: Timestamp::default(),
                level: Level::Warn,
                job: Id::new(),
                workflow: "capture".to_owned(),
                message: "the stage is far".to_owned(),
            });
        });
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        let at = clock.utc().to_string();
        assert!(lines[0].starts_with(&at), "{text}");
        assert!(lines[0].contains("INFO"), "{text}");
        assert!(
            lines[0].contains("a device was made kind=\"sim-camera\""),
            "{text}"
        );
        assert!(
            lines[1].contains("WARN tetera::run: the stage is far"),
            "{text}"
        );
        assert!(lines[1].contains("workflow=\"capture\""), "{text}");
        assert!(!text.contains('\u{1b}'), "no colours in a file: {text}");
    }

    #[test]
    fn a_runs_entries_reach_its_invocations_log_whatever_the_filter_says() {
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let subscriber = subscriber("off", clock, None, None).unwrap();
        let invocation = Id::<()>::new().uuid();
        let log = teta_wot::logs::LogBuffer::register(invocation);
        let job = Id::new();
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("outside any invocation");
            // As teta-wot runs each action.
            let span = tracing::info_span!("invocation", invocation_id = %invocation);
            let _running = span.enter();
            TracingLog.log(LogEntry {
                at: Timestamp::default(),
                level: Level::Info,
                job,
                workflow: "capture".to_owned(),
                message: "moved to the first point".to_owned(),
            });
            tracing::debug!("below the invocation's level");
        });
        let records = log.records();
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0].levelname, "INFO");
        let message = &records[0].message;
        assert!(message.starts_with("moved to the first point"), "{message}");
        assert!(message.contains(&format!("job={job}")), "{message}");
        assert!(message.ends_with(" workflow=capture"), "{message}");
    }

    #[test]
    fn a_filter_that_wont_do_is_refused() {
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let e = subscriber("tetera=loud", clock, None, None).err().unwrap();
        assert!(e.message().contains("tetera=loud"), "{e}");
    }
}
