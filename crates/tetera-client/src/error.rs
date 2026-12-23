//! One [`Error`] for every way a call fails, as the app's client has it (P1.10's `ApiError`,
//! ADR-0022): no answer, the time limit, or an answer that isn't a success, in each of the
//! shapes teta-wot's default profile and Tetera's routes answer with:
//!
//! - `{"detail": "…"}`, for what isn't there, or can't be done now;
//! - a 422's list, `{"detail": [{"loc": ["body", "x"], "msg": "…", "type": "…"}]}`, from the
//!   server's checks of a value or an input;
//! - problem details, `{"type", "title", "status", "detail", "instance"}`: a property's fault,
//!   the instrument's lock taken (`GlobalLockBusyError`), and a route's problem, typed by its
//!   kind (ADR-0021);
//! - plain text, or nothing.
//!
//! An action that ends in `error`, or is cancelled, is one too. Its [`reason`](Error::reason)
//! is ADR-0021's kind of error, a [`tetera_core::ErrorKind`], when the server said it.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use tetera_core::ErrorKind;

/// The client's result.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What went wrong with a call. More kinds may come, so a `match` on it needs a last arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    /// No answer: the server couldn't be reached, or the connection broke.
    Network,
    /// No answer within the call's time limit.
    Timeout,
    /// A value or an input refused: by the server's checks, a 422, with the fields named; or
    /// by the client's, before anything was sent.
    Invalid,
    /// Another answer of 4xx: not there, not allowed, or not now.
    Refused,
    /// The instrument's lock is taken: a 409, or an action that ended for it.
    Busy,
    /// An answer of 5xx, or one that isn't what the API says it is.
    Server,
    /// An action that ended in `error`.
    Failed,
    /// An action that was cancelled.
    Cancelled,
    /// The Thing's description lacks what was asked for, so nothing was sent.
    Absent,
}

/// A field a 422 refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedField {
    /// Where it is in the body, as people read it: `rows[2].x`, or empty for the whole value.
    pub path: String,
    /// Why, in the server's words.
    pub message: String,
    /// The check that refused it, as `value_error`.
    pub check: String,
}

/// Problem details (RFC 9457), as teta-wot writes them: every member there, `null` when it
/// has none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// What kind of problem it is: teta-wot's exception, or ADR-0021's kind.
    #[serde(rename = "type", default)]
    pub problem_type: Option<String>,
    /// Its short name, as `GlobalLockBusyError`.
    #[serde(default)]
    pub title: Option<String>,
    /// Its HTTP status.
    #[serde(default)]
    pub status: Option<u16>,
    /// What went wrong, for people.
    #[serde(default)]
    pub detail: Option<String>,
    /// This occurrence.
    #[serde(default)]
    pub instance: Option<String>,
}

/// The title teta-wot gives the problem of the instrument's lock taken.
pub const BUSY_TITLE: &str = "GlobalLockBusyError";

/// The title teta-wot gives the problem of an invocation cancelled.
pub const CANCELLED_TITLE: &str = "InvocationCancelledError";

/// A call that failed, however it failed. Its message is the server's own words, if it gave
/// any.
#[derive(Debug)]
pub struct Error {
    inner: Box<Inner>,
}

/// What an error holds, boxed so that a result stays small.
#[derive(Debug)]
struct Inner {
    kind: Kind,
    message: String,
    call: Option<String>,
    status: Option<u16>,
    reason: Option<ErrorKind>,
    fields: Vec<RefusedField>,
    body: Option<Value>,
    source: Option<Box<dyn std::error::Error + Send + Sync + 'static>>,
}

impl Error {
    /// An error of `kind` that says `message`.
    pub fn new(kind: Kind, message: impl Into<String>) -> Self {
        let inner = Inner {
            kind,
            message: message.into(),
            call: None,
            status: None,
            reason: None,
            fields: Vec::new(),
            body: None,
            source: None,
        };
        Self {
            inner: Box::new(inner),
        }
    }

    /// What went wrong.
    pub fn kind(&self) -> Kind {
        self.inner.kind
    }

    /// What was said: the server's words, or the client's.
    pub fn message(&self) -> &str {
        &self.inner.message
    }

    /// The call that failed, as `GET /api/v1/stage/position`, if it was one.
    pub fn call(&self) -> Option<&str> {
        self.inner.call.as_deref()
    }

    /// The answer's status, or the failed action's problem's.
    pub fn status(&self) -> Option<u16> {
        self.inner.status
    }

    /// ADR-0021's kind of error, when the server said it.
    pub fn reason(&self) -> Option<ErrorKind> {
        self.inner.reason
    }

    /// The fields a 422 refused.
    pub fn fields(&self) -> &[RefusedField] {
        &self.inner.fields
    }

    /// The answer's body as the server gave it, JSON read, or the ended invocation's record.
    pub fn body(&self) -> Option<&Value> {
        self.inner.body.as_ref()
    }

    /// Whether trying again may help: no answer, or the server's fault.
    pub fn is_transient(&self) -> bool {
        matches!(
            self.inner.kind,
            Kind::Network | Kind::Timeout | Kind::Server
        )
    }

    /// The same error, of the call `call`, as `GET /api/v1/stage/position`.
    pub fn of_call(mut self, call: impl Into<String>) -> Self {
        self.inner.call = Some(call.into());
        self
    }

    /// The same error, caused by `source`.
    pub fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.inner.source = Some(Box::new(source));
        self
    }

    /// The same error, with `body` as what was answered.
    pub(crate) fn with_body(mut self, body: Value) -> Self {
        self.inner.body = Some(body);
        self
    }

    /// No answer from `what`: it couldn't be reached, or the connection broke.
    pub(crate) fn network(what: impl fmt::Display) -> Self {
        Self::new(Kind::Network, format!("no answer: {what}"))
    }

    /// No answer within `limit`.
    pub(crate) fn timeout(limit: std::time::Duration) -> Self {
        Self::new(Kind::Timeout, format!("no answer within {limit:?}"))
    }

    /// An answer that isn't what the API says it is: `what`.
    pub(crate) fn malformed(what: impl fmt::Display) -> Self {
        Self::new(Kind::Server, format!("an answer that won't do: {what}"))
    }

    /// The description of `thing` lacks `what`.
    pub(crate) fn absent(thing: &str, what: impl fmt::Display) -> Self {
        Self::new(Kind::Absent, format!("the Thing `{thing}` has no {what}"))
    }
}

impl fmt::Display for Error {
    /// The call, then what was said: `GET /api/v1/stage/position: no answer: …`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(call) = &self.inner.call {
            write!(f, "{call}: ")?;
        }
        f.write_str(&self.inner.message)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        (self.inner.source)
            .as_deref()
            .map(|e| e as &(dyn std::error::Error + 'static))
    }
}

impl From<Error> for tetera_core::Error {
    /// The same failure as Tetera's error: of the kind the server said, else the nearest.
    fn from(error: Error) -> Self {
        let kind = error.reason().unwrap_or(match error.kind() {
            Kind::Invalid => ErrorKind::InvalidArgument,
            Kind::Refused if error.status() == Some(404) => ErrorKind::NotFound,
            Kind::Refused => ErrorKind::InvalidArgument,
            Kind::Absent => ErrorKind::NotFound,
            Kind::Busy => ErrorKind::Busy,
            Kind::Timeout => ErrorKind::Timeout,
            Kind::Cancelled => ErrorKind::Cancelled,
            _ => ErrorKind::Internal,
        });
        tetera_core::Error::new(kind, error.to_string()).with_source(error)
    }
}

/// The error for an answer of `status` that isn't a success, with `body` as it came.
pub(crate) fn answered(status: u16, body: &[u8]) -> Error {
    let text = String::from_utf8_lossy(body);
    let body = match serde_json::from_slice::<Value>(body) {
        Ok(json) => json,
        Err(_) if text.trim().is_empty() => Value::Null,
        Err(_) => Value::String(text.into_owned()),
    };
    let fields = refused_fields(&body);
    let said = said(&body, &fields);
    let message = if said.is_empty() {
        format!("the server answered {status}")
    } else {
        said
    };
    let reason = reason_of(&message, &body);
    let kind = match status {
        422 => Kind::Invalid,
        409 if reason == Some(ErrorKind::Busy) => Kind::Busy,
        s if s < 500 => Kind::Refused,
        _ => Kind::Server,
    };
    let mut error = Error::new(kind, message);
    error.inner.status = Some(status);
    error.inner.reason = reason;
    error.inner.fields = fields;
    error.with_body(body)
}

/// The error for an invocation that ended other than `completed`, with `record` as its
/// body: cancelled; busy if the instrument's lock was taken; else failed, with its problem's
/// words and kind.
pub(crate) fn ended(cancelled: bool, problem: Option<&Problem>, record: Value) -> Error {
    if cancelled {
        let mut error = Error::new(Kind::Cancelled, "the action was cancelled");
        error.inner.reason = Some(ErrorKind::Cancelled);
        return error.with_body(record);
    }
    let problem = problem.cloned().unwrap_or_default();
    let message = (problem.detail.clone())
        .filter(|d| !d.is_empty())
        .or_else(|| problem.title.clone().filter(|t| !t.is_empty()))
        .unwrap_or_else(|| "the action failed".to_owned());
    let as_json = serde_json::to_value(&problem).unwrap_or(Value::Null);
    let reason = reason_of(&message, &as_json);
    let kind = if reason == Some(ErrorKind::Busy) {
        Kind::Busy
    } else {
        Kind::Failed
    };
    let mut error = Error::new(kind, message);
    error.inner.status = problem.status;
    error.inner.reason = reason;
    error.with_body(record)
}

/// The fields of a 422's list, without the first step of each place when it is `body`,
/// `path` or `query`.
fn refused_fields(body: &Value) -> Vec<RefusedField> {
    let Some(items) = body.get("detail").and_then(Value::as_array) else {
        return Vec::new();
    };
    (items.iter())
        .filter(|item| item.is_object())
        .map(|item| {
            let place = item.get("loc").and_then(Value::as_array);
            let mut steps: Vec<&Value> = place.map(|p| p.iter().collect()).unwrap_or_default();
            if (steps.first().and_then(|s| s.as_str()))
                .is_some_and(|s| ["body", "path", "query"].contains(&s))
            {
                steps.remove(0);
            }
            let text = |key: &str| {
                (item.get(key).and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_owned()
            };
            RefusedField {
                path: path_of(&steps),
                // A device's refusal comes as the checks' "Value error, …": its own words do.
                message: text("msg")
                    .strip_prefix("Value error, ")
                    .map(str::to_owned)
                    .unwrap_or_else(|| text("msg")),
                check: text("type"),
            }
        })
        .collect()
}

/// A field's place as people read it: `rows[2].x`.
fn path_of(steps: &[&Value]) -> String {
    let mut path = String::new();
    for step in steps {
        match step {
            Value::Number(n) => path.push_str(&format!("[{n}]")),
            Value::String(s) if path.is_empty() => path.push_str(s),
            Value::String(s) => path.push_str(&format!(".{s}")),
            _ => {}
        }
    }
    path
}

/// The server's words in `body`, whatever its shape; empty if it gave none.
fn said(body: &Value, fields: &[RefusedField]) -> String {
    if let Value::String(text) = body {
        return text.trim().to_owned();
    }
    if !fields.is_empty() {
        let each = fields.iter().map(|f| match f.path.as_str() {
            "" => f.message.clone(),
            path => format!("{path}: {}", f.message),
        });
        return each.collect::<Vec<_>>().join("; ");
    }
    ["detail", "title", "error"]
        .iter()
        .find_map(|key| {
            body.get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default()
        .to_owned()
}

/// ADR-0021's kind of error in an answer: the word leading its message, as in `busy: …`, or
/// the anchor of a route's problem type, as in `…#busy`; for teta-wot's own problems, their
/// title's.
fn reason_of(message: &str, body: &Value) -> Option<ErrorKind> {
    let lead = message.split_once(": ").map(|(word, _)| word);
    if let Some(kind) = lead.and_then(kind_named) {
        return Some(kind);
    }
    let anchor = (body.get("type").and_then(Value::as_str))
        .and_then(|t| t.rsplit_once('#'))
        .map(|(_, anchor)| anchor);
    if let Some(kind) = anchor.and_then(kind_named) {
        return Some(kind);
    }
    match body.get("title").and_then(Value::as_str) {
        Some(BUSY_TITLE) => Some(ErrorKind::Busy),
        Some(CANCELLED_TITLE) => Some(ErrorKind::Cancelled),
        _ => None,
    }
}

/// The kind named `word`, as it serialises: `busy`, `not_found`.
fn kind_named(word: &str) -> Option<ErrorKind> {
    let plain = !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    plain
        .then(|| serde_json::from_value(Value::String(word.to_owned())).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(status: u16, body: Value) -> Error {
        answered(status, body.to_string().as_bytes())
    }

    #[test]
    fn each_shape_teta_wot_answers_is_read_with_the_servers_words() {
        let e = of(404, json!({"detail": "Not Found"}));
        assert_eq!(
            (e.kind(), e.message(), e.status()),
            (Kind::Refused, "Not Found", Some(404))
        );
        let e = of(
            500,
            json!({"type": null, "title": "PropertyError", "status": 500, "detail": "hardware: the stage's alarm", "instance": null}),
        );
        assert_eq!(e.kind(), Kind::Server);
        assert_eq!(e.reason(), Some(ErrorKind::Hardware));
        assert_eq!(e.message(), "hardware: the stage's alarm");
        let e = answered(502, b"Bad Gateway\n");
        assert_eq!((e.kind(), e.message()), (Kind::Server, "Bad Gateway"));
        let e = answered(500, b"");
        assert_eq!(e.message(), "the server answered 500");
        assert!(e.is_transient());
    }

    #[test]
    fn a_422_names_each_field_it_refused() {
        let e = of(
            422,
            json!({"detail": [
                {"type": "greater_than_equal", "loc": ["body", "rows", 2, "x"], "msg": "Input should be greater than or equal to 0", "input": -1},
                {"type": "value_error", "loc": ["body"], "msg": "Value error, a speed of -1", "input": -1},
            ]}),
        );
        assert_eq!(e.kind(), Kind::Invalid);
        let paths: Vec<_> = e.fields().iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["rows[2].x", ""]);
        assert_eq!(e.fields()[1].message, "a speed of -1");
        assert_eq!(e.fields()[0].check, "greater_than_equal");
        assert_eq!(
            e.message(),
            "rows[2].x: Input should be greater than or equal to 0; a speed of -1"
        );
        assert!(!e.is_transient());
    }

    #[test]
    fn busy_is_the_lock_taken_by_its_title_its_type_or_its_lead() {
        let lock = json!({"type": "https://www.tetaprecision.com/api/exceptions/index.html#teta_wot.exceptions.GlobalLockBusyError", "title": "GlobalLockBusyError", "status": 409, "detail": "the global lock is held", "instance": null});
        let e = of(409, lock);
        assert_eq!((e.kind(), e.reason()), (Kind::Busy, Some(ErrorKind::Busy)));
        let route = json!({"type": "https://github.com/lucaswewa/tetera3/blob/main/docs/adr/0021-thing-names-and-api-conventions.md#busy", "title": "Busy", "status": 409, "detail": "the stage is held by a scan"});
        assert_eq!(of(409, route).kind(), Kind::Busy);
        // A 409 that isn't the lock is refused, as a cancel that came too late.
        assert_eq!(of(409, json!({"detail": "too late"})).kind(), Kind::Refused);
        // A route's kind is read from its type's anchor, whatever its words.
        let gone = json!({"type": "…/0021-thing-names-and-api-conventions.md#not_found", "title": "Not found", "status": 404, "detail": "no dataset 7"});
        assert_eq!(of(404, gone).reason(), Some(ErrorKind::NotFound));
        // A word that only looks like a kind isn't one.
        assert_eq!(of(500, json!({"detail": "loud: no"})).reason(), None);
        assert_eq!(of(500, json!({"detail": "Busy: no"})).reason(), None);
    }

    #[test]
    fn an_ended_invocation_is_failed_busy_or_cancelled() {
        let problem = Problem {
            title: Some("InvocationError".into()),
            status: Some(500),
            detail: Some("hardware: the stage stalled".into()),
            ..Problem::default()
        };
        let e = ended(false, Some(&problem), json!({"status": "error"}));
        assert_eq!(e.kind(), Kind::Failed);
        assert_eq!(e.reason(), Some(ErrorKind::Hardware));
        assert_eq!(e.body(), Some(&json!({"status": "error"})));
        let busy = Problem {
            title: Some(BUSY_TITLE.into()),
            status: Some(409),
            detail: Some("busy: the stage is held by a scan".into()),
            ..Problem::default()
        };
        assert_eq!(ended(false, Some(&busy), Value::Null).kind(), Kind::Busy);
        let e = ended(true, None, Value::Null);
        assert_eq!(
            (e.kind(), e.reason()),
            (Kind::Cancelled, Some(ErrorKind::Cancelled))
        );
        assert_eq!(
            ended(false, None, Value::Null).message(),
            "the action failed"
        );
    }

    #[test]
    fn as_tetera_s_error_it_keeps_the_kind_the_server_said_else_the_nearest() {
        let core = |e: Error| tetera_core::Error::from(e).kind();
        assert_eq!(
            core(of(500, json!({"detail": "timeout: no report"}))),
            ErrorKind::Timeout
        );
        assert_eq!(
            core(of(404, json!({"detail": "Not Found"}))),
            ErrorKind::NotFound
        );
        assert_eq!(
            core(of(422, json!({"detail": []}))),
            ErrorKind::InvalidArgument
        );
        assert_eq!(core(Error::network("refused")), ErrorKind::Internal);
        assert_eq!(
            core(Error::absent("stage", "property `pos`")),
            ErrorKind::NotFound
        );
        let shown = tetera_core::Error::from(Error::network("refused").of_call("GET /x"));
        assert_eq!(shown.to_string(), "GET /x: no answer: refused");
    }
}
