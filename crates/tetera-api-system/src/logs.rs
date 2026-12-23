//! The `logs` Thing: the server's log, from the ring of its newest records, in pages,
//! filtered by level, target, text, invocation and time; each record as it is kept, as its
//! `record` event; and the files the server wrote, this run's and the one before's, to
//! download from `logs/files/{name}` beside it. After Tetera's `logs` Thing, and
//! microscope's log endpoints (its ADR-0008), which served the ring by level and the file
//! as an attachment.

use crate::layer::{Logs, quietly};
use crate::ring::{LogEntry, LogQuery, RingInfo};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::UNIX_EPOCH;
use teta_wot::http::axum::Router;
use teta_wot::http::axum::extract::{Path as UrlPath, State};
use teta_wot::http::axum::http::header;
use teta_wot::http::axum::response::{IntoResponse, Response};
use teta_wot::http::axum::routing::get;
use teta_wot::prelude::{
    Action, Event, EventSpec, FunctionalProperty, Thing, ThingCtx, ThingDefinition,
};
use tetera_api_core::API_PREFIX;
use tetera_api_core::error::Problem;
use tetera_api_core::forward::Forwarder;
use tetera_core::{Error, UtcTime};

/// Where a log file is downloaded from, under [`API_PREFIX`], by its name.
pub const FILES: &str = "/logs/files";

/// Which run a log file is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Run {
    /// This one's, which the server is writing.
    This,
    /// The one before's, which the server moved aside as it started.
    Previous,
}

/// A log file the server wrote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LogFile {
    /// Its name: `tetera-server.log`.
    pub name: String,
    /// Which run's it is.
    pub run: Run,
    /// Its size, in bytes.
    pub bytes: u64,
    /// When it was last written, in UTC, if the disk says.
    pub modified: Option<UtcTime>,
    /// Where it is downloaded from: `/api/v1/logs/files/tetera-server.log`.
    pub href: String,
}

/// The file the run before this one wrote, beside `file`, as the server moves it aside:
/// `tetera-server.log`'s is `tetera-server.previous.log`.
pub fn previous(file: &Path) -> Option<PathBuf> {
    let stem = file.file_stem()?.to_str()?;
    let name = match file.extension().and_then(|e| e.to_str()) {
        Some(extension) => format!("{stem}.previous.{extension}"),
        None => format!("{stem}.previous"),
    };
    Some(file.with_file_name(name))
}

/// The log files there are, this run's first, each with where it is.
pub fn files(logs: &Logs) -> Vec<(PathBuf, LogFile)> {
    let Some(this) = logs.file() else {
        return Vec::new();
    };
    let runs = [
        (Some(this.to_owned()), Run::This),
        (previous(this), Run::Previous),
    ];
    runs.into_iter()
        .filter_map(|(path, run)| {
            let path = path?;
            let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
            let name = path.file_name()?.to_str()?.to_owned();
            let modified = (meta.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_nanos()).ok())
                .map(UtcTime::from_unix_nanos);
            let file = LogFile {
                href: format!("{API_PREFIX}{FILES}/{name}"),
                name,
                run,
                bytes: meta.len(),
                modified,
            };
            Some((path, file))
        })
        .collect()
}

/// The routes the log's files are downloaded from: `logs/files/{name}`, written without the
/// prefix, as a `ThingSet`'s routes are.
pub(crate) fn routes(logs: Logs) -> Router {
    Router::new()
        .route(&format!("{FILES}/{{name}}"), get(download))
        .with_state(logs)
}

/// The log file `name`, as text, to save: `not_found` if it is none of the files there are.
async fn download(State(logs): State<Logs>, UrlPath(name): UrlPath<String>) -> Response {
    let listed = files(&logs);
    let there: Vec<String> = listed.iter().map(|(_, f)| f.name.clone()).collect();
    let Some((path, file)) = listed.into_iter().find(|(_, file)| file.name == name) else {
        return Problem(Error::not_found(format!(
            "there is no log file `{name}`: there are {there:?}"
        )))
        .into_response();
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let disposition = format!("attachment; filename=\"{}\"", file.name);
            let headers = [
                (header::CONTENT_TYPE, "text/plain; charset=utf-8".to_owned()),
                (header::CONTENT_DISPOSITION, disposition),
                (header::CACHE_CONTROL, "no-store".to_owned()),
            ];
            (headers, bytes).into_response()
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Problem(Error::not_found(format!("the log file `{name}` is gone"))).into_response()
        }
        Err(e) => Problem(Error::internal(format!(
            "the log file {} can't be read: {e}",
            path.display()
        )))
        .into_response(),
    }
}

/// The `logs` Thing.
pub(crate) struct LogsThing {
    /// The log.
    logs: Logs,
    /// Each record, as it is kept.
    record: Event<LogEntry>,
    /// Passes the records on as `record`.
    forwarder: Forwarder,
}

impl LogsThing {
    /// The Thing that serves `logs`.
    pub(crate) fn new(logs: Logs) -> Self {
        Self {
            logs,
            record: Event::new(),
            forwarder: Forwarder::new(),
        }
    }

    /// Passes `entry` on to whoever follows `record`: what that logs isn't passed on.
    fn told(&self, entry: LogEntry) {
        quietly(|| self.record.emit(entry));
    }
}

impl Thing for LogsThing {
    fn definition() -> ThingDefinition<Self> {
        let ring = FunctionalProperty::<LogsThing, RingInfo>::blocking_getter(|t| {
            Ok(t.logs.ring().info())
        })
        .read_only()
        .doc(
            "What the log's ring holds.\n\nHow many of the newest records it keeps, how many it \
             holds, how many it has let go, and the newest's sequence number.",
        );
        let files = FunctionalProperty::<LogsThing, Vec<LogFile>>::blocking_getter(|t| {
            Ok(files(&t.logs).into_iter().map(|(_, file)| file).collect())
        })
        .read_only()
        .doc(
            "The log files.\n\nThis run's, and the run before's if it is kept: each one's name, \
             size in bytes, when it was last written, and where it is downloaded from, as text. \
             None if the server writes no file.",
        );
        let search = Action::new(|t: Arc<LogsThing>, _ctx, query: LogQuery| async move {
            Ok(t.logs.ring().page(&query))
        })
        .global_lock(false)
        .doc(
            "A page of the log.\n\nThe records that match, oldest first: at `level` or above; \
             from `target` or a module inside it; holding `text`, whatever its case, in the \
             message or a field; logged in `invocation`; between `since` and `until`. A page \
             goes back from the newest, or from `before`, a sequence number, and gives the \
             newest that match; with `after`, it goes on from a record seen, and gives the \
             oldest that match after it. It has `limit` records, 200 if not given, and at most \
             1000; `more` says whether more match beyond it, and `last_seq` is the newest \
             record's, to follow the log from.",
        );
        let record = EventSpec::new(|t: &LogsThing| &t.record).doc(
            "A record was kept.\n\nEach record the log keeps from now on, as `search` gives \
             them, with its sequence number. One who falls behind misses some, which `search` \
             gives with `after`.",
        );
        ThingDefinition::new("Logs")
            .description(
                "The server's log: its newest records, in pages, filtered; each as it is kept; \
                 and its files, to download.",
            )
            .property("ring", ring)
            .property("files", files)
            .action("search", search)
            .event("record", record)
    }

    async fn start(self: Arc<Self>, _ctx: ThingCtx) -> anyhow::Result<()> {
        let thing: Weak<LogsThing> = Arc::downgrade(&self);
        let following = self
            .forwarder
            .start("logs thing", self.logs.follow(), move |e| {
                thing.upgrade().map(|thing| thing.told(e)).is_some()
            });
        if let Err(e) = following {
            tracing::error!("the log's records won't be passed on as `record`: {e}");
        }
        Ok(())
    }

    async fn stop(self: Arc<Self>, _ctx: ThingCtx) {
        self.forwarder.stop().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;

    #[test]
    fn the_previous_file_is_beside_this_one_with_previous_in_its_name() {
        let folder = Path::new(r"C:\ProgramData\Tetera\logs");
        assert_eq!(
            previous(&folder.join("tetera-server.log")),
            Some(folder.join("tetera-server.previous.log"))
        );
        assert_eq!(
            previous(&folder.join("server")),
            Some(folder.join("server.previous"))
        );
    }

    #[test]
    fn the_files_are_those_there_are_this_runs_first() {
        let scratch = Scratch::new();
        let this = scratch.path().join("tetera-server.log");
        let logs = Logs::new(Some(this.clone()));
        assert!(files(&logs).is_empty(), "files that aren't there");
        std::fs::write(&this, "now\n").unwrap();
        std::fs::write(
            scratch.path().join("tetera-server.previous.log"),
            "before\n",
        )
        .unwrap();
        let found: Vec<LogFile> = files(&logs).into_iter().map(|(_, f)| f).collect();
        assert_eq!(found.len(), 2);
        assert_eq!(
            (found[0].name.as_str(), found[0].run, found[0].bytes),
            ("tetera-server.log", Run::This, 4)
        );
        assert_eq!(found[0].href, "/api/v1/logs/files/tetera-server.log");
        assert_eq!(
            (found[1].name.as_str(), found[1].run, found[1].bytes),
            ("tetera-server.previous.log", Run::Previous, 7)
        );
        assert!(found[1].modified.is_some());
        assert!(
            files(&Logs::new(None)).is_empty(),
            "a server that writes no file"
        );
    }
}
