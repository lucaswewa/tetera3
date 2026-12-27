//! A Thing for each workflow (ADR-0014, ADR-0021).
//!
//! Every workflow registered becomes a Thing named by its ID:
//!
//! - **each of its settings is a property,** named as the setting, read and written through
//!   the settings kept for `workflow.<id>`, so that the app's panel and a run read the same.
//!   Its schema is its setting's type, with its limits, its default and its unit ([`units`]);
//!   a write is checked as the workflow's settings check it, and one refused is a 422;
//! - **its panel is the property [`SETTINGS_UI`],** served as [`panels`] says;
//! - **[`RUN`] runs it as a job,** with the settings kept, or those [`RunInput`] gives for that
//!   run alone, into a project. The invocation follows the job: its log tells the job's
//!   events, cancelling it cancels the job, and it ends as the job ends, with the job as its
//!   output, or with its error. Settings refused are the invocation's error at once, and
//!   nothing is queued. The job takes the instrument lock as the workflow's descriptor says.
//!
//! A workflow that can't be served is left out, and the server logs why: one whose ID is
//! the name of an API crate's own Thing or one the server keeps ([`names`]), or one with a
//! setting named as an affordance every workflow's Thing has.
//!
//! **How each Thing gets its own properties.** teta-wot asks a Thing's type for its
//! definition, with no instance to ask, as the server is built. So each workflow's Thing is
//! added from a configuration: a token, under which the Thing and the definition it is to
//! have wait in this module until the server's builder makes it. Its configuration's
//! reading takes them out, and gives the definition to the type's `definition`, which
//! teta-wot calls next, in the same thread. A set dropped before it is added to a builder
//! takes its Things back out; a builder that fails before it makes one leaves it waiting,
//! which costs its memory, and nothing else, until the process ends.

use crate::Host;
use crate::error;
use crate::forward::Forwarder;
use crate::names::{self, RUN, SETTINGS_UI};
use crate::panels::{self, ServedPanel};
use crate::thing_set::ThingSet;
use crate::units;
use schemars::JsonSchema;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;
use teta_wot::prelude::{
    Action, ActionCtx, ActionError, Cancelled, FromConfig, FunctionalProperty, PropertyError,
    Server, Thing, ThingCtx,
};
use teta_wot::{Constraints, PropValue, ThingDefinition};
use tetera_core::{Cancel, Error, Result};
use tetera_ext_api::job::Progress;
use tetera_ext_api::job::{CancelReason, Job, JobEvent, JobId, JobService, JobState, Output};
use tetera_ext_api::ui::{Affordance, AffordanceKind, OwnerId, SettingsStore};
use tetera_ext_api::workflow::{Instrument, Request, Workflow, run};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// The project a run's datasets go into when [`RunInput`] names none.
pub const DEFAULT_PROJECT: &str = "default";

/// Who a run is for, as its job's owner, when [`RunInput`] says no one.
pub const DEFAULT_OWNER: &str = "app";

/// What a run of a workflow is given. Each part may be left out, and `{}` runs the workflow
/// as it is set, into the project [`DEFAULT_PROJECT`], for [`DEFAULT_OWNER`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunInput {
    /// The project its datasets are written into, by name, made if there is none:
    /// `default`, unless given.
    #[serde(default)]
    pub project: Option<String>,
    /// Settings for this run alone, by name, in place of those kept, which stay as they are.
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// What its job is called, for people: the workflow's name, unless given.
    #[serde(default)]
    pub title: Option<String>,
    /// Who it runs for, as its job's owner: `app`, unless given.
    #[serde(default)]
    pub owner: Option<String>,
}

/// The Things for `host`'s workflows, added to `set` in their IDs' order: those that can't be
/// served are left out, each logged with why.
pub(crate) fn add_all(host: &Host, mut set: ThingSet) -> ThingSet {
    for (id, registered) in host.registrar().workflows().iter() {
        match Made::of(host, registered.item.clone()) {
            Ok(made) => set = made.add_to(set),
            Err(why) => tracing::error!(
                workflow = id,
                extension = %registered.by,
                "workflow `{id}`, of {}, isn't served: {why}",
                registered.by
            ),
        }
    }
    set
}

/// The type a setting's property is served as, from its schema's `type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Type {
    Number,
    Integer,
    Boolean,
    String,
    /// Anything else, as JSON: an array, an object, or a type the schema doesn't say.
    Json,
}

impl Type {
    fn of(schema: &Value) -> Self {
        match schema.get("type").and_then(Value::as_str) {
            Some("number") => Self::Number,
            Some("integer") => Self::Integer,
            Some("boolean") => Self::Boolean,
            Some("string") => Self::String,
            _ => Self::Json,
        }
    }
}

/// The limits of a setting of type `of` whose schema is `schema`, as teta-wot's
/// [`Constraints`] can say them: bounds of numbers, a multiple of integers, and the lengths
/// of strings. The setting's own check holds the rest.
fn constraints(of: Type, schema: &Value) -> Constraints {
    let mut limits = Constraints::new();
    let number = |key: &str| schema.get(key).and_then(Value::as_f64);
    let integer = |key: &str| schema.get(key).and_then(Value::as_i64);
    let length = |key: &str| schema.get(key).and_then(Value::as_u64);
    match of {
        Type::Number => {
            limits.ge = number("minimum").map(Into::into);
            limits.le = number("maximum").map(Into::into);
            limits.gt = number("exclusiveMinimum").map(Into::into);
            limits.lt = number("exclusiveMaximum").map(Into::into);
        }
        Type::Integer => {
            limits.ge = integer("minimum").map(Into::into);
            limits.le = integer("maximum").map(Into::into);
            limits.gt = integer("exclusiveMinimum").map(Into::into);
            limits.lt = integer("exclusiveMaximum").map(Into::into);
            limits.multiple_of = integer("multipleOf").filter(|m| *m > 0).map(Into::into);
        }
        Type::String => {
            limits.min_length = length("minLength");
            limits.max_length = length("maxLength");
        }
        Type::Boolean | Type::Json => {}
    }
    limits
}

/// A setting, as its property is defined.
struct Setting {
    name: String,
    of: Type,
    limits: Constraints,
    default: Option<Value>,
    unit: Option<String>,
    title: Option<String>,
    description: Option<String>,
}

impl Setting {
    fn add_to(self, definition: ThingDefinition<WorkflowThing>) -> ThingDefinition<WorkflowThing> {
        match self.of {
            Type::Number => self.typed::<f64>(definition),
            Type::Integer => self.typed::<i64>(definition),
            Type::Boolean => self.typed::<bool>(definition),
            Type::String => self.typed::<String>(definition),
            Type::Json => self.typed::<Value>(definition),
        }
    }

    fn typed<V: PropValue>(
        self,
        definition: ThingDefinition<WorkflowThing>,
    ) -> ThingDefinition<WorkflowThing> {
        let (read, write) = (self.name.clone(), self.name.clone());
        let mut property =
            FunctionalProperty::<WorkflowThing, V>::blocking_getter(move |t| t.read(&read))
                .blocking_setter(move |t, value: V| t.write(&write, value))
                .constraints(self.limits);
        if let Some(default) = self
            .default
            .and_then(|d| serde_json::from_value::<V>(d).ok())
        {
            property = property.default_value(default);
        }
        if let Some(unit) = self.unit {
            property = property.unit(unit);
        }
        if let Some(title) = self.title {
            property = property.title(title);
        }
        if let Some(description) = self.description {
            property = property.description(description);
        }
        definition.property(self.name, property)
    }
}

/// What a workflow's Thing is defined as: its title and description, and its settings.
struct Spec {
    title: String,
    description: String,
    settings: Vec<Setting>,
}

impl Spec {
    fn definition(self) -> ThingDefinition<WorkflowThing> {
        let mut definition = ThingDefinition::new(self.title).description(self.description);
        for setting in self.settings {
            definition = setting.add_to(definition);
        }
        let settings_ui = FunctionalProperty::<WorkflowThing, ServedPanel>::getter(
            |t: Arc<WorkflowThing>| async move { Ok(t.settings_ui()) },
        )
        .doc(
            "The workflow's panel.\n\nWhat the app draws for it, as `tetera-ui-api`'s \
             `schema/panel.schema.json` has it, each element bound to what isn't served \
             marked broken.",
        );
        let run = Action::new(
            |t: Arc<WorkflowThing>, ctx: ActionCtx, input: RunInput| async move {
                t.run(ctx, input).await
            },
        )
        .global_lock(false)
        .doc(
            "Runs the workflow as a job.\n\nWith the settings kept for it, or those given for \
             this run alone, into the project named, made if there is none. The invocation \
             follows the job: its log tells the job's progress, cancelling it cancels the \
             job, and it ends as the job ends, with the job as its output. Settings refused \
             are its error at once, and nothing is queued. The job holds the instrument lock \
             as the workflow says, after the jobs before it.",
        );
        definition
            .property(SETTINGS_UI, settings_ui)
            .action(RUN, run)
    }
}

/// A workflow's Thing, and the definition it is to have.
struct Made {
    thing: WorkflowThing,
    spec: Spec,
}

impl Made {
    /// The Thing of `workflow` for `host`, or why it can't be served.
    fn of(host: &Host, workflow: Arc<dyn Workflow>) -> std::result::Result<Self, String> {
        let descriptor = workflow.descriptor();
        let id = descriptor.id.clone();
        if let Some(problem) = names::workflow_name_problem(&id) {
            return Err(problem);
        }
        let owner = descriptor.owner().map_err(|e| e.to_string())?;
        let schema = &descriptor.settings;
        let properties = schema.schema.get("properties").and_then(Value::as_object);
        // The schema's settings in its order, then any that only the defaults name.
        let mut order: Vec<&str> = (properties.into_iter().flatten())
            .map(|(name, _)| name.as_str())
            .collect();
        for name in schema.defaults.keys() {
            if !order.contains(&name.as_str()) {
                order.push(name);
            }
        }
        let fields = panels::fields(&descriptor.panel);
        let mut settings = Vec::new();
        for name in order {
            if let Some(problem) = names::setting_name_problem(name) {
                return Err(format!("its setting `{name}`: {problem}"));
            }
            let own = properties.and_then(|p| p.get(name)).unwrap_or(&Value::Null);
            let shown = fields.iter().find(|f| f.property == name);
            let text = |key: &str| own.get(key).and_then(Value::as_str).map(str::to_owned);
            let default = schema.defaults.get(name).cloned();
            // One with no default reads as null until it is set: any JSON, then.
            let of = default.as_ref().map_or(Type::Json, |_| Type::of(own));
            settings.push(Setting {
                name: name.to_owned(),
                of,
                limits: constraints(of, own),
                default,
                unit: units::of_setting(name, own, &descriptor.panel),
                title: text("title").or_else(|| shown.map(|f| f.label.clone())),
                description: text("description").or_else(|| shown.and_then(|f| f.help.clone())),
            });
        }
        let properties = (settings.iter().map(|s| s.name.clone()))
            .chain([SETTINGS_UI.to_owned()])
            .collect();
        let spec = Spec {
            title: descriptor.name.clone(),
            description: descriptor.blurb.clone(),
            settings,
        };
        let thing = WorkflowThing {
            id,
            workflow,
            owner,
            instrument: host.instrument().clone(),
            jobs: host.jobs().clone(),
            properties,
            server: OnceLock::new(),
        };
        Ok(Self { thing, spec })
    }

    /// `set`, with the Thing, which waits under a token of its own until the server's
    /// builder makes it.
    fn add_to(self, set: ThingSet) -> ThingSet {
        let name = self.thing.id.clone();
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        waiting().insert(token, self);
        let ticket = Ticket(Some(token));
        let named = name.clone();
        set.add(
            name,
            Box::new(move |builder| {
                let mut ticket = ticket;
                // The builder takes it from here: dropped, the ticket leaves it waiting.
                let token = ticket.0.take();
                builder.thing_from_config::<WorkflowThing>(named, json!({ "token": token }))
            }),
        )
    }
}

/// The next token.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// The workflows' Things that wait for a server's builder, by token.
static WAITING: Mutex<BTreeMap<u64, Made>> = Mutex::new(BTreeMap::new());

fn waiting() -> MutexGuard<'static, BTreeMap<u64, Made>> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    /// The definition of the Thing the server's builder is making in this thread: given by
    /// its configuration's reading, and taken by `definition`, which teta-wot calls next.
    static DEFINING: RefCell<Option<Spec>> = const { RefCell::new(None) };
}

/// A Thing's token, while it waits in a set: dropped with the set, it takes the Thing back
/// out.
struct Ticket(Option<u64>);

impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(token) = self.0.take() {
            waiting().remove(&token);
        }
    }
}

/// A workflow Thing's configuration, read: the Thing and its definition, taken from where
/// they waited under the configuration's token.
pub(crate) struct Claimed(Made);

impl<'de> Deserialize<'de> for Claimed {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Token {
            token: u64,
        }
        let Token { token } = Token::deserialize(deserializer)?;
        let made = waiting().remove(&token);
        made.map(Claimed)
            .ok_or_else(|| D::Error::custom(format!("no workflow's Thing waits as {token}")))
    }
}

/// A workflow, served as a Thing.
pub(crate) struct WorkflowThing {
    id: String,
    workflow: Arc<dyn Workflow>,
    owner: OwnerId,
    instrument: Instrument,
    jobs: Arc<dyn JobService>,
    /// Its own properties: its settings, and its panel.
    properties: Vec<String>,
    /// The server, once it has started: who its panel's other Things are.
    server: OnceLock<Server>,
}

impl FromConfig for WorkflowThing {
    type Config = Claimed;

    fn from_config(config: Claimed) -> Self {
        let Claimed(Made { thing, spec }) = config;
        DEFINING.with(|defining| *defining.borrow_mut() = Some(spec));
        thing
    }
}

impl Thing for WorkflowThing {
    fn definition() -> ThingDefinition<Self> {
        match DEFINING.with(|defining| defining.borrow_mut().take()) {
            Some(spec) => spec.definition(),
            // Only `from_config` makes one, and gives its definition first.
            None => ThingDefinition::new("A workflow"),
        }
    }

    fn start(self: Arc<Self>, ctx: ThingCtx) -> impl Future<Output = anyhow::Result<()>> + Send {
        let _ = self.server.set(ctx.server().clone());
        let (_, missing) = panels::serve(&self.workflow.descriptor().panel, |a| self.has(a));
        for affordance in missing {
            tracing::warn!(
                workflow = %self.id,
                "workflow `{}`'s panel binds {affordance}, which isn't served: it is drawn broken",
                self.id
            );
        }
        async { Ok(()) }
    }
}

impl WorkflowThing {
    fn store(&self) -> &dyn SettingsStore {
        &*self.instrument.settings
    }

    /// The setting `name`, as kept for the workflow.
    fn read<V: DeserializeOwned>(&self, name: &str) -> std::result::Result<V, PropertyError> {
        let settings = self.workflow.settings();
        let mut values =
            (settings.read(self.store(), &self.owner)).map_err(|e| error::property(e, None))?;
        let value = values.remove(name).unwrap_or(Value::Null);
        serde_json::from_value(value).map_err(|e| {
            let e = Error::internal(format!(
                "`{}`'s setting `{name}` doesn't read: {e}",
                self.id
            ));
            error::property(e, None)
        })
    }

    /// Keeps `value` as the setting `name`, as the workflow's settings check it.
    fn write<V: Serialize>(&self, name: &str, value: V) -> std::result::Result<(), PropertyError> {
        let value = serde_json::to_value(value).map_err(|e| {
            let e = Error::internal(format!("`{}`'s setting `{name}` won't write: {e}", self.id));
            error::property(e, None)
        })?;
        let settings = self.workflow.settings();
        (settings.set(self.store(), &self.owner, name, value.clone()))
            .map(drop)
            .map_err(|e| error::property(e, Some(&value)))
    }

    /// Whether it serves `affordance`, if it is its own, or the server serves the Thing it
    /// names, if it isn't.
    fn has(&self, affordance: &Affordance) -> bool {
        match affordance.thing.as_deref() {
            Some(thing) if thing != self.id => panels::served(self.server.get(), thing),
            _ => match affordance.kind {
                AffordanceKind::Property => self.properties.contains(&affordance.name),
                AffordanceKind::Action => affordance.name == RUN,
            },
        }
    }

    /// Its panel, as served.
    fn settings_ui(&self) -> ServedPanel {
        panels::serve(&self.workflow.descriptor().panel, |a| self.has(a)).0
    }

    /// Queues a run as `input` asks: its job, as it was queued.
    fn submit(&self, input: RunInput) -> Result<Job> {
        let RunInput {
            project,
            settings,
            title,
            owner,
        } = input;
        let project = project.as_deref().unwrap_or(DEFAULT_PROJECT);
        let project = self.instrument.store.ensure_project(project)?;
        let owner = owner.as_deref().unwrap_or(DEFAULT_OWNER);
        let mut request = Request::new(&self.id, project.id, owner).with_settings(settings);
        if let Some(title) = title {
            request = request.titled(title);
        }
        run::submit(&*self.jobs, &self.instrument, request)
    }

    /// Runs it as a job, as `input` asks, and follows the job until it ends: the job, as it
    /// ended well; or the job's error, or its cancel.
    async fn run(
        self: Arc<Self>,
        ctx: ActionCtx,
        input: RunInput,
    ) -> std::result::Result<Job, ActionError> {
        // Told every job's events from before this one is queued, so that none of its is missed.
        let told = self.jobs.subscribe();
        let queued = {
            let thing = self.clone();
            ctx.blocking(move |_| thing.submit(input)).await
        };
        let job = queued.map_err(error::action)?;
        let id = job.id;
        tracing::info!("`{}` is queued as job {id}: {}", self.id, job.spec.title);
        let (pass, mut passed) = unbounded_channel();
        let forwarder = Forwarder::new();
        let forwarding = forwarder.start(&format!("run {id}"), told, move |event: JobEvent| {
            if event.id() != id {
                return true;
            }
            let last = matches!(event, JobEvent::Ended { .. });
            pass.send(event).is_ok() && !last
        });
        if let Err(e) = forwarding {
            self.cancel(id, "its run couldn't follow it").await;
            return Err(error::action(e));
        }
        let ended = self.follow(&ctx, id, &mut passed).await;
        forwarder.stop().await;
        ended.and_then(outcome)
    }

    /// Follows the job `id` through what `passed` passes on, telling its events in the
    /// invocation's log, and cancelling it if the invocation is: the job, once it has ended.
    async fn follow(
        &self,
        ctx: &ActionCtx,
        id: JobId,
        passed: &mut UnboundedReceiver<JobEvent>,
    ) -> std::result::Result<Job, ActionError> {
        let mut asked = false;
        let mut said = String::new();
        loop {
            tokio::select! {
                event = passed.recv() => match event {
                    Some(JobEvent::Ended { job }) => return Ok(*job),
                    Some(event) => tell(&event, &mut said),
                    None => return self.until_it_ends(ctx, id, asked).await,
                },
                _ = ctx.cancelled(), if !asked => {
                    asked = true;
                    self.cancel(id, &cancelled_by(ctx)).await;
                }
            }
        }
    }

    /// The job `id`, once it has ended, as its service's wait gives it, for a run whose
    /// service tells no more of it, cancelling it if the invocation is and hasn't `asked`
    /// already.
    async fn until_it_ends(
        &self,
        ctx: &ActionCtx,
        id: JobId,
        mut asked: bool,
    ) -> std::result::Result<Job, ActionError> {
        tracing::warn!("the job service tells no more of job {id}: its run waits for its end");
        let jobs = self.jobs.clone();
        let mut ended =
            tokio::task::spawn_blocking(move || jobs.wait(id, Duration::MAX, &Cancel::new()));
        loop {
            tokio::select! {
                job = &mut ended => {
                    return job.map_err(ActionError::from)?.map_err(error::action);
                }
                _ = ctx.cancelled(), if !asked => {
                    asked = true;
                    self.cancel(id, &cancelled_by(ctx)).await;
                }
            }
        }
    }

    /// Asks the job `id` to stop, as `by` asks, off the async threads. One that has ended
    /// already can't be: that is logged, and nothing more.
    async fn cancel(&self, id: JobId, by: &str) {
        let (jobs, reason) = (self.jobs.clone(), CancelReason::requested(by));
        let asked = tokio::task::spawn_blocking(move || jobs.cancel(id, reason)).await;
        match asked {
            Ok(Ok(_)) => tracing::info!("job {id} was asked to stop"),
            Ok(Err(e)) => tracing::info!("job {id} wasn't asked to stop: {e}"),
            Err(e) => tracing::warn!("job {id} wasn't asked to stop: {e}"),
        }
    }
}

/// Who a job is cancelled by when its run's invocation is: the invocation.
fn cancelled_by(ctx: &ActionCtx) -> String {
    format!("its run's invocation {}", ctx.invocation_id())
}

/// A run's end, as its job ended: the job, if it succeeded; its error, if it failed; a
/// cancel, if it was cancelled.
fn outcome(job: Job) -> std::result::Result<Job, ActionError> {
    match job.state {
        JobState::Succeeded => Ok(job),
        JobState::Cancelled => Err(ActionError::from(Cancelled)),
        _ => {
            let error = match &job.error {
                Some(e) => Error::new(e.kind, e.message.clone()),
                None => Error::internal(format!("job {} failed, and said nothing", job.id)),
            };
            Err(error::action(error))
        }
    }
}

/// Tells `event` in the invocation's log, a line each, but progress only as it changes:
/// `said` is the last progress told.
fn tell(event: &JobEvent, said: &mut String) {
    match event {
        JobEvent::Queued { .. } | JobEvent::Ended { .. } => {}
        JobEvent::Started { id, .. } => tracing::info!("job {id} started"),
        JobEvent::Progress { progress, .. } => {
            let line = progress_line(progress);
            if line != *said {
                tracing::info!("{line}");
                *said = line;
            }
        }
        JobEvent::Output { output, .. } => match output {
            Output::Dataset { id } => tracing::info!("it made dataset {id}"),
            Output::Artifact { id } => tracing::info!("it attached artifact {id}"),
        },
        JobEvent::Cancelling { id, reason, .. } => {
            tracing::info!("job {id} is stopping: {reason}");
        }
        other => tracing::info!("job {}: {other:?}", other.id()),
    }
}

/// `progress` as a line of the log: how far, to the percent, the phase, the items, and what
/// it says.
fn progress_line(progress: &Progress) -> String {
    let mut parts = Vec::new();
    if let Some(done) = progress.completed() {
        parts.push(format!("{:.0}%", done * 100.0));
    }
    if let Some(phase) = &progress.phase {
        parts.push(phase.clone());
    }
    if let Some(items) = progress.items {
        match items.total {
            Some(total) => parts.push(format!("{} of {total}", items.done)),
            None => parts.push(format!("{} done", items.done)),
        }
    }
    let head = parts.join(", ");
    match (head.is_empty(), progress.message.is_empty()) {
        (true, _) => progress.message.clone(),
        (false, true) => head,
        (false, false) => format!("{head}: {}", progress.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::Registrar;
    use tetera_ext_api::core::Clock;
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::job::{FakeJobService, JobResult};
    use tetera_ext_api::semver::Version;
    use tetera_ext_api::ui::{Settings, SettingsSchema, Values};
    use tetera_ext_api::workflow::fake::FakeInstrument;
    use tetera_ext_api::workflow::{Category, Context, WorkflowDescriptor};

    #[test]
    fn a_settings_type_and_limits_are_read_from_its_schema() {
        let speed = json!({"type": "number", "minimum": 0, "exclusiveMaximum": 2.5});
        assert_eq!(Type::of(&speed), Type::Number);
        let limits = constraints(Type::Number, &speed);
        assert_eq!(limits.ge, Some(0.0.into()));
        assert_eq!(limits.lt, Some(2.5.into()));
        assert_eq!(limits.le, None);
        let frames = json!({"type": "integer", "minimum": 1, "maximum": 1.5, "multipleOf": 2});
        let limits = constraints(Type::of(&frames), &frames);
        assert_eq!(limits.ge, Some(1.into()));
        // A bound of an integer that isn't one is left to the setting's own check.
        assert_eq!(limits.le, None);
        assert_eq!(limits.multiple_of, Some(2.into()));
        let name = json!({"type": "string", "minLength": 1, "maxLength": 64});
        let limits = constraints(Type::of(&name), &name);
        assert_eq!((limits.min_length, limits.max_length), (Some(1), Some(64)));
        for other in [
            json!({"type": "array"}),
            json!({"$ref": "#/$defs/Mode"}),
            Value::Null,
        ] {
            assert_eq!(Type::of(&other), Type::Json, "{other}");
            assert!(constraints(Type::Json, &other).is_empty());
        }
        assert_eq!(Type::of(&json!({"type": "boolean"})), Type::Boolean);
    }

    #[test]
    fn progress_is_told_as_a_line_of_what_is_known() {
        let mut progress = Progress::new("moving to field 4");
        assert_eq!(progress_line(&progress), "moving to field 4");
        progress = progress.with_fraction(0.25).in_phase("scanning");
        assert_eq!(progress_line(&progress), "25%, scanning: moving to field 4");
        let counted = Progress::default().with_items(3, None);
        assert_eq!(progress_line(&counted), "3 done");
        let of = Progress::default().with_items(3, Some(12));
        assert_eq!(progress_line(&of), "25%, 3 of 12");
    }

    #[test]
    fn a_configuration_whose_thing_isnt_waiting_is_refused_and_the_server_isnt_built() {
        let read = serde_json::from_value::<Claimed>(json!({"token": u64::MAX}));
        let refused = read.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("no workflow's Thing waits"), "{refused}");
        assert!(serde_json::from_value::<Claimed>(json!({"token": null})).is_err());
        let builder = teta_wot::server::ThingServer::builder().api_prefix(crate::API_PREFIX);
        let built =
            (builder.thing_from_config::<WorkflowThing>("toy", json!({"token": u64::MAX}))).build();
        let refused = built.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("no workflow's Thing waits"), "{refused}");
    }

    /// A workflow that does nothing, with one setting.
    struct Idle(WorkflowDescriptor, Settings);

    impl Idle {
        fn workflow(id: &str) -> Arc<dyn Workflow> {
            let schema = json!({"type": "object", "properties": {"on": {"type": "boolean"}}});
            let schema = SettingsSchema::new(1, schema, json!({"on": false})).unwrap();
            let descriptor = WorkflowDescriptor::new(id, "Idle", Category::Capture, schema.clone())
                .blurb("Does nothing.");
            Arc::new(Self(descriptor, Settings::new(schema)))
        }
    }

    impl Workflow for Idle {
        fn descriptor(&self) -> &WorkflowDescriptor {
            &self.0
        }

        fn settings(&self) -> &Settings {
            &self.1
        }

        fn run(&self, _: &Context, _: Values) -> Result<JobResult> {
            Ok(JobResult::default())
        }
    }

    fn host(workflow: Arc<dyn Workflow>) -> (FakeInstrument, Host) {
        let mut registrar = Registrar::new();
        let about = About::new("tetera.test", "Test", Version::new(1, 0, 0));
        let register = move |r: &mut Registrar| r.workflow(workflow.clone());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        let bench = FakeInstrument::new();
        let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
        let jobs = Arc::new(FakeJobService::new(clock.clone()));
        let host = Host::builder(Arc::new(registrar), bench.instrument(), jobs, clock).build();
        (bench, host)
    }

    fn waits(id: &str) -> bool {
        waiting().values().any(|made| made.thing.id == id)
    }

    #[test]
    fn a_set_dropped_before_a_server_is_built_of_it_takes_its_things_back_out() {
        let (_bench, host) = host(Idle::workflow("dropped_unbuilt"));
        let set = crate::things(&host);
        assert_eq!(set.names(), ["panels", "dropped_unbuilt"]);
        assert!(waits("dropped_unbuilt"));
        drop(set);
        assert!(!waits("dropped_unbuilt"));
        // Built, the server has it, and nothing waits.
        let set = crate::things(&host);
        let builder = teta_wot::server::ThingServer::builder().api_prefix(crate::API_PREFIX);
        let server = set.add_to(builder).build().unwrap();
        assert!(server.runtime().thing("dropped_unbuilt").is_some());
        assert!(!waits("dropped_unbuilt"));
    }
}
