//! A job (ADR-0012): what was asked for, where it stands, how far it has got, and what it
//! left behind. Its life is [`Job::queued`], [`Job::start`], [`Job::apply`] for each
//! update, [`Job::ask_to_cancel`], and [`Job::end`], which every [`JobService`] follows, so
//! that every service records a job alike.
//!
//! [`JobService`]: crate::JobService

use crate::cancel::CancelReason;
use crate::lock::LockUse;
use crate::service::Update;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::{Error, ErrorKind, Id, Result, Timestamp, UtcTime};
use uuid::Uuid;

/// A job's ID: a UUID v7, so IDs sort by when their jobs were submitted.
pub type JobId = Id<Job>;

/// The longest kind, in characters.
pub const MAX_KIND: usize = 64;
/// The longest title or owner, in characters.
pub const MAX_TITLE: usize = 200;

/// What is asked for: what the job does, what to call it, who it runs for, and whether it
/// holds the instrument lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobSpec {
    /// What it does: a workflow's or an action's name, such as `smart_scan` or
    /// `stage.move_absolute`. Lower-case letters, digits, `_` and `.`.
    pub kind: String,
    /// What it is, for people: "Scan of slide 3".
    pub title: String,
    /// Who it runs for: the client or person that asked, or `system` for the server's own.
    pub owner: String,
    /// Whether it holds the instrument lock while it runs.
    pub lock: LockUse,
}

impl JobSpec {
    /// A job of `kind`, called `title`, for `owner`, using the lock as `lock` says.
    pub fn new(
        kind: impl Into<String>,
        title: impl Into<String>,
        owner: impl Into<String>,
        lock: LockUse,
    ) -> Self {
        Self {
            kind: kind.into(),
            title: title.into(),
            owner: owner.into(),
            lock,
        }
    }

    /// Every problem with it, each as `<field>: <why>`.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let chars = self.kind.chars().count();
        if chars == 0 {
            problems.push("kind: is empty".to_string());
        } else if chars > MAX_KIND {
            problems.push(format!("kind: is over {MAX_KIND} characters"));
        } else if let Some(c) = self
            .kind
            .chars()
            .find(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '.'))
        {
            problems.push(format!(
                "kind: `{c}` is none of lower-case letters, digits, `_` and `.`"
            ));
        }
        for (field, text) in [("title", &self.title), ("owner", &self.owner)] {
            if text.trim().is_empty() {
                problems.push(format!("{field}: is empty"));
            } else if text.chars().count() > MAX_TITLE {
                problems.push(format!("{field}: is over {MAX_TITLE} characters"));
            } else if text.chars().any(char::is_control) {
                problems.push(format!("{field}: has a control character"));
            }
        }
        problems
    }

    /// Whether it may be submitted: an [`InvalidArgument`](ErrorKind::InvalidArgument)
    /// error naming every problem, joined by `; `, if not.
    pub fn check(&self) -> Result<()> {
        let problems = self.problems();
        if problems.is_empty() {
            return Ok(());
        }
        Err(Error::invalid_argument(problems.join("; ")))
    }
}

/// Where a job stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Waiting to run: for its thread, or for the instrument lock.
    Queued,
    /// Running.
    Running,
    /// It ended well, with its result.
    Succeeded,
    /// It ended with an error.
    Failed,
    /// It was cancelled, before it ran or while it ran.
    Cancelled,
}

impl JobState {
    /// Every state, in the order a job goes through them.
    pub const ALL: [Self; 5] = [
        Self::Queued,
        Self::Running,
        Self::Succeeded,
        Self::Failed,
        Self::Cancelled,
    ];

    /// Whether a job in it has ended.
    pub fn is_ended(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    /// Its name, as it serialises.
    pub fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Items done, of a total if it is known: a scan's sites, a burst's frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Items {
    /// How many are done.
    pub done: u64,
    /// How many there are, if that is known.
    #[serde(default)]
    pub total: Option<u64>,
}

/// How far a job has got, as its work last said.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Progress {
    /// How far, from 0 to 1, if it is known.
    #[serde(default)]
    pub fraction: Option<f64>,
    /// What it is doing now.
    #[serde(default)]
    pub message: String,
    /// The part of the work it is in, such as `focusing` or `scanning`.
    #[serde(default)]
    pub phase: Option<String>,
    /// Items done, of their total.
    #[serde(default)]
    pub items: Option<Items>,
}

impl Progress {
    /// Progress that says `message`.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..Self::default()
        }
    }

    /// The same, `fraction` of the way.
    pub fn with_fraction(mut self, fraction: f64) -> Self {
        self.fraction = Some(fraction);
        self
    }

    /// The same, in `phase`.
    pub fn in_phase(mut self, phase: impl Into<String>) -> Self {
        self.phase = Some(phase.into());
        self
    }

    /// The same, with `done` items of `total`.
    pub fn with_items(mut self, done: u64, total: Option<u64>) -> Self {
        self.items = Some(Items { done, total });
        self
    }

    /// The same, made sound, as a job keeps it: a fraction within 0 and 1, or none if it
    /// isn't a number; a total no less than the items done.
    pub fn normalised(mut self) -> Self {
        self.fraction = self
            .fraction
            .filter(|f| !f.is_nan())
            .map(|f| f.clamp(0.0, 1.0));
        if let Some(items) = &mut self.items
            && let Some(total) = &mut items.total
        {
            *total = (*total).max(items.done);
        }
        self
    }

    /// How far, from 0 to 1: the fraction, or else the items done of their total.
    pub fn completed(&self) -> Option<f64> {
        self.fraction.or_else(|| {
            let items = self.items?;
            let total = items.total.filter(|t| *t > 0)?;
            Some((items.done as f64 / total as f64).min(1.0))
        })
    }
}

/// Something a job's work made, recorded as soon as it is made, so that a job that fails or
/// is cancelled still says what it left: a scan cut short keeps its dataset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Output {
    /// A dataset, by its ID in `tetera-data-api`.
    Dataset {
        /// The dataset ID's UUID.
        id: Uuid,
    },
    /// An artifact, by its ID in `tetera-data-api`.
    Artifact {
        /// The artifact ID's UUID.
        id: Uuid,
    },
}

/// What a job left: the datasets and artifacts it made, a summary, and what its caller gets
/// back. Datasets and artifacts are `tetera-data-api`'s `Id<Dataset>` and `Id<Artifact>`, by
/// their UUIDs, which serialise alike: this crate can't name their types.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JobResult {
    /// The datasets it made, in the order it made them.
    #[serde(default)]
    pub datasets: Vec<Uuid>,
    /// The artifacts it attached, in the order it attached them.
    #[serde(default)]
    pub artifacts: Vec<Uuid>,
    /// What it did, in a sentence: "Captured 10 frames".
    #[serde(default)]
    pub summary: String,
    /// What its caller gets back, such as autofocus's best z; null if nothing.
    #[serde(default)]
    pub output: serde_json::Value,
}

impl JobResult {
    /// A result that says `summary`.
    pub fn summary(summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            ..Self::default()
        }
    }

    /// The same, giving `output` back.
    pub fn with_output(mut self, output: serde_json::Value) -> Self {
        self.output = output;
        self
    }

    /// The same, with `output` recorded, unless it is already.
    pub fn with(mut self, output: Output) -> Self {
        self.record(output);
        self
    }

    /// Records `output`, unless it is already.
    pub fn record(&mut self, output: Output) {
        let (list, id) = match output {
            Output::Dataset { id } => (&mut self.datasets, id),
            Output::Artifact { id } => (&mut self.artifacts, id),
        };
        if !list.contains(&id) {
            list.push(id);
        }
    }
}

/// Why a job failed or was cancelled: an error's kind and what it said, with its context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct JobError {
    /// What kind of failure.
    pub kind: ErrorKind,
    /// What it said.
    pub message: String,
}

impl From<&Error> for JobError {
    fn from(e: &Error) -> Self {
        Self {
            kind: e.kind(),
            message: e.to_string(),
        }
    }
}

/// How a job's work ended, for [`Job::end`].
#[derive(Debug)]
pub enum Ending {
    /// Its work returned.
    Returned(Result<JobResult>),
    /// Its work panicked, saying this.
    Panicked(String),
    /// It never ran: cancelled while queued, or refused the lock.
    NotRun(Error),
}

/// A job: what was asked, where it stands, and what it left.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Job {
    /// Its ID.
    pub id: JobId,
    /// What was asked for.
    pub spec: JobSpec,
    /// Where it stands.
    pub state: JobState,
    /// How far it has got, as its work last said; all the way once it has succeeded.
    pub progress: Progress,
    /// What it left: what its work recorded as it went, and once it has succeeded, what
    /// its work returned.
    #[serde(default)]
    pub result: Option<JobResult>,
    /// Why it failed or was cancelled.
    #[serde(default)]
    pub error: Option<JobError>,
    /// Why it was asked to stop, if it was.
    #[serde(default)]
    pub cancel: Option<CancelReason>,
    /// When it was submitted, by the service's clock.
    pub submitted: UtcTime,
    /// When it started to run.
    #[serde(default)]
    pub started: Option<UtcTime>,
    /// When it ended.
    #[serde(default)]
    pub ended: Option<UtcTime>,
}

impl Job {
    /// A job just submitted, as `spec` asks, at `at`.
    pub fn queued(id: JobId, spec: JobSpec, at: UtcTime) -> Self {
        Self {
            id,
            spec,
            state: JobState::Queued,
            progress: Progress::default(),
            result: None,
            error: None,
            cancel: None,
            submitted: at,
            started: None,
            ended: None,
        }
    }

    /// Starts it, at `at`.
    pub fn start(&mut self, at: UtcTime) {
        self.state = JobState::Running;
        self.started = Some(at);
    }

    /// Takes in `update` from its work: progress, made sound, or an output recorded.
    pub fn apply(&mut self, update: &Update) {
        match update {
            Update::Progress(p) => self.progress = p.clone().normalised(),
            Update::Output(output) => self.result.get_or_insert_default().record(*output),
        }
    }

    /// Marks it asked to stop, for `reason`: whether this is the first time.
    pub fn ask_to_cancel(&mut self, reason: CancelReason) -> bool {
        if self.cancel.is_some() || self.state.is_ended() {
            return false;
        }
        self.cancel = Some(reason);
        true
    }

    /// Ends it as `ending` says, at `at`:
    /// - a result returned: succeeded, all the way, with what its work recorded and returned;
    /// - an error after it was asked to stop, or one of kind `Cancelled`: cancelled;
    /// - any other error, or a panic: failed;
    /// - never run: cancelled if the error is of kind `Cancelled`, else failed.
    ///
    /// Work that misses its token but returns well has succeeded all the same.
    pub fn end(&mut self, ending: Ending, at: UtcTime) {
        let (state, error) = match ending {
            Ending::Returned(Ok(returned)) => {
                let result = self.result.get_or_insert_default();
                for output in returned
                    .datasets
                    .iter()
                    .map(|&id| Output::Dataset { id })
                    .chain(returned.artifacts.iter().map(|&id| Output::Artifact { id }))
                {
                    result.record(output);
                }
                result.summary = returned.summary;
                result.output = returned.output;
                self.progress.fraction = Some(1.0);
                (JobState::Succeeded, None)
            }
            Ending::Returned(Err(e)) => {
                let cancelled = self.cancel.is_some() || e.kind() == ErrorKind::Cancelled;
                let state = if cancelled {
                    JobState::Cancelled
                } else {
                    JobState::Failed
                };
                (state, Some(JobError::from(&e)))
            }
            Ending::Panicked(why) => (
                JobState::Failed,
                Some(JobError {
                    kind: ErrorKind::Internal,
                    message: format!("the job panicked: {why}"),
                }),
            ),
            Ending::NotRun(e) => {
                let state = if e.kind() == ErrorKind::Cancelled {
                    JobState::Cancelled
                } else {
                    JobState::Failed
                };
                (state, Some(JobError::from(&e)))
            }
        };
        self.state = state;
        self.error = error;
        self.ended = Some(at);
    }
}

/// A change to a job, as its service tells every subscriber. A job's events come in the
/// order of its life: `Queued`; `Started`, unless it ended before it ran; any `Progress`,
/// `Output` and `Cancelling`; and `Ended`, last. Tagged by `event`.
///
/// A 1.x may add an event (ADR-0035). So a match outside this crate has an arm for one it
/// doesn't know:
///
/// ```
/// use tetera_job_api::JobEvent;
///
/// fn said(event: &JobEvent) -> &'static str {
///     match event {
///         JobEvent::Queued { .. } => "queued",
///         JobEvent::Started { .. } => "started",
///         JobEvent::Progress { .. } => "progress",
///         JobEvent::Output { .. } => "an output",
///         JobEvent::Cancelling { .. } => "cancelling",
///         JobEvent::Ended { .. } => "ended",
///         _ => "another event",
///     }
/// }
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_job_api::JobEvent;
/// # fn said(event: &JobEvent) -> &'static str {
/// match event {
///     // Each named as above, and no arm for the rest.
/// #   JobEvent::Queued { .. } => "queued",
/// #   JobEvent::Started { .. } => "started",
/// #   JobEvent::Progress { .. } => "progress",
/// #   JobEvent::Output { .. } => "an output",
/// #   JobEvent::Cancelling { .. } => "cancelling",
/// #   JobEvent::Ended { .. } => "ended",
/// }
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
#[non_exhaustive]
pub enum JobEvent {
    /// It was submitted: the job as it was queued.
    Queued {
        /// The job.
        job: Box<Job>,
    },
    /// It started to run.
    Started {
        /// The job's ID.
        id: JobId,
        /// When, by the service's clock.
        at: Timestamp,
    },
    /// Its work said how far it has got.
    Progress {
        /// The job's ID.
        id: JobId,
        /// How far, made sound.
        progress: Progress,
    },
    /// Its work made something.
    Output {
        /// The job's ID.
        id: JobId,
        /// What it made.
        output: Output,
    },
    /// It was asked to stop.
    Cancelling {
        /// The job's ID.
        id: JobId,
        /// Why.
        reason: CancelReason,
        /// When, by the service's clock.
        at: Timestamp,
    },
    /// It ended: the job as it ended.
    Ended {
        /// The job.
        job: Box<Job>,
    },
}

impl JobEvent {
    /// The job it is about.
    pub fn id(&self) -> JobId {
        match self {
            Self::Queued { job } | Self::Ended { job } => job.id,
            Self::Started { id, .. }
            | Self::Progress { id, .. }
            | Self::Output { id, .. }
            | Self::Cancelling { id, .. } => *id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec() -> JobSpec {
        JobSpec::new("smart_scan", "Scan of slide 3", "app", LockUse::Exclusive)
    }

    fn at(s: i64) -> UtcTime {
        UtcTime::from_unix_nanos(s * 1_000_000_000)
    }

    #[test]
    fn a_spec_names_every_problem_it_has() {
        assert!(spec().check().is_ok());
        let bad = JobSpec::new("Smart Scan", " ", "x".repeat(201), LockUse::OptOut);
        let err = bad.check().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidArgument);
        assert_eq!(
            err.message(),
            "kind: `S` is none of lower-case letters, digits, `_` and `.`; title: is empty; \
             owner: is over 200 characters"
        );
        let more = JobSpec::new("", "a\nb", "app", LockUse::OptOut);
        assert_eq!(
            more.problems(),
            ["kind: is empty", "title: has a control character"]
        );
        let long = JobSpec::new("k".repeat(65), "t", "o", LockUse::OptOut);
        assert_eq!(long.problems(), ["kind: is over 64 characters"]);
        let unknown = json!({"kind": "x", "title": "t", "owner": "o", "lock": "exclusive", "y": 1});
        assert!(serde_json::from_value::<JobSpec>(unknown).is_err());
    }

    #[test]
    fn progress_is_made_sound_and_reads_how_far_it_is() {
        let p = Progress::new("site 3")
            .with_fraction(1.5)
            .in_phase("scanning")
            .with_items(3, Some(2))
            .normalised();
        assert_eq!(p.fraction, Some(1.0));
        assert_eq!(
            p.items,
            Some(Items {
                done: 3,
                total: Some(3)
            })
        );
        assert_eq!(p.phase.as_deref(), Some("scanning"));
        assert_eq!(
            Progress::new("")
                .with_fraction(f64::NAN)
                .normalised()
                .fraction,
            None
        );
        assert_eq!(
            Progress::new("").with_fraction(-1.0).normalised().fraction,
            Some(0.0)
        );
        assert_eq!(
            Progress::new("").with_items(1, Some(4)).completed(),
            Some(0.25)
        );
        assert_eq!(Progress::new("").with_items(1, None).completed(), None);
        assert_eq!(Progress::new("").with_items(0, Some(0)).completed(), None);
        assert_eq!(Progress::default().completed(), None);
    }

    #[test]
    fn a_job_that_succeeds_keeps_what_it_recorded_and_what_it_returned() {
        let (a, b, c) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let mut job = Job::queued(JobId::new(), spec(), at(1));
        job.start(at(2));
        job.apply(&Update::Progress(Progress::new("half").with_fraction(0.5)));
        job.apply(&Update::Output(Output::Dataset { id: a }));
        job.apply(&Update::Output(Output::Dataset { id: a }));
        let returned = JobResult::summary("Scanned")
            .with(Output::Dataset { id: a })
            .with(Output::Dataset { id: b })
            .with(Output::Artifact { id: c })
            .with_output(json!({"sites": 12}));
        job.end(Ending::Returned(Ok(returned)), at(3));
        assert_eq!(job.state, JobState::Succeeded);
        assert_eq!(
            (job.progress.fraction, job.progress.message.as_str()),
            (Some(1.0), "half")
        );
        let result = job.result.clone().unwrap();
        assert_eq!((result.datasets, result.artifacts), (vec![a, b], vec![c]));
        assert_eq!(
            (result.summary.as_str(), result.output),
            ("Scanned", json!({"sites": 12}))
        );
        assert_eq!(
            (job.started, job.ended, job.error),
            (Some(at(2)), Some(at(3)), None)
        );
    }

    #[test]
    fn a_job_ends_failed_or_cancelled_as_its_ending_says() {
        let ended = |cancel: Option<CancelReason>, ending: Ending| {
            let mut job = Job::queued(JobId::new(), spec(), at(1));
            job.apply(&Update::Output(Output::Dataset { id: Uuid::nil() }));
            if let Some(reason) = cancel {
                assert!(job.ask_to_cancel(reason.clone()));
                assert!(!job.ask_to_cancel(reason), "once");
            }
            job.end(ending, at(2));
            let error = job.error.clone().unwrap();
            assert_eq!(job.result.as_ref().unwrap().datasets, [Uuid::nil()], "kept");
            (job.state, error.kind, error.message)
        };
        let hardware = || Error::hardware("the stage stalled").context("moving");
        assert_eq!(
            ended(None, Ending::Returned(Err(hardware()))),
            (
                JobState::Failed,
                ErrorKind::Hardware,
                "moving: the stage stalled".into()
            )
        );
        let asked = Some(CancelReason::requested("app"));
        assert_eq!(
            ended(asked, Ending::Returned(Err(hardware()))).0,
            JobState::Cancelled,
            "asked to stop, any error is a cancel"
        );
        assert_eq!(
            ended(None, Ending::Panicked("out of range".into())),
            (
                JobState::Failed,
                ErrorKind::Internal,
                "the job panicked: out of range".into()
            )
        );
        assert_eq!(
            ended(None, Ending::NotRun(Error::cancelled("x"))).0,
            JobState::Cancelled
        );
        assert_eq!(
            ended(None, Ending::NotRun(Error::busy("x"))).0,
            JobState::Failed
        );
        let mut done = Job::queued(JobId::new(), spec(), at(1));
        done.end(Ending::Returned(Ok(JobResult::default())), at(2));
        assert!(
            !done.ask_to_cancel(CancelReason::Shutdown),
            "an ended job isn't asked"
        );
    }

    #[test]
    fn jobs_and_their_events_serialise_tagged_and_with_a_schema() {
        let job = Job::queued(JobId::new(), spec(), at(1));
        let json = serde_json::to_value(&job).unwrap();
        assert_eq!(json["state"], "queued");
        assert_eq!(json["spec"]["lock"], "exclusive");
        assert_eq!(json["submitted"], "1970-01-01T00:00:01Z");
        assert_eq!(serde_json::from_value::<Job>(json).unwrap(), job);
        let event = JobEvent::Output {
            id: job.id,
            output: Output::Artifact { id: Uuid::nil() },
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["event"], "output");
        assert_eq!(json["output"]["kind"], "artifact");
        assert_eq!(serde_json::from_value::<JobEvent>(json).unwrap(), event);
        let queued = JobEvent::Queued {
            job: Box::new(job.clone()),
        };
        assert_eq!(queued.id(), job.id);
        for state in JobState::ALL {
            assert_eq!(serde_json::to_value(state).unwrap(), state.name());
        }
        let schema = serde_json::to_value(schemars::schema_for!(JobEvent)).unwrap();
        assert!(schema.to_string().contains("\"uuid\""), "IDs are UUIDs");
    }
}
