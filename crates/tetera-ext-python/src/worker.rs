//! A worker process (ADR-0030, rule 4): the environment's interpreter, running the SDK's
//! worker for one module, in the extension's folder.
//!
//! - **It is started as** `python -P -m tetera_ext.worker <module>`, with the SDK's folder on
//!   its `PYTHONPATH`, and every other `PYTHON…` variable of the server's left out, so that
//!   nothing of the server's own Python can reach it. It writes no bytecode into the
//!   extension's folder, and doesn't look in the user's site.
//! - **It is put in a job of its own** straight after the spawn, and every process it starts
//!   is in that job too: dropping the job ends them all (P2.08). The job's handle is the
//!   host's, so a worker the server leaves behind, however the server ends, ends with it.
//! - **Its standard input and output are the channel,** and its standard error is the
//!   server's log, line by line, with its last lines kept for the error that says why it
//!   failed.
//! - **Its first message is its `hello`:** the host answers `done` to go on, or refuses it if
//!   it speaks another protocol, or another SDK, than the host's. A `hello` that says its
//!   module didn't import is answered, so that the worker ends of itself.
//! - **Its frames** go through a ring of its own, of 8 regions, as many as the views it keeps;
//!   after each answer, it is told to let go each mapping the ring let go.
//! - **It describes** its nodes, its workflows, its panels and its card types when asked, each
//!   checked as the host checks its own (P2.12b); and runs a workflow when asked to `work`,
//!   answering its calls to the instrument meanwhile.

use crate::channel::{Broken, Channel, Failed, MAX_MESSAGE, Message, Theirs};
use crate::environment::{self, Environment};
use crate::frames::{self, Outputs};
use crate::log::{self, Tail};
use crate::sdk;
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};
use std::fmt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Error, Result};
use tetera_ext_api::cards;
use tetera_ext_api::data::CardType;
use tetera_ext_api::panels::PanelEntry;
use tetera_ext_api::ui::{Settings, SettingsSchema, Values};
use tetera_ext_api::workflow::WorkflowDescriptor;
use tetera_node_api::{Backends, Descriptor, PortType, Value};
use tetera_shm::{Job, Ring};

/// The regions of a worker's ring: as many as the views a worker keeps (ADR-0030).
pub(crate) const RING: usize = 8;

/// What a worker is started for.
#[derive(Debug, Clone)]
pub(crate) struct Launch {
    /// The extension's ID.
    pub id: String,
    /// Its module, by its dotted name.
    pub entry: String,
    /// The folder its package is installed in, which the worker runs in.
    pub package: PathBuf,
    /// Its environment.
    pub environment: Environment,
    /// The folder of the SDK, for the worker's `PYTHONPATH`.
    pub sdk: PathBuf,
}

/// A node, as its worker describes it: its descriptor, and its own time limit, if it has
/// one.
#[derive(Debug, Clone)]
pub(crate) struct Described {
    /// Its descriptor, checked.
    pub descriptor: Descriptor,
    /// How long a run may take, if it says.
    pub timeout: Option<Duration>,
}

/// What a worker describes: its nodes, its workflows, its panels and its card types, each
/// checked as the host checks its own.
#[derive(Debug, Clone, Default)]
pub(crate) struct Description {
    /// Its nodes.
    pub nodes: Vec<Described>,
    /// Its workflows' descriptors.
    pub workflows: Vec<WorkflowDescriptor>,
    /// Its panels.
    pub panels: Vec<PanelEntry>,
    /// Its card types.
    pub card_types: Vec<CardType>,
}

/// How a call to a worker failed.
#[derive(Debug)]
pub(crate) enum Fault {
    /// The call failed, and the worker goes on: the node's error, or the host's refusal of
    /// what the worker gave.
    Call(Error),
    /// The worker is of no more use, and has been ended: it ended of itself, or broke the
    /// channel. Why, in words.
    Worker(String),
}

/// What ends a worker from any thread: its job, which ends it and every process it started.
#[derive(Debug, Clone)]
pub(crate) struct Killer(Arc<Mutex<Option<Job>>>);

impl Killer {
    /// Ends the worker, and whatever it started, now.
    pub(crate) fn kill(&self) {
        let job = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        drop(job);
    }
}

/// A worker process, spawned and in its job.
pub(crate) struct Worker {
    /// The extension's ID.
    id: String,
    child: Child,
    channel: Channel,
    killer: Killer,
    /// The regions its frames are lent in.
    ring: Ring,
    /// The last lines of its log.
    tail: log::Shared,
    /// The thread that reads its log.
    log: Option<JoinHandle<()>>,
    /// Why it is of no more use, once it is, though its last call gave what was asked.
    spent: Option<String>,
}

impl fmt::Debug for Worker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (f.debug_struct("Worker"))
            .field("id", &self.id)
            .field("pid", &self.child.id())
            .field("channel", &self.channel)
            .field("spent", &self.spent)
            .finish_non_exhaustive()
    }
}

impl Worker {
    /// A worker for `launch`, spawned and in a job of its own: not yet greeted.
    pub(crate) fn spawn(launch: &Launch) -> Result<Self> {
        let python = &launch.environment.python;
        let job = Job::new()?;
        let mut command = Command::new(python);
        command
            .args(["-P", "-m", "tetera_ext.worker"])
            .arg(&launch.entry)
            .current_dir(&launch.package)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, _) in std::env::vars_os() {
            let upper = name.to_string_lossy().to_ascii_uppercase();
            if upper.starts_with("PYTHON") || upper == "VIRTUAL_ENV" {
                command.env_remove(&name);
            }
        }
        command
            .env("__PYVENV_LAUNCHER__", &launch.environment.launcher)
            .env("PYTHONPATH", &launch.sdk)
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("PYTHONUNBUFFERED", "1");
        let mut child = command.spawn().map_err(|e| {
            Error::internal(format!("it can't be started, as {}: {e}", python.display()))
        })?;
        if let Err(e) = job.assign(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        // From here, dropping the job on the way out ends the worker.
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(Error::internal("its standard handles weren't piped"));
        };
        let tail: log::Shared = Arc::new(Mutex::new(Tail::default()));
        let unthreaded =
            |e: std::io::Error| Error::internal(format!("its threads can't start: {e}"));
        let log =
            log::follow(stderr, launch.id.clone(), "worker", tail.clone()).map_err(unthreaded)?;
        let channel = Channel::new(stdout, stdin).map_err(unthreaded)?;
        Ok(Self {
            id: launch.id.clone(),
            child,
            channel,
            killer: Killer(Arc::new(Mutex::new(Some(job)))),
            ring: Ring::new(RING)?,
            tail,
            log: Some(log),
            spent: None,
        })
    }

    /// Its process's ID.
    pub(crate) fn pid(&self) -> u32 {
        self.child.id()
    }

    /// What ends it from another thread.
    pub(crate) fn killer(&self) -> Killer {
        self.killer.clone()
    }

    /// Why it is of no more use, if it is, though its last call gave what was asked.
    pub(crate) fn spent(&self) -> Option<&str> {
        self.spent.as_deref()
    }

    /// Its `hello`, answered, and what it describes when asked: the worker of `entry`, ready to
    /// run its nodes and workflows.
    ///
    /// A module that didn't import is [`Fault::Call`], an
    /// [`InvalidArgument`](tetera_core::ErrorKind) in the worker's words; so is a node, a
    /// workflow, a panel or a card type the host won't take.
    pub(crate) fn greet(&mut self, entry: &str) -> Result<Description, Fault> {
        let hello = self.hear()?;
        if hello.kind != "hello" {
            return Err(self.breaks(format!(
                "its first message is `{}`, not `hello`",
                hello.kind
            )));
        }
        if let Some(failed) = hello.fields.get("failed") {
            let why = (failed.get("message").and_then(Json::as_str))
                .unwrap_or("its module didn't import")
                .to_owned();
            // Answered, so that it ends of itself, its traceback in its log.
            let _ = self.channel.answer(hello.id, Ok(Json::Null));
            return Err(Fault::Call(Error::invalid_argument(why)));
        }
        let (protocol, sdk) = (hello.fields.get("protocol"), hello.text("sdk"));
        let module = hello.text("module");
        if protocol.and_then(Json::as_u64) != Some(sdk::PROTOCOL)
            || sdk != Some(sdk::VERSION)
            || module != Some(entry)
        {
            let why = format!(
                "it says it speaks protocol {} with SDK {} for module {}, and the host speaks \
                 protocol {} with SDK `{}` for module `{entry}`",
                protocol.unwrap_or(&Json::Null),
                sdk.map_or("none".to_owned(), |s| format!("`{s}`")),
                module.map_or("none".to_owned(), |m| format!("`{m}`")),
                sdk::PROTOCOL,
                sdk::VERSION,
            );
            let _ = (self.channel).answer(hello.id, Err(Error::invalid_argument(why.clone())));
            return Err(self.ended(Broken::Protocol(why)));
        }
        if let Err(broken) = self.channel.answer(hello.id, Ok(Json::Null)) {
            return Err(self.ended(broken));
        }
        tracing::info!(
            target: "tetera_ext_python",
            extension = %self.id,
            pid = self.child.id(),
            python = hello.text("python").unwrap_or("?"),
            "its worker started"
        );
        let told = self.ask("describe", Map::new())?;
        described(told).map_err(|why| {
            Fault::Call(Error::invalid_argument(format!(
                "module `{entry}` describes {why}"
            )))
        })
    }

    /// Asks whether it answers.
    pub(crate) fn ping(&mut self) -> Result<(), Fault> {
        self.ask("ping", Map::new()).map(drop)
    }

    /// Runs the workflow `id` with `settings`, answering its calls with `calls`: its answer,
    /// what it did and what it gives back.
    pub(crate) fn work(
        &mut self,
        id: &str,
        settings: &Values,
        calls: &mut Theirs<'_>,
    ) -> Result<Json, Fault> {
        let mut fields = Map::new();
        fields.insert("workflow".to_owned(), id.into());
        fields.insert("settings".to_owned(), Json::Object(settings.clone()));
        match self.channel.ask("work", fields, calls) {
            Ok(value) => Ok(value),
            Err(Failed::Answer(e)) => Err(Fault::Call(e)),
            Err(Failed::TooLong(n)) => Err(Fault::Call(too_long("work", n))),
            Err(Failed::Broken(broken)) => Err(self.ended(broken)),
        }
    }

    /// Runs the node `descriptor` with `parameters` on `inputs`, whose outputs are of the
    /// `expected` types: its outputs.
    pub(crate) fn run(
        &mut self,
        descriptor: &Descriptor,
        parameters: &Json,
        inputs: &[&Value],
        expected: &[PortType],
    ) -> Result<Vec<Value>, Fault> {
        let (sent, lent) = frames::lend(&self.ring, inputs).map_err(Fault::Call)?;
        let mut fields = Map::new();
        fields.insert("node".to_owned(), descriptor.id.as_ref().into());
        fields.insert("parameters".to_owned(), parameters.clone());
        fields.insert("inputs".to_owned(), Json::Array(sent));
        let ran = {
            let mut outputs = Outputs::new(&self.ring, descriptor, expected);
            match (self.channel).ask("run", fields, &mut |question| outputs.answer(question)) {
                Ok(answer) => Ok(outputs.take(&answer)),
                Err(failed) => Err(failed),
            }
            // The outputs' regions are released here, the worker having answered.
        };
        // And the inputs' with them.
        drop(lent);
        let ran = match ran {
            Ok(taken) => taken.map_err(Fault::Call),
            Err(Failed::Answer(e)) => Err(Fault::Call(e)),
            Err(Failed::TooLong(n)) => Err(Fault::Call(too_long("run", n))),
            Err(Failed::Broken(broken)) => return Err(self.ended(broken)),
        };
        self.let_go();
        ran
    }

    /// Tells the worker to let go each mapping its ring let go since it was last asked, so
    /// that their memory really goes. A worker that can't be told is spent.
    fn let_go(&mut self) {
        let gone = self.ring.gone();
        if gone.is_empty() {
            return;
        }
        let mut fields = Map::new();
        fields.insert("mappings".to_owned(), json!(gone));
        match self.ask("unmap", fields) {
            Ok(_) => {}
            Err(Fault::Call(e)) => tracing::warn!(
                target: "tetera_ext_python",
                extension = %self.id,
                "its worker didn't let its mappings go: {e}"
            ),
            Err(Fault::Worker(why)) => self.spent = Some(why),
        }
    }

    /// Asks `kind` with `fields`, refusing any question the worker asks meanwhile.
    fn ask(&mut self, kind: &str, fields: Map<String, Json>) -> Result<Json, Fault> {
        let mut none = |question: &Message| {
            Err(Error::invalid_argument(format!(
                "the host answers no `{}` during `{kind}`",
                question.kind
            )))
        };
        match self.channel.ask(kind, fields, &mut none) {
            Ok(value) => Ok(value),
            Err(Failed::Answer(e)) => Err(Fault::Call(e)),
            Err(Failed::TooLong(n)) => Err(Fault::Call(too_long(kind, n))),
            Err(Failed::Broken(broken)) => Err(self.ended(broken)),
        }
    }

    /// The next message, or the worker ended if there is none.
    fn hear(&mut self) -> Result<Message, Fault> {
        match self.channel.hear() {
            Ok(message) => Ok(message),
            Err(broken) => Err(self.ended(broken)),
        }
    }

    /// Breaks the channel for `why`, and ends the worker.
    fn breaks(&mut self, why: String) -> Fault {
        self.ended(Broken::Protocol(why))
    }

    /// Ends the worker, whose channel broke for `broken`, and whatever it started: why, with
    /// how it ended and the last lines of its log.
    fn ended(&mut self, broken: Broken) -> Fault {
        self.killer.kill();
        self.channel.close();
        let status = self.child.wait();
        // Its log closes once every process that had it has ended, as they all have.
        if let Some(log) = self.log.take() {
            let _ = log.join();
        }
        let how = match status {
            Ok(status) => environment::code(status),
            Err(e) => format!("an end that can't be known: {e}"),
        };
        let mut why = match broken {
            Broken::Closed => format!("it ended, with {how}"),
            other => format!("{other}, and it was ended, with {how}"),
        };
        let tail = log::text(&self.tail);
        if !tail.is_empty() {
            why.push_str(". Its log ends:\n");
            why.push_str(&tail);
        }
        self.spent = Some(why.clone());
        Fault::Worker(why)
    }
}

impl Drop for Worker {
    /// Closes its standard input, which ends it, and its job, which ends whatever is left; and
    /// waits until it has ended, so that nothing of it is left once it has dropped: no process,
    /// and no file of its environment held open.
    fn drop(&mut self) {
        self.channel.close();
        self.killer.kill();
        let _ = self.child.wait();
    }
}

/// A question of `kind` too long to send, of `n` bytes.
fn too_long(kind: &str, n: usize) -> Error {
    Error::invalid_argument(format!(
        "its `{kind}` would be a message of {n} bytes, and a message holds at most \
         {MAX_MESSAGE}"
    ))
}

/// What a worker says of a node when asked to describe them.
#[derive(Debug, Deserialize)]
struct Told {
    /// Its descriptor.
    descriptor: Descriptor,
    /// Its time limit, in seconds, if it has one.
    #[serde(default)]
    timeout_s: Option<f64>,
}

/// What a worker says of a workflow when asked to describe them.
#[derive(Debug, Deserialize)]
struct ToldWorkflow {
    /// Its descriptor.
    descriptor: WorkflowDescriptor,
}

/// What a worker describes, in its answer `told` to `describe`, each node, workflow, panel
/// and card type checked as the host takes one from an extension: or what is wrong, in words.
pub(crate) fn described(told: Json) -> std::result::Result<Description, String> {
    // What isn't an object names no nodes, which is refused.
    let mut told = match told {
        Json::Object(told) => told,
        _ => Map::new(),
    };
    Ok(Description {
        nodes: nodes(told.remove("nodes"))?,
        workflows: workflows(told.remove("workflows"))?,
        panels: panels(told.remove("panels"))?,
        card_types: card_types(told.remove("card_types"))?,
    })
}

/// The nodes a worker describes, `told`, each checked as the host takes a node from an
/// extension.
fn nodes(told: Option<Json>) -> std::result::Result<Vec<Described>, String> {
    let nodes: Vec<Told> = serde_json::from_value(told.unwrap_or_default())
        .map_err(|e| format!("its nodes in a way the host can't read: {e}"))?;
    let mut described = Vec::with_capacity(nodes.len());
    for Told {
        descriptor,
        timeout_s,
    } in nodes
    {
        let id = descriptor.id.clone();
        if described.iter().any(|d: &Described| d.descriptor.id == id) {
            return Err(format!("node `{id}` twice"));
        }
        descriptor
            .check()
            .map_err(|e| format!("a node the host won't take: {}", e.message()))?;
        if descriptor.backends != Backends::Cpu {
            return Err(format!(
                "node `{id}` as running other than on the CPU alone"
            ));
        }
        if descriptor.stateful {
            return Err(format!(
                "node `{id}` as stateful, and a worker keeps nothing between runs"
            ));
        }
        let timeout = match timeout_s {
            None => None,
            Some(s) => Some(
                Duration::try_from_secs_f64(s)
                    .ok()
                    .filter(|d| !d.is_zero())
                    .ok_or_else(|| {
                        format!("node `{id}` with a time limit of {s} s, and a limit is above 0")
                    })?,
            ),
        };
        described.push(Described {
            descriptor,
            timeout,
        });
    }
    Ok(described)
}

/// What a worker describes beside its nodes, `told`: none, if it names none, as these came to
/// the protocol after the nodes, at the same version (ADR-0030, rule 16).
fn listed(told: Option<Json>) -> Json {
    told.unwrap_or_else(|| Json::Array(Vec::new()))
}

/// The workflows a worker describes, `told`, each checked as the host's registry checks a
/// workflow (`tetera_workflow_api::workflow::check`): its descriptor, and its settings' schema
/// and their migrations, of which a Python workflow has none.
fn workflows(told: Option<Json>) -> std::result::Result<Vec<WorkflowDescriptor>, String> {
    let told: Vec<ToldWorkflow> = serde_json::from_value(listed(told))
        .map_err(|e| format!("its workflows in a way the host can't read: {e}"))?;
    let mut described: Vec<WorkflowDescriptor> = Vec::with_capacity(told.len());
    for ToldWorkflow { descriptor } in told {
        let id = descriptor.id.clone();
        if described.iter().any(|d| d.id == id) {
            return Err(format!("workflow `{id}` twice"));
        }
        taken(&descriptor).map_err(|e| format!("a workflow the host won't take: {e}"))?;
        described.push(descriptor);
    }
    Ok(described)
}

/// Whether the host takes the workflow `descriptor` describes: its descriptor; its settings,
/// as their constructor takes them, since a worker's come as data; and their migrations and
/// schema, as the registry checks them.
fn taken(descriptor: &WorkflowDescriptor) -> Result<()> {
    descriptor.check()?;
    let own = &descriptor.settings;
    let schema = SettingsSchema::new(
        own.version,
        own.schema.clone(),
        Json::Object(own.defaults.clone()),
    );
    let settings = schema.map(Settings::new);
    (settings.and_then(|s| s.check_migrations().and_then(|()| s.check_schema())))
        .map_err(|e| e.context(format!("workflow `{}`", descriptor.id)))
}

/// The panels a worker describes, `told`, each checked as the host's registry checks one.
fn panels(told: Option<Json>) -> std::result::Result<Vec<PanelEntry>, String> {
    let told: Vec<PanelEntry> = serde_json::from_value(listed(told))
        .map_err(|e| format!("its panels in a way the host can't read: {e}"))?;
    for (i, panel) in told.iter().enumerate() {
        if told[..i].iter().any(|p| p.id == panel.id) {
            return Err(format!("panel `{}` twice", panel.id));
        }
        (panel.check()).map_err(|e| format!("a panel the host won't take: {}", e.message()))?;
    }
    Ok(told)
}

/// The card types a worker describes, `told`, each checked as the host's registry checks one.
fn card_types(told: Option<Json>) -> std::result::Result<Vec<CardType>, String> {
    let told: Vec<CardType> = serde_json::from_value(listed(told))
        .map_err(|e| format!("its card types in a way the host can't read: {e}"))?;
    for (i, card) in told.iter().enumerate() {
        if told[..i].iter().any(|c| c.name == card.name) {
            return Err(format!("card type `{}` twice", card.name));
        }
        (cards::check(card))
            .map_err(|e| format!("a card type the host won't take: {}", e.message()))?;
    }
    Ok(told)
}
