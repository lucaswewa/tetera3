//! A job's thread runs in the `tracing` span the job was submitted in, so that what the job
//! logs goes where its submitter's would: a job an action submits logs into the action's
//! invocation, as teta-wot's layer finds the invocation by its span (ADR-0015).
//!
//! In a process of its own, whose subscriber is the process's, as the server's is: one that a
//! test sets for its own thread alone would never hear a job's thread.

mod common;

use common::{OnDisk, ended, spec};
use std::sync::mpsc::channel;
use std::sync::{Mutex, Once, PoisonError};
use tetera_job_api::{JobResult, JobService, JobState, LockUse};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;

/// Each event logged: its message, and the names of the spans it was in, the innermost first.
static SEEN: Mutex<Vec<(String, Vec<&'static str>)>> = Mutex::new(Vec::new());

/// The layer that fills [`SEEN`].
struct Seeing;

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Seeing {
    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let mut message = Message::default();
        event.record(&mut message);
        let scope = ctx.event_scope(event).into_iter().flatten();
        let spans = scope.map(|span| span.name()).collect();
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        seen.push((message.0, spans));
    }
}

/// An event's message.
#[derive(Default)]
struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

/// The process's subscriber, set once for every thread, as the server sets its own.
fn subscribed() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let subscriber = tracing_subscriber::registry().with(Seeing);
        tracing::subscriber::set_global_default(subscriber)
            .expect("the test's subscriber is the process's first");
    });
}

/// The spans that `message` was logged in, logged once.
fn spans_of(message: &str) -> Vec<&'static str> {
    let seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    let mut found = seen.iter().filter(|(m, _)| m == message);
    let Some((_, spans)) = found.next() else {
        panic!("`{message}` wasn't logged: {seen:?}");
    };
    assert!(found.next().is_none(), "`{message}` was logged twice");
    spans.clone()
}

#[test]
fn a_job_logs_in_the_span_it_was_submitted_in_though_its_submitter_has_left_it() {
    subscribed();
    let jobs = OnDisk::new("span");
    let (go, gone) = channel::<()>();
    let span = tracing::info_span!("submitter");
    let job = span.in_scope(|| {
        tracing::info!("the submitter's line");
        jobs.submit(
            spec("capture", LockUse::Exclusive),
            Box::new(move |_| {
                // Once the submitter has left its span and let it go; at once if the test has
                // gone, which drops the sender.
                let _ = gone.recv();
                tracing::info!("the job's line");
                Ok(JobResult::summary("Logged"))
            }),
        )
    });
    let job = job.expect("the job is queued");
    drop(span);
    go.send(()).expect("the job waits for the test");
    assert_eq!(ended(&jobs, job.id).state, JobState::Succeeded);
    assert_eq!(spans_of("the submitter's line"), ["submitter"]);
    assert_eq!(spans_of("the job's line"), ["submitter"]);
}

#[test]
fn a_job_submitted_outside_any_span_logs_outside_any() {
    subscribed();
    let jobs = OnDisk::new("no-span");
    let job = jobs.submit(
        spec("move", LockUse::OptOut),
        Box::new(|_| {
            tracing::info!("the line of a job in no span");
            Ok(JobResult::summary("Logged"))
        }),
    );
    let job = job.expect("the job is queued");
    assert_eq!(ended(&jobs, job.id).state, JobState::Succeeded);
    assert_eq!(spans_of("the line of a job in no span"), Vec::<&str>::new());
}
