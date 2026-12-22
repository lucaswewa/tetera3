//! Errors as HTTP problem details (RFC 9457, ADR-0021).
//!
//! A [`tetera_core::Error`] is answered by its kind:
//!
//! | Kind | A property's read or write | An action's invocation | A route |
//! |---|---|---|---|
//! | `invalid_argument` | 422, as a value refused | `error`: `InvocationError`, "invalid_argument: …" | 422 |
//! | `not_found` | 422, as a value refused | `error`: `InvocationError`, "not_found: …" | 404 |
//! | `busy` | 409, `GlobalLockBusyError` | `error`: 409, `GlobalLockBusyError`, saying what is busy | 409 |
//! | `hardware` | 500, "hardware: …" | `error`: `InvocationError`, "hardware: …" | 502 |
//! | `timeout` | 500, "timeout: …" | `error`: `InvocationError`, "timeout: …" | 504 |
//! | `cancelled` | 500, `InvocationCancelledError` | `cancelled` | 503 |
//! | `internal`, and kinds to come | 500, "internal: …" | `error`: 500, logged with its causes | 500 |
//!
//! - **Properties and actions are answered by teta-wot,** in its default `tetathing`
//!   profile, whose problems are its own (teta-wot's `docs/problems.md`). An action's
//!   failure is its invocation's `error`, whose `title` says how it failed and whose
//!   `detail` begins with the error's kind, as Tetera's did: [`action`], [`property`].
//! - **Whatever is busy is answered as teta-wot's lock-busy problem,** 409, as the instrument
//!   lock stands for teta-wot's global lock (ADR-0012): the app treats them alike.
//! - **A route merged beside the Things answers with a problem of Tetera's own,** as
//!   `application/problem+json` ([`Problem`]): its `type` is [`PROBLEM_TYPES_URL`], `#` and
//!   the kind's name, as `…#busy`, and its `status` is [`status`]'s.

use serde_json::{Value, json};
use teta_wot::http::axum::http::{HeaderValue, StatusCode, header};
use teta_wot::http::axum::response::{IntoResponse, Response};
use teta_wot::prelude::{ActionError, Cancelled, PropertyError};
use teta_wot::{GlobalLockBusy, LocItem, ProblemDetails, ValidationError};
use tetera_core::{Error, ErrorKind};

/// Where Tetera's problem types are documented: ADR-0021's "Problem types". A route's
/// problem has the `type` this, `#`, and its kind's name.
pub const PROBLEM_TYPES_URL: &str = "https://github.com/lucaswewa/tetera3/blob/main/docs/adr/0021-thing-names-and-api-conventions.md";

/// The media type of problem details (RFC 9457).
pub const PROBLEM_JSON: &str = "application/problem+json";

/// `error` as an action's failure, which its invocation ends with: cancelled, if it was
/// cancelled; teta-wot's lock-busy error, 409, led by what is busy, if something is; logged
/// with its causes as unexpected, if it is internal; and otherwise a failure foreseen, its
/// message led by its kind.
pub fn action(error: Error) -> ActionError {
    match error.kind() {
        ErrorKind::Cancelled => ActionError::from(Cancelled),
        ErrorKind::Busy => busy(&error),
        ErrorKind::Internal => ActionError::from(anyhow::Error::new(error)),
        kind => ActionError::handled(format!("{}: {error}", kind.name())),
    }
}

/// `error`, of something busy, as teta-wot's lock-busy error, 409, with `error`'s message in
/// front of teta-wot's, so that its `detail` says what is busy.
pub fn busy(error: &Error) -> ActionError {
    ActionError::from(anyhow::Error::new(GlobalLockBusy).context(format!("busy: {error}")))
}

/// `error` as a property's failure, for writing `value`, if it was a write: a value refused
/// (422), for one that is wrong or names what isn't there; teta-wot's lock-busy error (409),
/// for something busy, whose message is logged; a cancel; and otherwise a 500, led by its
/// kind.
pub fn property(error: Error, value: Option<&Value>) -> PropertyError {
    match error.kind() {
        ErrorKind::InvalidArgument | ErrorKind::NotFound => {
            PropertyError::Invalid(ValidationError::value_error(
                vec![LocItem::Key("body".into())],
                &error.to_string(),
                value.cloned().unwrap_or(Value::Null),
            ))
        }
        ErrorKind::Busy => {
            // teta-wot's lock-busy error for a property says nothing of what is busy.
            tracing::info!("a property's read or write was refused: busy: {error}");
            PropertyError::GlobalLockBusy(GlobalLockBusy)
        }
        ErrorKind::Cancelled => PropertyError::Cancelled(Cancelled),
        kind => PropertyError::failed(anyhow::anyhow!("{}: {error}", kind.name())),
    }
}

/// The HTTP status a route answers an error of `kind` with: 422 for an argument refused, 404
/// for what isn't there, 409 for something busy, 502 for a device that failed, 504 for one
/// that took too long, 503 for work cancelled, as by a shutdown, and 500 for Tetera's own
/// fault, and for any kind to come.
pub fn status(kind: ErrorKind) -> u16 {
    match kind {
        ErrorKind::InvalidArgument => 422,
        ErrorKind::NotFound => 404,
        ErrorKind::Busy => 409,
        ErrorKind::Hardware => 502,
        ErrorKind::Timeout => 504,
        ErrorKind::Cancelled => 503,
        _ => 500,
    }
}

/// The problem's title for an error of `kind`: what kind of problem it is, for people.
pub fn title(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::InvalidArgument => "Invalid argument",
        ErrorKind::NotFound => "Not found",
        ErrorKind::Busy => "Busy",
        ErrorKind::Hardware => "Hardware fault",
        ErrorKind::Timeout => "Timed out",
        ErrorKind::Cancelled => "Cancelled",
        _ => "Internal error",
    }
}

/// The `type` of a problem of `kind`: [`PROBLEM_TYPES_URL`], `#`, and its name. A kind to
/// come is `internal`, as [`status`] answers it.
pub fn problem_type(kind: ErrorKind) -> String {
    let name = match status(kind) {
        500 => ErrorKind::Internal.name(),
        _ => kind.name(),
    };
    format!("{PROBLEM_TYPES_URL}#{name}")
}

/// `error`'s problem details, as a route answers it.
pub fn problem_details(error: &Error) -> ProblemDetails {
    let kind = error.kind();
    ProblemDetails {
        detail: Some(error.to_string()),
        problem_type: Some(problem_type(kind)),
        status: Some(status(kind)),
        title: Some(title(kind).to_owned()),
        instance: None,
    }
}

/// An error, as a route merged beside the Things answers it: its problem details, as
/// `application/problem+json`, with its status. A route's handler returns
/// `Result<_, Problem>`, and `?` turns a [`tetera_core::Error`] into one.
///
/// ```
/// use tetera_api_core::error::Problem;
/// use teta_wot::http::axum::response::IntoResponse;
///
/// let answer = Problem::from(tetera_core::Error::not_found("no dataset 7")).into_response();
/// assert_eq!(answer.status(), 404);
/// assert_eq!(answer.headers()["content-type"], "application/problem+json");
/// ```
#[derive(Debug)]
pub struct Problem(pub Error);

impl From<Error> for Problem {
    fn from(error: Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let details = problem_details(&self.0);
        if status(self.0.kind()) == 500 {
            tracing::error!("a route failed: {}", self.0);
        }
        let status = (details.status)
            .and_then(|s| StatusCode::from_u16(s).ok())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = serde_json::to_vec(&details).unwrap_or_else(|_| {
            // Problem details always serialise; this is what they would say.
            json!({"status": status.as_u16()}).to_string().into_bytes()
        });
        let mut answer = (status, body).into_response();
        (answer.headers_mut()).insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use teta_wot::http::axum::body::to_bytes;

    #[test]
    fn a_foreseen_failure_is_handled_and_led_by_its_kind() {
        for (made, kind) in [
            (Error::invalid_argument("a speed of -1"), "invalid_argument"),
            (Error::hardware("an alarm stopped the stage"), "hardware"),
            (Error::timeout("no report"), "timeout"),
            (Error::not_found("no objective 7x"), "not_found"),
        ] {
            let message = made.message().to_string();
            let failed = action(made);
            assert!(failed.is_handled(), "{failed}");
            assert!(!failed.is_cancelled());
            let shown = failed.to_string();
            assert!(
                shown.starts_with(kind) && shown.contains(&message),
                "{shown}"
            );
            assert_eq!(failed.problem().status, Some(500), "{shown}");
        }
        assert!(action(Error::cancelled("stopped")).is_cancelled());
        let unexpected = action(Error::internal("a bug"));
        assert!(!unexpected.is_handled() && !unexpected.is_cancelled());
        assert!(unexpected.to_string().contains("a bug"));
    }

    #[test]
    fn something_busy_is_teta_wots_lock_busy_error_saying_what_is_busy() {
        let failed = action(Error::busy("`capture` holds the instrument"));
        let problem = failed.problem();
        assert_eq!(problem.status, Some(409), "{problem:?}");
        assert_eq!(problem.title.as_deref(), Some("GlobalLockBusyError"));
        let detail = problem.detail.unwrap_or_default();
        assert!(
            detail.starts_with("busy: `capture` holds the instrument"),
            "{detail}"
        );
        let refused = property(Error::busy("the camera is streaming"), None);
        assert_eq!(refused.problem().status, Some(409), "{refused:?}");
    }

    #[test]
    fn a_refused_value_is_a_422_and_anything_else_a_500() {
        let value = json!(5000.0);
        let refused = property(Error::invalid_argument("at most 2,000 ms"), Some(&value));
        // The HTTP binding answers an invalid value with a 422 and its issues.
        assert!(matches!(refused, PropertyError::Invalid(_)), "{refused:?}");
        assert!(format!("{refused:?}").contains("at most 2,000 ms"));
        let absent = property(Error::not_found("no objective 7x"), None);
        assert!(matches!(absent, PropertyError::Invalid(_)), "{absent:?}");
        let failed = property(Error::hardware("the camera is gone"), None);
        let problem = failed.problem();
        assert_eq!(problem.status, Some(500));
        assert!(format!("{failed}").contains("hardware: the camera is gone"));
        let cancelled = property(Error::cancelled("stopped"), None);
        assert!(
            matches!(cancelled, PropertyError::Cancelled(_)),
            "{cancelled:?}"
        );
    }

    #[test]
    fn each_kind_has_a_status_a_title_and_a_type_of_its_own() {
        let kinds = [
            (ErrorKind::InvalidArgument, 422),
            (ErrorKind::NotFound, 404),
            (ErrorKind::Busy, 409),
            (ErrorKind::Hardware, 502),
            (ErrorKind::Timeout, 504),
            (ErrorKind::Cancelled, 503),
            (ErrorKind::Internal, 500),
        ];
        let mut titles = Vec::new();
        for (kind, code) in kinds {
            assert_eq!(status(kind), code, "{kind}");
            assert!(StatusCode::from_u16(code).is_ok());
            let made = problem_type(kind);
            assert_eq!(made, format!("{PROBLEM_TYPES_URL}#{}", kind.name()));
            assert!(!titles.contains(&title(kind)), "{kind}");
            titles.push(title(kind));
        }
    }

    #[tokio::test]
    async fn a_route_answers_with_the_problem_as_problem_json() {
        let error = Error::busy("`capture` holds the instrument").context("deleting dataset 7");
        let answer = Problem::from(error).into_response();
        assert_eq!(answer.status(), StatusCode::CONFLICT);
        assert_eq!(answer.headers()[header::CONTENT_TYPE], PROBLEM_JSON);
        let body = to_bytes(answer.into_body(), 1 << 16).await.unwrap();
        let details: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            details,
            json!({
                "detail": "deleting dataset 7: `capture` holds the instrument",
                "type": format!("{PROBLEM_TYPES_URL}#busy"),
                "status": 409,
                "title": "Busy",
                "instance": null,
            })
        );
    }
}
