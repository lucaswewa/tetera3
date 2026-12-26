//! The `power` Thing (P2.16, ADR-0032): restarting the service, and rebooting or shutting
//! down the PC, each asked for and then confirmed within 30 s, logged, and with a dry run.
//! Tetera's power actions (its ADR-0024, under WSL), ported to Windows.
//!
//! - **The commands** are [`Power::commands`]': PowerShell's `Restart-Service`, which asks the
//!   Service Control Manager to stop the service [`SERVICE`] and start it again, started and
//!   left running, as it outlives the server; and `shutdown.exe`, which reboots the PC or
//!   shuts it down after `[power] delay_s`.
//! - **Two steps:** [`Power::request`] answers with a token, which [`Power::confirm`] must give
//!   back within [`CONFIRM_WITHIN`], once, on the host's clock; only then does anything run.
//! - **A dry run** goes through both steps and logs each command instead of running it. A
//!   request asks for one, or the server makes every request one, `[power] dry_run`, and its
//!   programs then refuse to act as well ([`Programs::without_acting`]).
//! - **A hardware job** queued or running, one that holds the instrument lock, refuses a
//!   request, and its confirmation, naming the job, unless the request is forced. A dry run
//!   is refused too, so that it shows what the action would meet.
//! - **Only the service restarts itself:** a server that `sc.exe queryex` doesn't name as the
//!   service's process runs in a console, and restarting is unavailable there, saying why.

use crate::programs::{Command, FakePrograms, POWERSHELL, Printed, Programs};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use teta_wot::prelude::{Action, ActionCtx, FunctionalProperty, Thing, ThingCtx, ThingDefinition};
use tetera_api_core::{Host, error};
use tetera_core::{Clock, Error, MonoTime, Result, UtcTime};
use tetera_job_api::{Job, JobQuery, JobService, LockUse};

/// How long a request waits for its confirmation.
pub const CONFIRM_WITHIN: Duration = Duration::from_secs(30);

/// The service's name in the Service Control Manager, as P2.15's installer registers it:
/// the server's `service::NAME` must be the same.
pub const SERVICE: &str = "Tetera";

/// The most requests that wait at once: a request past them forgets the oldest.
pub const PENDING_AT_MOST: usize = 32;

/// How long `shutdown.exe` may take: it only asks Windows to act, and returns.
const ACT_WITHIN: Duration = Duration::from_secs(10);

/// How long `sc.exe queryex` may take.
const ASK_WITHIN: Duration = Duration::from_secs(10);

/// The server's configuration's `[power]` table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PowerSettings {
    /// Every request a dry run, whatever it asks, and every command that acts refused: for
    /// a server that mustn't act, as the tests' servers mustn't.
    pub dry_run: bool,
    /// Seconds Windows waits before it reboots or shuts down, in which `shutdown /a`
    /// cancels it.
    pub delay_s: u32,
}

impl Default for PowerSettings {
    /// Acting, and 5 s before a reboot or a shutdown, so that the answer reaches the client
    /// first.
    fn default() -> Self {
        Self {
            dry_run: false,
            delay_s: 5,
        }
    }
}

/// A power action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    /// Restart Tetera's service.
    RestartService,
    /// Reboot the PC.
    Reboot,
    /// Shut the PC down.
    Shutdown,
}

impl PowerAction {
    /// Every action, in the Power tab's order.
    pub const ALL: [Self; 3] = [Self::RestartService, Self::Reboot, Self::Shutdown];

    /// Its name, as the API takes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::RestartService => "restart_service",
            Self::Reboot => "reboot",
            Self::Shutdown => "shutdown",
        }
    }

    /// What it does, for a person.
    pub fn what(self) -> &'static str {
        match self {
            Self::RestartService => {
                "Restarts Tetera's service: unfinished work is cancelled, and it is back in \
                 seconds"
            }
            Self::Reboot => "Reboots the PC, and with it the service: unfinished work is cancelled",
            Self::Shutdown => "Shuts the PC down: someone must switch it on again",
        }
    }
}

impl fmt::Display for PowerAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// An action asked for: what the `request` action takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    /// The action: `restart_service`, `reboot` or `shutdown`.
    pub action: PowerAction,
    /// Whether it is a dry run, which runs nothing: false if not given.
    #[serde(default)]
    pub dry_run: bool,
    /// Whether it goes ahead while a hardware job is queued or running: false if not given.
    #[serde(default)]
    pub force: bool,
}

impl Ask {
    /// `action`, for real and unforced.
    pub fn new(action: PowerAction) -> Self {
        Self {
            action,
            dry_run: false,
            force: false,
        }
    }

    /// The same, as a dry run.
    pub fn dry_run(mut self) -> Self {
        self.dry_run = true;
        self
    }

    /// The same, forced.
    pub fn forced(mut self) -> Self {
        self.force = true;
        self
    }
}

/// A request's token, given back: what the `confirm` action takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Confirm {
    /// The token the request was answered with.
    pub token: String,
}

/// A request, waiting for its confirmation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Request {
    /// What confirms it, once: 32 hexadecimal digits.
    pub token: String,
    /// The action.
    pub action: PowerAction,
    /// Whether it is a dry run.
    pub dry_run: bool,
    /// The commands it would run.
    pub commands: Vec<String>,
    /// When it expires, unconfirmed, in UTC.
    pub expires: UtcTime,
}

/// A confirmed request's end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Outcome {
    /// The action.
    pub action: PowerAction,
    /// Whether it was a dry run, which ran nothing.
    pub dry_run: bool,
    /// The commands it ran, or would have.
    pub commands: Vec<String>,
    /// What each command said, none for a dry run.
    pub output: Vec<String>,
}

/// An action as the Power tab shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ActionInfo {
    /// The action.
    pub action: PowerAction,
    /// What it does.
    pub what: String,
    /// The commands it runs.
    pub commands: Vec<String>,
    /// Why it can't be asked for on this server, if it can't: the service's restart, in a
    /// console.
    pub unavailable: Option<String>,
}

/// The actions, and whether the server makes every one a dry run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Actions {
    /// Every request a dry run.
    pub dry_run: bool,
    /// How long a request waits for its confirmation, in s.
    pub confirm_within_s: f64,
    /// Each action.
    pub actions: Vec<ActionInfo>,
}

/// A request not yet confirmed.
#[derive(Debug, Clone)]
struct Pending {
    token: String,
    action: PowerAction,
    dry_run: bool,
    force: bool,
    made: MonoTime,
}

/// Whether this process is the service, as `sc.exe queryex` says it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AsService {
    /// It is.
    Is,
    /// It isn't, as the service is as this says: `isn't installed`.
    Not(String),
}

/// What `sc.exe queryex` printed, `printed`, says of the service for the process `me`: none
/// if it says nothing for sure. It fails with 1060 for a service that isn't installed, and
/// otherwise says the service's process, 0 while it is stopped.
fn as_service(printed: &Printed, me: u32) -> Option<AsService> {
    /// `ERROR_SERVICE_DOES_NOT_EXIST`.
    const NOT_INSTALLED: i32 = 1060;
    if printed.code == Some(NOT_INSTALLED) {
        return Some(AsService::Not("isn't installed".into()));
    }
    if !printed.success() {
        return None;
    }
    let pid = printed.out.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == "PID").then(|| value.trim().parse::<u32>().ok())?
    })?;
    Some(match pid {
        pid if pid == me => AsService::Is,
        0 => AsService::Not("is stopped".into()),
        pid => AsService::Not(format!("runs as process {pid}")),
    })
}

impl FakePrograms {
    /// The service [`SERVICE`], as `sc.exe queryex` says it: running as the process `pid`, or
    /// not installed. `Some(std::process::id())` makes this process the service, which may
    /// restart itself.
    pub fn service(&self, pid: Option<u32>) {
        let printed = match pid {
            Some(pid) => Printed::ok(format!(
                "SERVICE_NAME: {SERVICE}\n        TYPE               : 10  WIN32_OWN_PROCESS\n        \
                 STATE              : 4  RUNNING\n                                \
                 (STOPPABLE, NOT_PAUSABLE, ACCEPTS_SHUTDOWN)\n        WIN32_EXIT_CODE    : 0  \
                 (0x0)\n        SERVICE_EXIT_CODE  : 0  (0x0)\n        CHECKPOINT         : \
                 0x0\n        WAIT_HINT          : 0x0\n        PID                : {pid}\n        \
                 FLAGS              :"
            )),
            None => Printed {
                code: Some(1060),
                out: "[SC] EnumQueryServicesStatus:OpenService FAILED 1060:\n\nThe specified \
                      service does not exist as an installed service."
                    .into(),
                err: String::new(),
            },
        };
        self.answer("sc.exe", printed);
    }
}

/// The power actions: their settings, the programs they run, the requests waiting, and
/// whether this server is the service.
pub struct Power {
    settings: PowerSettings,
    programs: Programs,
    clock: Arc<dyn Clock>,
    /// What `sc` said for sure of the service, once it has.
    service: Mutex<Option<AsService>>,
    pending: Mutex<Vec<Pending>>,
}

impl fmt::Debug for Power {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Power")
            .field("settings", &self.settings)
            .field("acts", &self.programs.acts())
            .finish_non_exhaustive()
    }
}

/// `mutex`'s value: what a panic left is still what is known, as each change is one step.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Power {
    /// The power actions as `settings` say, run by `programs`, which refuse to act if the
    /// settings make every request a dry run, and timed by `clock`.
    pub fn new(settings: &PowerSettings, programs: Programs, clock: Arc<dyn Clock>) -> Self {
        let programs = if settings.dry_run {
            programs.without_acting()
        } else {
            programs
        };
        Self {
            settings: settings.clone(),
            programs,
            clock,
            service: Mutex::new(None),
            pending: Mutex::new(Vec::new()),
        }
    }

    /// Their settings.
    pub fn settings(&self) -> &PowerSettings {
        &self.settings
    }

    /// The commands `action` runs, in order.
    pub fn commands(&self, action: PowerAction) -> Vec<Command> {
        let delay = self.settings.delay_s.to_string();
        let shutdown = |how: &str, why: &str| {
            Command::system(
                "shutdown.exe",
                &[how, "/t", &delay, "/d", "p:0:0", "/c", why],
            )
        };
        match action {
            PowerAction::RestartService => {
                let restart = format!("Restart-Service -Name {SERVICE} -Force");
                vec![Command::system(
                    POWERSHELL,
                    &[
                        "-NoLogo",
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        &restart,
                    ],
                )]
            }
            PowerAction::Reboot => vec![shutdown("/r", "Tetera: the PC restarts")],
            PowerAction::Shutdown => vec![shutdown("/s", "Tetera: the PC shuts down")],
        }
    }

    fn lines(&self, action: PowerAction) -> Vec<String> {
        (self.commands(action).iter())
            .map(ToString::to_string)
            .collect()
    }

    /// Why `action` can't be asked for on this server, if it can't: restarting the service,
    /// unless this process is the service. What `sc.exe queryex` says for sure is kept for
    /// the server's life; what it can't say is asked again next time.
    pub fn unavailable(&self, action: PowerAction) -> Option<String> {
        if action != PowerAction::RestartService {
            return None;
        }
        let known = lock(&self.service).clone();
        let service = match known {
            Some(service) => service,
            None => {
                let query = Command::system("sc.exe", &["queryex", SERVICE]);
                let printed = match self.programs.read(&query, ASK_WITHIN) {
                    Ok(printed) => printed,
                    Err(e) => {
                        return Some(format!(
                            "whether the server runs as the service `{SERVICE}` can't be told: {e}"
                        ));
                    }
                };
                let Some(service) = as_service(&printed, std::process::id()) else {
                    let e = printed.checked(&query).err();
                    let why = e.map_or_else(|| "it names no process".to_owned(), |e| e.to_string());
                    return Some(format!(
                        "whether the server runs as the service `{SERVICE}` can't be told: {why}"
                    ));
                };
                *lock(&self.service) = Some(service.clone());
                service
            }
        };
        match service {
            AsService::Is => None,
            AsService::Not(how) => Some(format!(
                "the server runs in a console, not as the service `{SERVICE}`, which {how}: \
                 restart it where it runs"
            )),
        }
    }

    /// Each action, what it does, its commands, and whether it can be asked for; whether the
    /// server makes every request a dry run; and how long a request waits.
    pub fn actions(&self) -> Actions {
        Actions {
            dry_run: self.settings.dry_run,
            confirm_within_s: CONFIRM_WITHIN.as_secs_f64(),
            actions: (PowerAction::ALL.iter())
                .map(|&action| ActionInfo {
                    action,
                    what: action.what().into(),
                    commands: self.lines(action),
                    unavailable: self.unavailable(action),
                })
                .collect(),
        }
    }

    /// Asks for what `ask` says, a dry run if it says so or the settings do, while the jobs
    /// `hardware` are queued or running: the request, which [`Power::confirm`] must confirm
    /// within [`CONFIRM_WITHIN`]. Refused as [`ErrorKind::InvalidArgument`] if the action is
    /// unavailable, and as [`ErrorKind::Busy`], naming the jobs, while there are any, unless
    /// `ask` forces it.
    ///
    /// [`ErrorKind::InvalidArgument`]: tetera_core::ErrorKind
    /// [`ErrorKind::Busy`]: tetera_core::ErrorKind
    pub fn request(&self, ask: &Ask, hardware: &[Job]) -> Result<Request> {
        let action = ask.action;
        let dry_run = ask.dry_run || self.settings.dry_run;
        if let Some(why) = self.unavailable(action) {
            tracing::info!(action = action.name(), "power: {action} refused: {why}");
            return Err(Error::invalid_argument(format!(
                "{action} is unavailable: {why}"
            )));
        }
        guard(action, ask.force, hardware)?;
        let token = token()?;
        let now = self.clock.now();
        {
            let mut pending = lock(&self.pending);
            pending.retain(|p| waiting(p, now));
            if pending.len() >= PENDING_AT_MOST {
                pending.remove(0);
            }
            pending.push(Pending {
                token: token.clone(),
                action,
                dry_run,
                force: ask.force,
                made: now,
            });
        }
        tracing::info!(
            action = action.name(),
            dry_run,
            "power: {action} requested; confirm within {} s",
            CONFIRM_WITHIN.as_secs()
        );
        Ok(Request {
            token,
            action,
            dry_run,
            commands: self.lines(action),
            expires: self.clock.utc().saturating_add(CONFIRM_WITHIN),
        })
    }

    /// Confirms the request `token` names, while the jobs `hardware` are queued or running,
    /// and runs its commands, or for a dry run logs them: its outcome. A token is taken once:
    /// one unknown, used or expired is refused, as [`ErrorKind::NotFound`]. A job may have
    /// started since the request: refused then, as the request was, unless it was forced, and
    /// the token taken all the same, so that it must be asked for again.
    ///
    /// [`ErrorKind::NotFound`]: tetera_core::ErrorKind
    pub fn confirm(&self, token: &str, hardware: &[Job]) -> Result<Outcome> {
        let now = self.clock.now();
        let found = {
            let mut pending = lock(&self.pending);
            pending.retain(|p| waiting(p, now));
            let at = pending.iter().position(|p| p.token == token);
            at.map(|at| pending.remove(at))
        };
        let Some(request) = found else {
            tracing::info!("power: a confirmation refused, its token unknown, used or expired");
            return Err(Error::not_found(format!(
                "no request waits for the token {token:?}: it was confirmed already, it expired \
                 {} s after it was made, or there was none; request again",
                CONFIRM_WITHIN.as_secs()
            )));
        };
        let action = request.action;
        guard(action, request.force, hardware)?;
        let commands = self.commands(action);
        let mut output = Vec::new();
        for command in &commands {
            if request.dry_run {
                tracing::info!(
                    action = action.name(),
                    command = %command,
                    "power: a dry run, so nothing was run"
                );
                continue;
            }
            tracing::warn!(action = action.name(), command = %command, "power: running");
            let said = match action {
                // Started and left running: it stops this server, then starts it again.
                PowerAction::RestartService => (self.programs.start(command)).map(|pid| {
                    format!(
                        "started as process {pid}: the service `{SERVICE}` stops, then starts \
                         again"
                    )
                }),
                PowerAction::Reboot | PowerAction::Shutdown => (self.programs)
                    .act(command, ACT_WITHIN)
                    .and_then(|printed| printed.checked(command)),
            };
            match said {
                Ok(said) => output.push(said),
                Err(e) => {
                    tracing::error!(action = action.name(), command = %command, "power: failed: {e}");
                    return Err(e);
                }
            }
        }
        Ok(Outcome {
            action,
            dry_run: request.dry_run,
            commands: commands.iter().map(ToString::to_string).collect(),
            output,
        })
    }
}

/// Refuses `action` while the jobs `hardware` are queued or running, naming each, unless
/// `force`, when it warns that it goes on regardless.
fn guard(action: PowerAction, force: bool, hardware: &[Job]) -> Result<()> {
    if hardware.is_empty() {
        return Ok(());
    }
    let named = (hardware.iter())
        .map(|job| format!("{} ({}, job {})", job.spec.title, job.state.name(), job.id))
        .collect::<Vec<_>>()
        .join(", ");
    if force {
        tracing::warn!(
            action = action.name(),
            "power: {action} forced while hardware jobs are queued or running: {named}"
        );
        return Ok(());
    }
    tracing::info!(
        action = action.name(),
        "power: {action} refused while hardware jobs are queued or running: {named}"
    );
    let (jobs, them) = if hardware.len() == 1 {
        ("a hardware job is", "it")
    } else {
        ("hardware jobs are", "them")
    };
    Err(Error::busy(format!(
        "{action} is refused while {jobs} queued or running: {named}. Wait for {them} to end, \
         cancel {them}, or force the action"
    )))
}

/// Whether `p`, made when it was, still waits at `now`.
fn waiting(p: &Pending, now: MonoTime) -> bool {
    now.saturating_since(p.made) < CONFIRM_WITHIN
}

/// 128 random bits, from the operating system, in hex.
fn token() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| {
        Error::internal(format!(
            "the system gave no random numbers for a token: {e}"
        ))
    })?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The `power` Thing.
pub(crate) struct PowerThing {
    power: Arc<Power>,
    jobs: Arc<dyn JobService>,
}

impl PowerThing {
    /// The Thing for `host`, as its `[power]` settings among its services say, running
    /// `programs`.
    pub(crate) fn new(host: &Host, programs: Programs) -> Self {
        let settings = (host.services().get::<PowerSettings>())
            .map_or_else(PowerSettings::default, |settings| (*settings).clone());
        Self {
            power: Arc::new(Power::new(&settings, programs, host.clock().clone())),
            jobs: host.jobs().clone(),
        }
    }

    /// The hardware jobs queued and running now, those that hold the instrument lock, oldest
    /// first.
    fn hardware(&self) -> Result<Vec<Job>> {
        let mut jobs = self.jobs.list(&JobQuery::active())?;
        jobs.retain(|job| job.spec.lock == LockUse::Exclusive);
        jobs.reverse();
        Ok(jobs)
    }
}

impl Thing for PowerThing {
    fn definition() -> ThingDefinition<Self> {
        let actions = FunctionalProperty::<PowerThing, Actions>::blocking_getter(|t| {
            Ok(t.power.actions())
        })
        .read_only()
        .doc(
            "The power actions.\n\nEach action, `restart_service`, `reboot` and `shutdown`: \
             what it does, the commands it runs, and why it can't be asked for here, if it \
             can't, as restarting the service can't in a console. Whether the server makes \
             every request a dry run, and how long a request waits for its confirmation.",
        );
        let request = Action::new(|t: Arc<PowerThing>, ctx: ActionCtx, ask: Ask| async move {
            let thing = t.clone();
            ctx.blocking(move |_| thing.power.request(&ask, &thing.hardware()?))
                .await
                .map_err(error::action)
        })
        .global_lock(false)
        .doc(
            "Asks for a power action.\n\n`action`, `restart_service`, `reboot` or `shutdown`, a \
             dry run if `dry_run`: the request, its token, the commands it would run, and when \
             it expires. Nothing runs until `confirm` gives the token back, within 30 s. \
             Refused while a hardware job is queued or running, naming it, unless `force`; and \
             refused if the action is unavailable here.",
        );
        let confirm = Action::new(
            |t: Arc<PowerThing>, ctx: ActionCtx, confirm: Confirm| async move {
                let thing = t.clone();
                ctx.blocking(move |_| thing.power.confirm(&confirm.token, &thing.hardware()?))
                    .await
                    .map_err(error::action)
            },
        )
        .global_lock(false)
        .doc(
            "Confirms a power action.\n\nThe request `token` names, within 30 s of it, once: \
             runs its commands, or for a dry run logs them. Its outcome: the commands, and \
             what each said. Refused, the request taken, if a hardware job is queued or \
             running now, unless the request was forced.",
        );
        ThingDefinition::new("Power")
            .description(
                "Restarting the service, and rebooting or shutting down the PC: each asked for, \
                 then confirmed within 30 s, logged, and with a dry run that runs nothing.",
            )
            .property("actions", actions)
            .action("request", request)
            .action("confirm", confirm)
    }

    async fn start(self: Arc<Self>, _ctx: ThingCtx) -> anyhow::Result<()> {
        // Whether this is the service is asked now, off the async threads, so that the first
        // to ask doesn't wait for it.
        tokio::task::spawn_blocking(move || {
            let _ = self.power.unavailable(PowerAction::RestartService);
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::programs::{FakePrograms, system_folder};
    use tetera_core::{ErrorKind, ManualClock};
    use tetera_job_api::{JobId, JobSpec, JobState};

    fn at(secs: i64) -> UtcTime {
        UtcTime::from_unix_nanos(secs * 1_000_000_000)
    }

    /// The power actions as `settings` say, on a manual clock, through a fake whose `sc` says
    /// this process is the service.
    fn power(settings: PowerSettings) -> (Power, Arc<FakePrograms>, ManualClock) {
        let fake = Arc::new(FakePrograms::new());
        fake.service(Some(std::process::id()));
        let clock = ManualClock::new(at(1_000));
        let power = Power::new(
            &settings,
            Programs::new(fake.clone()),
            Arc::new(clock.clone()),
        );
        (power, fake, clock)
    }

    fn lines(power: &Power, action: PowerAction) -> Vec<String> {
        power.lines(action)
    }

    /// What acted: the commands run or started, but not `sc`'s question.
    fn acted(fake: &FakePrograms) -> Vec<String> {
        let mut acted = fake.with("shutdown.exe");
        acted.extend(fake.started());
        acted
    }

    #[test]
    fn each_action_runs_its_commands_from_the_system_folder() {
        let (power, ..) = power(PowerSettings::default());
        let system = system_folder();
        let shutdown = system.join("shutdown.exe").display().to_string();
        let powershell = system.join(POWERSHELL).display().to_string();
        assert_eq!(
            lines(&power, PowerAction::RestartService),
            [format!(
                "{powershell} -NoLogo -NoProfile -NonInteractive -Command \"Restart-Service -Name \
                 Tetera -Force\""
            )]
        );
        assert_eq!(
            lines(&power, PowerAction::Reboot),
            [format!(
                "{shutdown} /r /t 5 /d p:0:0 /c \"Tetera: the PC restarts\""
            )]
        );
        assert_eq!(
            lines(&power, PowerAction::Shutdown),
            [format!(
                "{shutdown} /s /t 5 /d p:0:0 /c \"Tetera: the PC shuts down\""
            )]
        );
        for action in PowerAction::ALL {
            for command in power.commands(action) {
                assert_eq!(command.dir, system, "{action}: run from the system folder");
                assert!(command.program.starts_with(&system), "{action}");
            }
        }
        // As the settings say.
        let (now, ..) = self::power(PowerSettings {
            delay_s: 0,
            ..PowerSettings::default()
        });
        assert_eq!(
            now.commands(PowerAction::Shutdown)[0].args[..3],
            ["/s", "/t", "0"]
        );
        // The names the API takes, and what each does, for a person.
        for action in PowerAction::ALL {
            assert_eq!(serde_json::json!(action), serde_json::json!(action.name()));
            assert_eq!(action.to_string(), action.name());
        }
        assert!(PowerAction::Shutdown.what().contains("switch it on again"));
        let whats: std::collections::BTreeSet<_> = PowerAction::ALL.map(PowerAction::what).into();
        assert_eq!(whats.len(), 3, "each its own");
        assert_eq!(SERVICE, "Tetera", "the server's service::NAME");
        assert!(format!("{power:?}").contains("delay_s: 5"));
    }

    #[test]
    fn a_request_is_confirmed_once_and_only_within_30_s() {
        // Broken on purpose: a confirmation that ignored the expiry failed this.
        let (power, fake, clock) = power(PowerSettings::default());
        let request = power.request(&Ask::new(PowerAction::Reboot), &[]).unwrap();
        assert_eq!(request.token.len(), 32);
        assert!(request.token.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(!request.dry_run);
        assert_eq!(request.commands, lines(&power, PowerAction::Reboot));
        assert_eq!(request.expires, at(1_030), "30 s on the host's clock");
        assert!(acted(&fake).is_empty(), "a request runs nothing");
        // Confirmed just within its 30 s.
        clock.advance(CONFIRM_WITHIN - Duration::from_millis(1));
        let outcome = power.confirm(&request.token, &[]).unwrap();
        assert_eq!(outcome.action, PowerAction::Reboot);
        assert!(!outcome.dry_run);
        assert_eq!(outcome.commands, request.commands);
        assert_eq!(outcome.output, [""], "shutdown.exe said nothing");
        assert_eq!(acted(&fake), request.commands, "its command, once");
        // Once.
        let again = power.confirm(&request.token, &[]).unwrap_err();
        assert_eq!(again.kind(), ErrorKind::NotFound);
        assert!(again.to_string().contains("request again"), "{again}");
        // At 30 s, too late; and a token never given.
        let late = power
            .request(&Ask::new(PowerAction::Shutdown), &[])
            .unwrap();
        clock.advance(CONFIRM_WITHIN);
        let e = power.confirm(&late.token, &[]).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound, "{e}");
        assert!(power.confirm("0123", &[]).is_err());
        assert_eq!(acted(&fake).len(), 1, "neither ran");
        // Two waiting at once, each its own, confirmed in either order; tokens all different.
        let a = power
            .request(&Ask::new(PowerAction::RestartService), &[])
            .unwrap();
        let b = power
            .request(&Ask::new(PowerAction::Shutdown), &[])
            .unwrap();
        assert_ne!(a.token, b.token);
        assert_ne!(a.token, request.token);
        assert_eq!(
            power.confirm(&b.token, &[]).unwrap().action,
            PowerAction::Shutdown
        );
        let restarted = power.confirm(&a.token, &[]).unwrap();
        assert_eq!(restarted.action, PowerAction::RestartService);
        assert!(
            restarted.output[0].starts_with("started as process "),
            "{restarted:?}"
        );
        assert_eq!(
            fake.started(),
            lines(&power, PowerAction::RestartService),
            "left running"
        );
        // An expired one is forgotten when the next comes.
        power.request(&Ask::new(PowerAction::Reboot), &[]).unwrap();
        clock.advance(CONFIRM_WITHIN);
        power.request(&Ask::new(PowerAction::Reboot), &[]).unwrap();
        assert_eq!(lock(&power.pending).len(), 1);
    }

    #[test]
    fn at_most_32_requests_wait_and_one_past_them_forgets_the_oldest() {
        let (power, ..) = power(PowerSettings::default());
        let first = power
            .request(&Ask::new(PowerAction::Reboot).dry_run(), &[])
            .unwrap();
        for _ in 0..PENDING_AT_MOST {
            power
                .request(&Ask::new(PowerAction::Reboot).dry_run(), &[])
                .unwrap();
        }
        assert_eq!(lock(&power.pending).len(), PENDING_AT_MOST);
        let e = power.confirm(&first.token, &[]).unwrap_err();
        assert_eq!(
            e.kind(),
            ErrorKind::NotFound,
            "the oldest was forgotten: {e}"
        );
    }

    #[test]
    fn a_dry_run_runs_nothing() {
        // Broken on purpose: a confirmation that ran a dry run's commands failed this. That it
        // logs what it would have run is `tests/power_logs.rs`'s, in a process of its own.
        let (power, fake, _clock) = power(PowerSettings::default());
        for action in PowerAction::ALL {
            let request = power.request(&Ask::new(action).dry_run(), &[]).unwrap();
            assert!(request.dry_run);
            let outcome = power.confirm(&request.token, &[]).unwrap();
            assert!(outcome.dry_run);
            assert_eq!(outcome.commands, lines(&power, action));
            assert!(outcome.output.is_empty());
        }
        assert!(acted(&fake).is_empty(), "a dry run ran {:?}", acted(&fake));
        // The server's switch makes every request one, whatever it asks.
        let (dry, fake, _clock) = self::power(PowerSettings {
            dry_run: true,
            ..PowerSettings::default()
        });
        for action in PowerAction::ALL {
            let request = dry.request(&Ask::new(action), &[]).unwrap();
            assert!(request.dry_run, "{action}");
            assert!(dry.confirm(&request.token, &[]).unwrap().dry_run);
        }
        assert!(acted(&fake).is_empty());
        assert!(dry.actions().dry_run && dry.settings().dry_run);
        // And its programs refuse to act, should anything ask them.
        assert!(!dry.programs.acts());
        let shutdown = &dry.commands(PowerAction::Shutdown)[0];
        let e = dry.programs.act(shutdown, ACT_WITHIN).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
        assert!(acted(&fake).is_empty());
    }

    #[test]
    fn a_commands_failure_is_the_confirmations() {
        let (power, fake, _clock) = power(PowerSettings::default());
        fake.answer(
            "shutdown.exe",
            Printed::failed(1190, "A system shutdown has already been scheduled."),
        );
        let request = power
            .request(&Ask::new(PowerAction::Shutdown), &[])
            .unwrap();
        let e = power.confirm(&request.token, &[]).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Hardware);
        assert!(
            e.to_string().contains("exit code 1190: A system shutdown"),
            "{e}"
        );
        fake.refuse(POWERSHELL, "it was removed");
        let request = power
            .request(&Ask::new(PowerAction::RestartService), &[])
            .unwrap();
        let e = power.confirm(&request.token, &[]).unwrap_err();
        assert!(e.to_string().contains("won't start: it was removed"), "{e}");
    }

    #[test]
    fn the_actions_are_listed_with_their_commands_and_whether_they_can_be_asked_for() {
        let (power, ..) = power(PowerSettings::default());
        let actions = power.actions();
        assert!(!actions.dry_run);
        assert_eq!(actions.confirm_within_s, 30.0);
        let names: Vec<_> = actions.actions.iter().map(|a| a.action).collect();
        assert_eq!(names, PowerAction::ALL);
        assert_eq!(
            actions.actions[1].commands,
            lines(&power, PowerAction::Reboot)
        );
        assert!(
            actions.actions.iter().all(|a| a.unavailable.is_none()),
            "{actions:?}"
        );
    }

    /// What `sc queryex Tetera` prints of a service running as process `pid`.
    fn queried(pid: u32) -> Printed {
        Printed::ok(format!(
            "SERVICE_NAME: Tetera\n        TYPE               : 10  WIN32_OWN_PROCESS\n        \
             STATE              : 4  RUNNING\n        WIN32_EXIT_CODE    : 0  (0x0)\n        \
             PID                : {pid}\n        FLAGS              :"
        ))
    }

    #[test]
    fn sc_says_whether_this_process_is_the_service() {
        assert_eq!(as_service(&queried(7), 7), Some(AsService::Is));
        assert_eq!(
            as_service(&queried(5548), 7),
            Some(AsService::Not("runs as process 5548".into()))
        );
        assert_eq!(
            as_service(&queried(0), 7),
            Some(AsService::Not("is stopped".into()))
        );
        let missing = Printed::failed(1060, "[SC] OpenService FAILED 1060:");
        assert_eq!(
            as_service(&missing, 7),
            Some(AsService::Not("isn't installed".into()))
        );
        assert_eq!(
            as_service(&Printed::failed(5, "Access is denied."), 7),
            None
        );
        assert_eq!(as_service(&Printed::ok("SERVICE_NAME: Tetera"), 7), None);
    }

    #[test]
    fn restarting_is_the_services_alone_and_a_console_says_why_not() {
        // Broken on purpose: an `unavailable` that let every restart by failed this.
        let (power, fake, _clock) = power(PowerSettings::default());
        fake.service(None);
        // `power` asked nothing of `sc` yet: it is asked now, and says the service isn't
        // installed.
        let why = power.unavailable(PowerAction::RestartService).unwrap();
        assert_eq!(
            why,
            "the server runs in a console, not as the service `Tetera`, which isn't installed: \
             restart it where it runs"
        );
        assert_eq!(
            power.unavailable(PowerAction::Reboot),
            None,
            "only the restart"
        );
        for ask in [
            Ask::new(PowerAction::RestartService),
            Ask::new(PowerAction::RestartService).dry_run().forced(),
        ] {
            let e = power.request(&ask, &[]).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
            assert_eq!(
                e.message(),
                format!("restart_service is unavailable: {why}")
            );
        }
        let listed = power.actions();
        assert_eq!(listed.actions[0].unavailable.as_deref(), Some(why.as_str()));
        assert!(fake.started().is_empty());
        // Said for sure, it is kept: `sc` is asked once.
        assert_eq!(fake.with("sc.exe").len(), 1);

        // The service runs as another process.
        let (power, fake, _clock) = self::power(PowerSettings::default());
        fake.service(Some(5548));
        assert!(
            power
                .unavailable(PowerAction::RestartService)
                .unwrap()
                .contains("which runs as process 5548")
        );
        // `sc` can't say: asked again next time.
        let (power, fake, _clock) = self::power(PowerSettings::default());
        fake.refuse("sc.exe", "it was removed");
        let why = power.unavailable(PowerAction::RestartService).unwrap();
        assert!(
            why.contains("can't be told") && why.contains("it was removed"),
            "{why}"
        );
        fake.service(Some(std::process::id()));
        assert_eq!(power.unavailable(PowerAction::RestartService), None);
        assert_eq!(fake.with("sc.exe").len(), 2);
        let system = system_folder().display().to_string();
        assert!(
            fake.with("sc.exe")[0].starts_with(&system),
            "run from the system folder"
        );
    }

    /// A hardware job called `title`, in `state`.
    fn hardware(title: &str, state: JobState) -> Job {
        let spec = JobSpec::new("test.scan", title, "test", LockUse::Exclusive);
        let mut job = Job::queued(JobId::new(), spec, at(1_000));
        job.state = state;
        job
    }

    #[test]
    fn a_hardware_job_refuses_an_action_naming_it_unless_it_is_forced() {
        // Broken on purpose: a guard that let every request by failed this.
        let (power, fake, _clock) = power(PowerSettings::default());
        let scan = [hardware("Scan of slide 3", JobState::Running)];
        let id = scan[0].id;
        for ask in [
            Ask::new(PowerAction::Reboot),
            Ask::new(PowerAction::Reboot).dry_run(),
        ] {
            let e = power.request(&ask, &scan).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Busy, "{e}");
            assert_eq!(
                e.message(),
                format!(
                    "reboot is refused while a hardware job is queued or running: Scan of slide 3 \
                     (running, job {id}). Wait for it to end, cancel it, or force the action"
                )
            );
        }
        // Two, each named, the one waiting too.
        let two = [
            hardware("Scan of slide 3", JobState::Running),
            hardware("Autofocus", JobState::Queued),
        ];
        let e = power
            .request(&Ask::new(PowerAction::Shutdown), &two)
            .unwrap_err();
        let said = e.message();
        assert!(said.starts_with("shutdown is refused while hardware jobs are queued or running: Scan of slide 3 (running, job "), "{said}");
        assert!(
            said.contains(", Autofocus (queued, job ")
                && said.ends_with("Wait for them to end, cancel them, or force the action"),
            "{said}"
        );
        // Forced, it is asked, and confirmed while the job still runs.
        let forced = power
            .request(&Ask::new(PowerAction::Reboot).forced(), &scan)
            .unwrap();
        assert_eq!(
            power.confirm(&forced.token, &scan).unwrap().action,
            PowerAction::Reboot
        );
        assert_eq!(acted(&fake).len(), 1);
        // Asked with none running, then a job started before the confirmation: refused, and
        // the request taken.
        let asked = power
            .request(&Ask::new(PowerAction::RestartService), &[])
            .unwrap();
        let e = power.confirm(&asked.token, &scan).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Busy, "{e}");
        assert!(
            e.message().starts_with("restart_service is refused while"),
            "{e}"
        );
        let taken = power.confirm(&asked.token, &[]).unwrap_err();
        assert_eq!(taken.kind(), ErrorKind::NotFound, "{taken}");
        assert_eq!(acted(&fake).len(), 1, "the refused ran nothing");
        // None running: asked and confirmed, as ever.
        let asked = power
            .request(&Ask::new(PowerAction::RestartService), &[])
            .unwrap();
        power.confirm(&asked.token, &[]).unwrap();
        assert_eq!(acted(&fake).len(), 2);
    }

    #[test]
    fn the_settings_default_to_acting_after_5_s_and_refuse_what_they_dont_know() {
        let settings: PowerSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, PowerSettings::default());
        assert_eq!((settings.dry_run, settings.delay_s), (false, 5));
        let dry: PowerSettings =
            serde_json::from_str(r#"{"dry_run": true, "delay_s": 0}"#).unwrap();
        assert_eq!((dry.dry_run, dry.delay_s), (true, 0));
        let e = serde_json::from_str::<PowerSettings>(r#"{"unheard": 1}"#).unwrap_err();
        assert!(e.to_string().contains("unheard"), "{e}");
    }
}
