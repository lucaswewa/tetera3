//! Actions' invocations, as teta-wot's default profile records them, followed until they end
//! (ADR-0022): first after 50 ms, each wait half as long again, up to 1 s.
//!
//! A poll that has no answer, or one of 5xx, is tried again at the next wait, so following
//! outlasts a server's hiccup; one of 4xx ends it, as the invocation is gone: a server that
//! restarted keeps none. Its output is then the action's answer; an end in `error`, or a
//! cancel, is an [`Error`].
//!
//! Ported from P1.10's `web/src/api/invocation.ts`.

use crate::Client;
use crate::error::{self, Error, Problem, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::time::Duration;
use uuid::Uuid;

/// The first wait before a poll.
pub const FIRST_POLL: Duration = Duration::from_millis(50);

/// The longest wait between polls.
pub const LONGEST_POLL: Duration = Duration::from_secs(1);

/// Where an invocation is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Waiting to start.
    Pending,
    /// Started.
    Running,
    /// Ended with its output.
    Completed,
    /// Ended in an error, its problem in the record.
    Error,
    /// Ended by a cancel.
    Cancelled,
}

impl Status {
    /// Whether it has ended.
    pub fn has_ended(self) -> bool {
        matches!(self, Self::Completed | Self::Error | Self::Cancelled)
    }
}

/// An invocation's record, as the server gives it: in full, from the call that started it
/// and from its own address; without its input, output, log and error in lists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// Its ID.
    pub id: Uuid,
    /// Where it is in its life.
    pub status: Status,
    /// The action's path, as `/api/v1/stage/move_absolute`.
    #[serde(default)]
    pub action: Option<String>,
    /// Its own URL, as the server writes it from the request's `Host`: never followed here.
    #[serde(default)]
    pub href: Option<String>,
    /// When it was asked for, as the server writes it.
    #[serde(default, rename = "timeRequested")]
    pub time_requested: Option<String>,
    /// When it started.
    #[serde(default, rename = "timeStarted")]
    pub time_started: Option<String>,
    /// When it ended.
    #[serde(default, rename = "timeCompleted")]
    pub time_completed: Option<String>,
    /// Its input.
    #[serde(default)]
    pub input: Option<Value>,
    /// Its output, once it has completed.
    #[serde(default)]
    pub output: Option<Value>,
    /// What it logged.
    #[serde(default, deserialize_with = "null_is_none")]
    pub log: Vec<LogRecord>,
    /// Its problem, if it ended in an error.
    #[serde(default)]
    pub error: Option<Problem>,
    /// The rest of what the server said of it, as its `links`.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// One thing an invocation logged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogRecord {
    /// What it said.
    #[serde(default)]
    pub message: String,
    /// How much it matters, as `INFO`.
    #[serde(default)]
    pub levelname: String,
    /// The rest, as `levelno` and `created`.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// An action's invocation, followed through the server.
#[derive(Debug, Clone)]
pub struct Invocation {
    client: Client,
    record: Record,
    /// The path that gives its record.
    query: String,
    /// The path that cancels it.
    cancel: String,
}

impl Invocation {
    pub(crate) fn new(client: Client, record: Record, query: String, cancel: String) -> Self {
        Self {
            client,
            record,
            query,
            cancel,
        }
    }

    /// Its ID.
    pub fn id(&self) -> Uuid {
        self.record.id
    }

    /// Its record as last read.
    pub fn record(&self) -> &Record {
        &self.record
    }

    /// Where it was in its life when last read.
    pub fn status(&self) -> Status {
        self.record.status
    }

    /// Whether it had ended when last read.
    pub fn has_ended(&self) -> bool {
        self.record.status.has_ended()
    }

    /// Reads its record as it is now.
    pub async fn read(&mut self) -> Result<&Record> {
        self.record = self.client.get_json(&self.query).await?;
        Ok(&self.record)
    }

    /// Follows it until it ends: its record then. Polls without an answer, or answered 5xx,
    /// are tried again; one answered 4xx ends it with that error. It waits as long as the
    /// action runs: put a time limit on it where that may be long.
    pub async fn wait(&mut self) -> Result<&Record> {
        let mut wait = FIRST_POLL;
        while !self.has_ended() {
            tokio::time::sleep(wait).await;
            wait = wait.mul_f64(1.5).min(LONGEST_POLL);
            match self.client.get_json::<Record>(&self.query).await {
                Ok(record) => self.record = record,
                Err(e) if e.is_transient() => {}
                Err(e) => return Err(e),
            }
        }
        Ok(&self.record)
    }

    /// Follows it until it ends: its output, if it completed. If it didn't, the error is
    /// [`Cancelled`](crate::Kind::Cancelled); [`Busy`](crate::Kind::Busy) if the
    /// instrument's lock was taken; else [`Failed`](crate::Kind::Failed), in the action's
    /// words.
    pub async fn output<T: DeserializeOwned>(&mut self) -> Result<T> {
        self.wait().await?;
        let record = &self.record;
        let call = format!("the invocation {} of {}", record.id, self.action());
        match record.status {
            Status::Completed => {
                let output = record.output.clone().unwrap_or(Value::Null);
                serde_json::from_value(output).map_err(|e| {
                    let message = format!("{e}, in the output {:?}", record.output);
                    Error::malformed(message).of_call(call)
                })
            }
            status => {
                let cancelled = status == Status::Cancelled;
                let as_json = serde_json::to_value(record).unwrap_or(Value::Null);
                Err(error::ended(cancelled, record.error.as_ref(), as_json).of_call(call))
            }
        }
    }

    /// Asks the server to cancel it: whether it took the cancel. An action stops where it
    /// checks, so [`wait`](Self::wait) says when it has. One that has ended, or that the
    /// server no longer keeps, is left as it is: `false`.
    pub async fn cancel(&self) -> Result<bool> {
        match self.client.delete(&self.cancel).await {
            Ok(_) => Ok(true),
            // teta-wot answers 503 for an invocation that can't be cancelled, as one that has
            // ended, and 404 for one it no longer keeps.
            Err(e) if matches!(e.status(), Some(503 | 404)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// The action's path, or its ID's, for what is said of it.
    fn action(&self) -> &str {
        self.record.action.as_deref().unwrap_or(&self.query)
    }
}

/// A list that may be `null`, as nothing.
fn null_is_none<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn records_are_read_in_full_and_as_lists_give_them() {
        let full = json!({
            "status": "error", "id": "0192d5e2-0000-7000-8000-000000000001",
            "action": "/api/v1/stage/move_absolute", "href": "http://h/api/v1/action_invocations/0192d5e2-0000-7000-8000-000000000001",
            "timeStarted": "2026-12-23T11:43:44.304095", "timeRequested": "2026-12-23T11:43:44.304", "timeCompleted": null,
            "links": [], "input": {"x": 50}, "output": null,
            "log": [{"message": "moving", "levelname": "INFO", "levelno": 20, "lineno": 0, "filename": "", "created": 1.5, "exception_type": null, "traceback": null}],
            "error": {"type": null, "title": "InvocationError", "status": 500, "detail": "hardware: stalled", "instance": null},
        });
        let record: Record = serde_json::from_value(full).unwrap();
        assert_eq!(record.status, Status::Error);
        assert_eq!(record.log[0].message, "moving");
        assert_eq!(record.log[0].rest["levelno"], 20);
        assert_eq!(
            record.error.unwrap().detail.as_deref(),
            Some("hardware: stalled")
        );
        assert_eq!(record.rest["links"], json!([]));
        let summary =
            json!({"status": "running", "id": "0192d5e2-0000-7000-8000-000000000002", "log": null});
        let record: Record = serde_json::from_value(summary).unwrap();
        assert!(record.log.is_empty() && record.output.is_none() && !record.status.has_ended());
    }
}
