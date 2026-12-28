//! The `status` Thing: each device's health, from its events; the host's, read from Windows
//! (P2.16, [`crate::health`]); the extensions', from this start's packages; the jobs running
//! and waiting; who holds the instrument lock and who waits for it; and the instrument's
//! health, the worst of them all: Healthy, Degraded or Fault. Its `changed` event says each
//! change. After Tetera's `status` Thing, which read the instrument each second; this one
//! follows the devices' events instead, and the jobs' and the lock's, and reads the host
//! every 30 s.
//!
//! What makes a device less than healthy, and what ends it:
//!
//! | What | Health | Until |
//! |---|---|---|
//! | The configuration names it, but it wasn't made | Degraded | the server is restarted |
//! | It disconnected | Degraded | it says it is back |
//! | A stage in alarm | Fault | it says another state, once it is homed, or unlocked where it stands if it doesn't home |
//! | It said it failed (its `Error` event) | Degraded | it shows it works again: a camera that streams, is configured or is back; a stage that moves or stops; a light that is set; a turret in place |
//!
//! A device whose events say none of these is Healthy. A device the configuration doesn't
//! name isn't listed.
//!
//! **The host** is checked as [`crate::health`] says: the data root's disk, the memory, and
//! the GPU when CUDA is the backend, each read every 30 s, the first time as the Thing
//! starts. Until then none is listed. On a server whose `TETERA_HOST_HEALTH` is `0`, as the
//! tests' servers are, none ever is, and `host_unread` says why. `changed` says a change of a
//! check's level or reasons, not of a reading alone.
//!
//! **The extensions** are Degraded by each package this start refused or failed to load,
//! naming it, its version and why; otherwise Healthy, with how many loaded. A host without
//! P2.09's `Extensions` among its services says nothing of them.

use crate::health::{self, Judged, Reader};
use crate::programs::Programs;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use teta_wot::prelude::{Event, EventSpec, FunctionalProperty, Thing, ThingCtx, ThingDefinition};
use tetera_api_core::Host;
use tetera_api_core::forward::Forwarder;
use tetera_core::{Cancel, Clock, UtcTime};
use tetera_ext_api::hal::{CameraEvent, IlluminationEvent, StageEvent, StageState, TurretEvent};
use tetera_ext_api::workflow::{Device, Devices, Role};
use tetera_job_api::{Job, JobEvent, JobId, JobQuery, JobService, JobState, LockEvent, LockStatus};

/// A health: fine, worse, or failing; ordered, so the worst is the greatest.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Fine.
    #[default]
    Healthy,
    /// Working, but not as it should: a device gone, or one that failed.
    Degraded,
    /// Failing: something needs a person, such as a stage in alarm.
    Fault,
}

impl Level {
    /// Its name, as it serialises.
    pub fn name(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Degraded => "degraded",
            Self::Fault => "fault",
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

/// A device's health.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceHealth {
    /// The role it fills.
    pub role: Role,
    /// Its kind, as the configuration names it, if it does: `sim-camera`.
    pub kind: Option<String>,
    /// How it is.
    pub level: Level,
    /// Why it is less than healthy, the worst first; none if it is healthy.
    pub reasons: Vec<String>,
    /// Since when it has been as it is, in UTC.
    pub since: UtcTime,
}

/// A job running, or waiting to run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JobSummary {
    /// Its ID.
    pub id: JobId,
    /// What it does: a workflow's ID or an action's name.
    pub kind: String,
    /// What it is, for people.
    pub title: String,
    /// Who it runs for.
    pub owner: String,
    /// Where it stands: queued or running.
    pub state: JobState,
    /// When it was submitted.
    pub submitted: UtcTime,
    /// When it started to run, if it has.
    pub started: Option<UtcTime>,
}

impl From<Job> for JobSummary {
    fn from(job: Job) -> Self {
        Self {
            id: job.id,
            kind: job.spec.kind,
            title: job.spec.title,
            owner: job.spec.owner,
            state: job.state,
            submitted: job.submitted,
            started: job.started,
        }
    }
}

/// What one of the host's checks checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HostCheck {
    /// The data root's disk: its free space.
    Disk,
    /// The memory: physical memory free, and committed memory's room below its limit.
    Memory,
    /// The GPU, when CUDA is the backend: its temperature and its memory.
    Gpu,
}

impl HostCheck {
    /// Its name, as it serialises.
    pub fn name(self) -> &'static str {
        match self {
            Self::Disk => "disk",
            Self::Memory => "memory",
            Self::Gpu => "gpu",
        }
    }
}

impl fmt::Display for HostCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

/// One of the host's checks, as it was last read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HostHealth {
    /// What it checks: `disk`, `memory` or `gpu`.
    pub check: HostCheck,
    /// How it is.
    pub level: Level,
    /// Why it is less than healthy, the worst first; none if it is healthy.
    pub reasons: Vec<String>,
    /// What it last read, in words: `C:\ProgramData\Tetera: 151.3 GiB free of 451.9 GiB`.
    pub reading: String,
    /// Since when it has been as it is, in UTC.
    pub since: UtcTime,
}

/// The extensions' health: this start's packages, as P2.09's `Extensions` loaded them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExtensionsHealth {
    /// How they are: Degraded if this start refused or failed to load any.
    pub level: Level,
    /// Each package refused or failed, by its ID, its version and why; none if it is
    /// healthy.
    pub reasons: Vec<String>,
    /// How many packages loaded.
    pub loaded: usize,
}

impl ExtensionsHealth {
    /// The extensions' health, from this start's load plan, `plan`: Degraded by each package
    /// it refused or failed to load; otherwise how many loaded.
    pub fn of(plan: &tetera_ext_host::Plan) -> Self {
        use tetera_ext_host::Outcome;
        let reasons: Vec<String> = (plan.extensions.iter())
            .filter_map(|planned| {
                let version = planned.version();
                let named = match version {
                    "" => format!("`{}`", planned.id),
                    version => format!("`{}` {version}", planned.id),
                };
                match &planned.outcome {
                    Outcome::Failed(why) => Some(format!("{named} failed to load: {why}")),
                    Outcome::Refused {
                        by: Some(guard),
                        why,
                    } => Some(format!("{named} was refused by its {guard} guard: {why}")),
                    Outcome::Refused { by: None, why } => {
                        Some(format!("{named} was refused: {why}"))
                    }
                    Outcome::Load | Outcome::Disabled | Outcome::Removed => None,
                }
            })
            .collect();
        Self {
            level: if reasons.is_empty() {
                Level::Healthy
            } else {
                Level::Degraded
            },
            reasons,
            loaded: plan.loading().count(),
        }
    }
}

/// The instrument's status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// Its health: the worst of its devices', the host's checks' and the extensions';
    /// healthy if it has none.
    pub level: Level,
    /// Each device's health, in the order a host makes them: stage, objective, illumination,
    /// camera.
    pub devices: Vec<DeviceHealth>,
    /// Each of the host's checks, once it has been read, in order: the data root's disk, the
    /// memory, and the GPU when CUDA is the backend. None until the host is first read, or
    /// if it isn't.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub host: Vec<HostHealth>,
    /// Why the host isn't read, if it isn't: on a test server, whose `TETERA_HOST_HEALTH` is
    /// `0`. Its checks are none then, and the instrument's level is its devices' and its
    /// extensions'.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_unread: Option<String>,
    /// The extensions' health, if the host has P2.09's packages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<ExtensionsHealth>,
    /// The jobs running and waiting to run, in the order they were submitted.
    pub jobs: Vec<JobSummary>,
    /// Who holds the instrument lock, and who waits for it, in the order they will be
    /// served.
    pub lock: LockStatus,
    /// When it last changed, in UTC.
    pub at: UtcTime,
}

impl Status {
    /// Whether it says the same as `other`, whenever each was read: the host's checks by
    /// their levels and reasons, as their readings change with every look.
    fn says_as(&self, other: &Status) -> bool {
        let judged = |h: &HostHealth| (h.check, h.level, h.reasons.clone());
        self.level == other.level
            && self.devices == other.devices
            && self
                .host
                .iter()
                .map(judged)
                .eq(other.host.iter().map(judged))
            && self.host_unread == other.host_unread
            && self.extensions == other.extensions
            && self.jobs == other.jobs
            && self.lock == other.lock
    }

    /// Each device's reasons, by role, then each of the host's checks', and the extensions':
    /// what a log line says.
    fn reasons(&self) -> String {
        let devices = (self.devices.iter())
            .filter(|d| d.level > Level::Healthy)
            .map(|d| format!("{}: {}", d.role, d.reasons.join("; ")));
        let host = (self.host.iter())
            .filter(|h| h.level > Level::Healthy)
            .map(|h| format!("{}: {}", h.check, h.reasons.join("; ")));
        let extensions = (self.extensions.iter())
            .filter(|e| e.level > Level::Healthy)
            .map(|e| format!("extensions: {}", e.reasons.join("; ")));
        let said: Vec<String> = devices.chain(host).chain(extensions).collect();
        said.join(", ")
    }
}

/// What is known of one device's health, from its slot and its events.
#[derive(Debug, Clone)]
pub(crate) struct Tracker {
    role: Role,
    kind: Option<String>,
    /// Why it wasn't made, if it wasn't.
    missing: Option<String>,
    /// How it went, while it is gone.
    disconnected: Option<String>,
    /// Whether it is a stage in alarm.
    alarm: bool,
    /// Whether it is a stage that doesn't home, whose capabilities give no home: `home`
    /// unlocks it out of alarm where it stands.
    unhomed: bool,
    /// How it last failed, until it shows it works again.
    failed: Option<String>,
    /// Its level when it was last settled, and since when.
    level: Level,
    since: UtcTime,
}

impl Tracker {
    /// A device in `role`, of `kind`, missing for why `missing` says if it is, as it was at
    /// `at`.
    pub(crate) fn new(
        role: Role,
        kind: Option<String>,
        missing: Option<String>,
        at: UtcTime,
    ) -> Self {
        let mut tracker = Self {
            role,
            kind,
            missing,
            disconnected: None,
            alarm: false,
            unhomed: false,
            failed: None,
            level: Level::Healthy,
            since: at,
        };
        tracker.level = tracker.judged().0;
        tracker
    }

    /// The same, for a stage that doesn't home: in alarm, it says to unlock it, not to home
    /// it.
    pub(crate) fn without_home(mut self) -> Self {
        self.unhomed = true;
        self
    }

    /// What its camera said.
    pub(crate) fn camera(&mut self, event: &CameraEvent) {
        match event {
            CameraEvent::Disconnected { message, .. } => {
                self.disconnected = Some(message.clone());
            }
            CameraEvent::Reconnected { .. } => {
                self.disconnected = None;
                self.failed = None;
            }
            CameraEvent::Error { kind, message } => {
                self.failed = Some(format!("{}: {message}", kind.name()));
            }
            CameraEvent::Started | CameraEvent::Configured { .. } | CameraEvent::Settled { .. } => {
                self.failed = None;
            }
            CameraEvent::Dropped { .. } | CameraEvent::Stopped | CameraEvent::FeatureSet { .. } => {
            }
            // An event a later 1.x adds says nothing here of whether the camera works.
            _ => {}
        }
    }

    /// What its stage said.
    pub(crate) fn stage(&mut self, event: &StageEvent) {
        match event {
            StageEvent::State { state, .. } => {
                self.alarm = *state == StageState::Alarm;
                if !self.alarm {
                    self.failed = None;
                }
            }
            StageEvent::Disconnected { message, .. } => {
                self.disconnected = Some(message.clone());
            }
            StageEvent::Reconnected { .. } => self.disconnected = None,
            StageEvent::Error { kind, message } => {
                self.failed = Some(format!("{}: {message}", kind.name()));
            }
            StageEvent::Backlash { .. } => {}
            // An event a later 1.x adds says nothing here of whether the stage works.
            _ => {}
        }
    }

    /// What its light said.
    pub(crate) fn illumination(&mut self, event: &IlluminationEvent) {
        match event {
            IlluminationEvent::Changed { .. } => self.failed = None,
            IlluminationEvent::Error { kind, message } => {
                self.failed = Some(format!("{}: {message}", kind.name()));
            }
            IlluminationEvent::Flash { .. } => {}
            // An event a later 1.x adds says nothing here of whether the light works.
            _ => {}
        }
    }

    /// What its turret said.
    pub(crate) fn objective(&mut self, event: &TurretEvent) {
        match event {
            TurretEvent::InPlace { .. } => self.failed = None,
            TurretEvent::Error { kind, message } => {
                self.failed = Some(format!("{}: {message}", kind.name()));
            }
            TurretEvent::Turning { .. } => {}
            // An event a later 1.x adds says nothing here of whether the turret works.
            _ => {}
        }
    }

    /// Its level, and why, the worst first.
    fn judged(&self) -> (Level, Vec<String>) {
        let mut said: Vec<(Level, String)> = Vec::new();
        if let Some(why) = &self.missing {
            said.push((Level::Degraded, format!("it wasn't made: {why}")));
        }
        if self.alarm {
            let why = if self.unhomed {
                "in alarm: unlock it to clear it"
            } else {
                "in alarm: home it to clear it"
            };
            said.push((Level::Fault, why.to_owned()));
        }
        if let Some(how) = &self.disconnected {
            said.push((Level::Degraded, format!("disconnected: {how}")));
        }
        if let Some(how) = &self.failed {
            said.push((Level::Degraded, format!("it failed: {how}")));
        }
        said.sort_by_key(|(level, _)| std::cmp::Reverse(*level));
        let level = said.first().map_or(Level::Healthy, |(level, _)| *level);
        (level, said.into_iter().map(|(_, why)| why).collect())
    }

    /// Takes its level as it is now, at `at`: since then, if it changed.
    pub(crate) fn settle(&mut self, at: UtcTime) {
        let (level, _) = self.judged();
        if level != self.level {
            self.level = level;
            self.since = at;
        }
    }

    /// Its health, as it was last settled.
    pub(crate) fn health(&self) -> DeviceHealth {
        DeviceHealth {
            role: self.role,
            kind: self.kind.clone(),
            level: self.level,
            reasons: self.judged().1,
            since: self.since,
        }
    }
}

/// What is known of one of the host's checks: its last judgement, and since when its level
/// has been as it is.
#[derive(Debug, Clone)]
struct HostTracker {
    check: HostCheck,
    judged: Judged,
    since: UtcTime,
}

impl HostTracker {
    /// Takes `judged`, read at `at`: since then, if its level changed.
    fn take(&mut self, judged: Judged, at: UtcTime) {
        if judged.level != self.judged.level {
            self.since = at;
        }
        self.judged = judged;
    }

    fn health(&self) -> HostHealth {
        HostHealth {
            check: self.check,
            level: self.judged.level,
            reasons: self.judged.reasons.clone(),
            reading: self.judged.reading.clone(),
            since: self.since,
        }
    }
}

/// Why the host isn't read, when it isn't.
const UNREAD: &str = "`TETERA_HOST_HEALTH` is `0`, as on the servers the tests start: the data \
                      root's disk, the memory and the GPU aren't checked";

/// What the Thing was told, by whom.
enum Told {
    Camera(CameraEvent),
    Stage(StageEvent),
    Illumination(IlluminationEvent),
    Objective(TurretEvent),
    Jobs(JobEvent),
    Lock,
    /// The host, as each check read it.
    Host(Vec<(HostCheck, Judged)>),
}

impl Told {
    /// The role of the device that told it, if a device did.
    fn role(&self) -> Option<Role> {
        match self {
            Told::Camera(_) => Some(Role::Camera),
            Told::Stage(_) => Some(Role::Stage),
            Told::Illumination(_) => Some(Role::Illumination),
            Told::Objective(_) => Some(Role::Objective),
            Told::Jobs(_) | Told::Lock | Told::Host(_) => None,
        }
    }
}

/// What the Thing knows, and last said.
struct Known {
    /// Each device's, in role order.
    trackers: Vec<Tracker>,
    /// Each of the host's checks, once read, in the order they were first read.
    host: Vec<HostTracker>,
    /// The status it last said, if it has said one.
    said: Option<Status>,
}

/// The `status` Thing.
pub(crate) struct StatusThing {
    /// The devices it follows.
    devices: Devices,
    /// The jobs.
    jobs: Arc<dyn JobService>,
    /// The clock that times each change, and the host's readings.
    clock: Arc<dyn Clock>,
    /// What reads the host, unless it isn't read.
    reader: Option<Reader>,
    /// Ends the host's readings.
    reading: Cancel,
    /// The extensions' health, if the host has the packages: this start's, so it stays.
    extensions: Option<ExtensionsHealth>,
    /// What it knows.
    known: Mutex<Known>,
    /// Each change.
    changed: Event<Status>,
    /// Follow the devices, in role order, then the jobs, then the lock.
    followers: Vec<Forwarder>,
}

impl StatusThing {
    /// The Thing for `host`: each device the configuration names, made or not; the host,
    /// read through `programs` if `reads_the_host`; and the packages among its services.
    pub(crate) fn new(host: &Host, programs: Programs, reads_the_host: bool) -> Self {
        let clock = host.clock().clone();
        let at = clock.utc();
        let devices = host.devices().clone();
        let trackers = Role::ORDER
            .iter()
            .filter_map(|&role| {
                let slot = host.slot(role);
                let made = devices.get(role).is_some();
                if !made && slot.is_none() {
                    return None;
                }
                let kind = slot.map(|s| s.kind.clone());
                let missing = match slot.and_then(|s| s.missing.clone()) {
                    Some(why) => Some(why),
                    None if !made => Some("no device fills it".to_owned()),
                    None => None,
                };
                let tracker = Tracker::new(role, kind, missing, at);
                // Read once, as the stage's Thing reads its capabilities: a stage keeps them
                // while it is open.
                let unhomed = matches!(
                    devices.get(role),
                    Some(Device::Stage(stage)) if stage.capabilities().home.is_none()
                );
                Some(if unhomed {
                    tracker.without_home()
                } else {
                    tracker
                })
            })
            .collect();
        let cuda = host.backend().name == "cuda";
        let root = host.data_root().to_path_buf();
        let reader = reads_the_host.then(|| Reader::new(programs, root, cuda));
        let packages = host.services().get::<tetera_ext_host::Extensions>();
        Self {
            devices,
            jobs: host.jobs().clone(),
            clock,
            reader,
            reading: Cancel::new(),
            extensions: packages.map(|packages| ExtensionsHealth::of(packages.plan())),
            known: Mutex::new(Known {
                trackers,
                host: Vec::new(),
                said: None,
            }),
            changed: Event::new(),
            followers: (0..Role::ORDER.len() + 2)
                .map(|_| Forwarder::new())
                .collect(),
        }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        // What a change that panicked left is still what is known: each is one assignment.
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The status, as `known` has it, the jobs and the lock as they are now.
    fn compose(&self, known: &Known) -> Status {
        let devices: Vec<DeviceHealth> = known.trackers.iter().map(Tracker::health).collect();
        let host: Vec<HostHealth> = known.host.iter().map(HostTracker::health).collect();
        let level = (devices.iter().map(|d| d.level))
            .chain(host.iter().map(|h| h.level))
            .chain(self.extensions.iter().map(|e| e.level))
            .max()
            .unwrap_or_default();
        let jobs = match self.jobs.list(&JobQuery::active()) {
            Ok(jobs) => jobs.into_iter().map(JobSummary::from).collect(),
            Err(e) => {
                tracing::warn!("the status can't list the jobs running: {e}");
                Vec::new()
            }
        };
        Status {
            level,
            devices,
            host,
            host_unread: self.reader.is_none().then(|| UNREAD.to_owned()),
            extensions: self.extensions.clone(),
            jobs,
            lock: self.jobs.lock().status(),
            at: known
                .said
                .as_ref()
                .map_or_else(|| self.clock.utc(), |s| s.at),
        }
    }

    /// The status now.
    fn status(&self) -> Status {
        self.compose(&self.known())
    }

    /// Takes in what it was told, and says the status if it changed.
    fn told(&self, told: Told) {
        if let Told::Jobs(JobEvent::Progress { .. } | JobEvent::Output { .. }) = told {
            return;
        }
        let mut known = self.known();
        if let Some(role) = told.role()
            && let Some(tracker) = known.trackers.iter_mut().find(|t| t.role == role)
        {
            match &told {
                Told::Camera(e) => tracker.camera(e),
                Told::Stage(e) => tracker.stage(e),
                Told::Illumination(e) => tracker.illumination(e),
                Told::Objective(e) => tracker.objective(e),
                Told::Jobs(_) | Told::Lock | Told::Host(_) => {}
            }
        }
        if let Told::Host(read) = told {
            let at = self.clock.utc();
            for (check, judged) in read {
                match known.host.iter_mut().find(|h| h.check == check) {
                    Some(tracker) => tracker.take(judged, at),
                    None => known.host.push(HostTracker {
                        check,
                        judged,
                        since: at,
                    }),
                }
            }
        }
        self.update(&mut known);
    }

    /// Settles each device's health, and says the status if it changed.
    fn update(&self, known: &mut Known) {
        let at = self.clock.utc();
        for tracker in &mut known.trackers {
            tracker.settle(at);
        }
        let mut now = self.compose(known);
        if known.said.as_ref().is_some_and(|said| said.says_as(&now)) {
            return;
        }
        now.at = at;
        let was = known
            .said
            .as_ref()
            .map_or(Level::Healthy, |said| said.level);
        if now.level > was {
            tracing::warn!("the instrument is {}: {}", now.level, now.reasons());
        } else if now.level < was {
            tracing::info!("the instrument is {} again", now.level);
        }
        known.said = Some(now.clone());
        self.changed.emit(now);
    }

    /// What starting needs: each device, the jobs and the lock followed, and the stage's
    /// state read, as it may be in alarm already.
    fn begin(self: &Arc<Self>) {
        let mut followers = self.followers.iter();
        for &role in Role::ORDER {
            let follower = followers.next();
            let (Some(follower), Some(device)) = (follower, self.devices.get(role)) else {
                continue;
            };
            let thing: Weak<StatusThing> = Arc::downgrade(self);
            let started = match device {
                Device::Camera(camera) => follow(
                    follower,
                    "status camera",
                    camera.subscribe(),
                    thing,
                    Told::Camera,
                ),
                Device::Stage(stage) => {
                    // Followed before it is read, so that no change between is missed: one
                    // told after the reading only says again what the reading said.
                    let events = stage.subscribe();
                    if let Ok(reading) = stage.reading() {
                        let state = StageEvent::State {
                            state: reading.state,
                            position: reading.position,
                        };
                        self.told(Told::Stage(state));
                    }
                    follow(follower, "status stage", events, thing, Told::Stage)
                }
                Device::Illumination(light) => follow(
                    follower,
                    "status light",
                    light.subscribe(),
                    thing,
                    Told::Illumination,
                ),
                Device::Objective(turret) => follow(
                    follower,
                    "status objective",
                    turret.subscribe(),
                    thing,
                    Told::Objective,
                ),
                // A kind of device a later 1.x adds, whose events this doesn't read.
                _ => Err(tetera_core::Error::invalid_argument(
                    "the status reads no events of a device of this kind",
                )),
            };
            if let Err(e) = started {
                tracing::error!("the status won't follow the {role}: {e}");
            }
        }
        let thing: Weak<StatusThing> = Arc::downgrade(self);
        if let Some(follower) = followers.next()
            && let Err(e) = follow(
                follower,
                "status jobs",
                self.jobs.subscribe(),
                thing,
                Told::Jobs,
            )
        {
            tracing::error!("the status won't follow the jobs: {e}");
        }
        let thing: Weak<StatusThing> = Arc::downgrade(self);
        if let Some(follower) = followers.next()
            && let Err(e) = follow(
                follower,
                "status lock",
                self.jobs.lock().subscribe(),
                thing,
                |_: LockEvent| Told::Lock,
            )
        {
            tracing::error!("the status won't follow the lock: {e}");
        }
        self.update(&mut self.known());
        if self.reader.is_none() {
            tracing::info!("the status doesn't read the host: {UNREAD}");
        }
        if let Some(reader) = self.reader.clone() {
            let thing: Weak<StatusThing> = Arc::downgrade(self);
            let (clock, cancel) = (self.clock.clone(), self.reading.clone());
            let tell = move |read| match thing.upgrade() {
                Some(status) => {
                    status.told(Told::Host(read));
                    true
                }
                None => false,
            };
            let started = std::thread::Builder::new()
                .name("status host".into())
                .spawn(move || read_the_host(&reader, &*clock, &cancel, tell));
            if let Err(e) = started {
                tracing::error!("the status won't read the host: {e}");
            }
        }
    }
}

/// Reads the host through `reader`, and gives `tell` each reading, while it takes them: now,
/// then [`health::EVERY`] after each time it woke, on `clock`, until `cancel` is cancelled.
/// A reading due before the last was told is taken at once: a test that moves its clock as
/// a reading is taken is read again, whichever thread runs first. After the PC sleeps, the
/// system's clock wakes the reader once, at the time it woke, and the next is 30 s on.
fn read_the_host(
    reader: &Reader,
    clock: &dyn Clock,
    cancel: &Cancel,
    mut tell: impl FnMut(Vec<(HostCheck, Judged)>) -> bool,
) {
    let mut woke = clock.now();
    loop {
        if !tell(reader.read()) {
            return;
        }
        match clock.wait_until(woke.saturating_add(health::EVERY), cancel) {
            Ok(at) => woke = at,
            Err(_) => return,
        }
    }
}

/// Starts `follower`, a thread named `name`, giving the Thing `thing` what `told` tells, as
/// `wrap` wraps it, while the Thing is there.
fn follow<T: Send + 'static>(
    follower: &Forwarder,
    name: &str,
    told: std::sync::mpsc::Receiver<T>,
    thing: Weak<StatusThing>,
    wrap: fn(T) -> Told,
) -> tetera_core::Result<()> {
    follower.start(name, told, move |e| {
        thing.upgrade().map(|thing| thing.told(wrap(e))).is_some()
    })
}

impl Thing for StatusThing {
    fn definition() -> ThingDefinition<Self> {
        let status = FunctionalProperty::<StatusThing, Status>::blocking_getter(|t| Ok(t.status()))
            .read_only()
            .doc(
                "The instrument's status.\n\nIts health, Healthy, Degraded or Fault, the worst of \
             its devices', the host's and the extensions'; each device's, with why; the host's \
             checks, the data root's disk, the memory and the GPU, each with what it read and \
             why; the extensions', with each package this start refused or failed to load; \
             the jobs running and waiting to run; who holds the instrument lock, and who waits \
             for it; and when it last changed. `changed` says each change.",
            );
        let level = FunctionalProperty::<StatusThing, Level>::blocking_getter(|t| {
            Ok(t.status().level)
        })
        .read_only()
        .doc(
            "The instrument's health.\n\n`healthy`, `degraded` or `fault`: the worst of its \
             devices', the host's and the extensions'.",
        );
        let changed = EventSpec::new(|t: &StatusThing| &t.changed).doc(
            "The status changed.\n\nThe status as it is now: a device's health, a level or a \
             reason of the host's, the jobs running or waiting, or who holds the lock or waits \
             for it. Not a job's progress, which its invocation's log says, nor a reading of \
             the host's alone, which the status says whenever it is read.",
        );
        ThingDefinition::new("Status")
            .description(
                "The instrument's health, from its devices' events, the host's readings and the \
                 extensions loaded: Healthy, Degraded or Fault, with why; the jobs running; and \
                 who holds the instrument lock.",
            )
            .property("status", status)
            .property("level", level)
            .event("changed", changed)
    }

    async fn start(self: Arc<Self>, _ctx: ThingCtx) -> anyhow::Result<()> {
        tokio::task::spawn_blocking(move || self.begin()).await?;
        Ok(())
    }

    async fn stop(self: Arc<Self>, _ctx: ThingCtx) {
        // The host's reader ends at its next look, and isn't waited for: a reading may take
        // seconds, and it holds the Thing only while it tells it.
        self.reading.cancel();
        for follower in &self.followers {
            follower.stop().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::StagePos;
    use tetera_core::{ErrorKind, Timestamp};

    fn at(secs: i64) -> UtcTime {
        UtcTime::from_unix_nanos(secs * 1_000_000_000)
    }

    fn camera() -> Tracker {
        Tracker::new(Role::Camera, Some("sim-camera".into()), None, at(0))
    }

    fn judged(tracker: &mut Tracker, secs: i64) -> (Level, Vec<String>, UtcTime) {
        tracker.settle(at(secs));
        let health = tracker.health();
        (health.level, health.reasons, health.since)
    }

    #[test]
    fn a_status_whose_host_isnt_read_says_why_and_has_no_checks() {
        use crate::programs::{FakePrograms, Programs};
        use tetera_ext_api::Registrar;
        use tetera_ext_api::workflow::Instrument;
        use tetera_ext_api::workflow::fake::FakeInstrument;
        use tetera_job_api::FakeJobService;
        let fakes = FakeInstrument::new();
        let clock: Arc<dyn Clock> = Arc::new(fakes.clock.clone());
        let registrar = Registrar::new();
        let workflows = Arc::new(registrar.workflows().clone());
        let instrument = Instrument::new(
            fakes.store.clone(),
            fakes.settings.clone(),
            workflows,
            fakes.log.clone(),
        );
        let jobs = Arc::new(FakeJobService::new(clock.clone()));
        let host = Host::builder(Arc::new(registrar), instrument, jobs, clock).build();
        let programs = Programs::new(Arc::new(FakePrograms::healthy()));
        let unread = StatusThing::new(&host, programs.clone(), false).status();
        assert!(unread.host.is_empty(), "{unread:?}");
        assert_eq!(unread.host_unread.as_deref(), Some(UNREAD));
        assert!(
            UNREAD.starts_with("`TETERA_HOST_HEALTH` is `0`"),
            "it says why"
        );
        assert_eq!(unread.level, Level::Healthy, "an unread host is no fault");
        let read = StatusThing::new(&host, programs, true).status();
        assert_eq!(
            read.host_unread, None,
            "a host read says none, until its first reading too"
        );
    }

    #[test]
    fn the_host_is_read_at_once_then_30_s_after_each_time_the_reader_woke() {
        // Broken on purpose: a reader that waited 30 s from the end of each reading missed
        // the clock moved as it read, and failed this.
        use crate::programs::{FakePrograms, Programs};
        use std::sync::mpsc;
        use std::time::Duration;
        use tetera_core::ManualClock;
        let clock = ManualClock::new(at(1_000));
        let start = clock.now();
        let fake = Arc::new(FakePrograms::healthy());
        let root = std::path::PathBuf::from(r"C:\ProgramData\Tetera");
        let reader = Reader::new(Programs::new(fake), root, false);
        // Each reading is said, with when it was taken, and held until the test lets it go.
        let (said, readings) = mpsc::channel::<Duration>();
        let (go, gone) = mpsc::channel::<()>();
        let cancel = Cancel::new();
        let reading = std::thread::spawn({
            let (clock, cancel) = (clock.clone(), cancel.clone());
            move || {
                let tell = |read: Vec<(HostCheck, Judged)>| {
                    assert_eq!(read.len(), 2, "the disk and the memory: {read:?}");
                    said.send(clock.now().saturating_since(start)).unwrap();
                    gone.recv().is_ok()
                };
                read_the_host(&reader, &clock, &cancel, tell);
            }
        });
        let net = Duration::from_secs(10);
        let next = || readings.recv_timeout(net).expect("a reading");
        let (s, ms) = (Duration::from_secs, Duration::from_millis);
        // Lets the reading go, and waits until the reader waits for the next.
        let let_go = || {
            go.send(()).unwrap();
            assert!(clock.wait_for_waiters(1, net), "the reader waits");
        };
        assert_eq!(next(), s(0), "read at once");
        let_go();
        clock.advance(s(30) - ms(1));
        assert!(readings.try_recv().is_err(), "not before 30 s");
        clock.advance(ms(1));
        assert_eq!(next(), s(30), "then 30 s on");
        // The clock moves as the reading is taken: the next was due 30 s after the reader
        // woke, so it is taken at once.
        clock.advance(s(30));
        go.send(()).unwrap();
        assert_eq!(next(), s(60), "at once");
        let_go();
        clock.advance(s(30) - ms(1));
        assert!(readings.try_recv().is_err());
        clock.advance(ms(1));
        assert_eq!(next(), s(90));
        cancel.cancel();
        drop(go);
        reading.join().unwrap();
    }

    #[test]
    fn a_camera_that_disconnects_is_degraded_until_it_is_back() {
        let mut camera = camera();
        assert_eq!(judged(&mut camera, 1), (Level::Healthy, vec![], at(0)));
        camera.camera(&CameraEvent::Disconnected {
            at: Timestamp::default(),
            message: "the cable came out".into(),
        });
        assert_eq!(
            judged(&mut camera, 2),
            (
                Level::Degraded,
                vec!["disconnected: the cable came out".into()],
                at(2)
            )
        );
        camera.camera(&CameraEvent::Dropped {
            count: 3,
            reason: tetera_ext_api::hal::DropReason::Missed,
        });
        assert_eq!(judged(&mut camera, 3).2, at(2), "since when it went");
        camera.camera(&CameraEvent::Reconnected {
            at: Timestamp::default(),
        });
        assert_eq!(judged(&mut camera, 4), (Level::Healthy, vec![], at(4)));
    }

    #[test]
    fn a_device_that_failed_is_degraded_until_it_shows_it_works() {
        let failed = |message: &str| (ErrorKind::Hardware, message.to_owned());
        let mut camera = camera();
        let (kind, message) = failed("the camera's stream failed");
        camera.camera(&CameraEvent::Error { kind, message });
        assert_eq!(
            judged(&mut camera, 1).1,
            ["it failed: hardware: the camera's stream failed"]
        );
        camera.camera(&CameraEvent::Stopped);
        assert_eq!(judged(&mut camera, 2).0, Level::Degraded);
        camera.camera(&CameraEvent::Started);
        assert_eq!(judged(&mut camera, 3).0, Level::Healthy);

        let mut light = Tracker::new(Role::Illumination, None, None, at(0));
        let (kind, message) = failed("the LED is open");
        light.illumination(&IlluminationEvent::Error { kind, message });
        assert_eq!(judged(&mut light, 1).0, Level::Degraded);
        light.illumination(&IlluminationEvent::Changed {
            channel: "transmitted".into(),
            state: tetera_ext_api::hal::LightState::OFF,
        });
        assert_eq!(judged(&mut light, 2).0, Level::Healthy);

        let mut turret = Tracker::new(Role::Objective, None, None, at(0));
        let (kind, message) = failed("it jammed");
        turret.objective(&TurretEvent::Error { kind, message });
        turret.objective(&TurretEvent::Turning { to: "10x".into() });
        assert_eq!(judged(&mut turret, 1).0, Level::Degraded);
    }

    #[test]
    fn a_stage_in_alarm_is_a_fault_until_it_says_another_state() {
        let mut stage = Tracker::new(Role::Stage, None, None, at(0));
        let state = |state| StageEvent::State {
            state,
            position: StagePos::default(),
        };
        stage.stage(&StageEvent::Error {
            kind: ErrorKind::Hardware,
            message: "the stage hit a limit".into(),
        });
        stage.stage(&state(StageState::Alarm));
        assert_eq!(
            judged(&mut stage, 1),
            (
                Level::Fault,
                vec![
                    "in alarm: home it to clear it".into(),
                    "it failed: hardware: the stage hit a limit".into()
                ],
                at(1)
            ),
            "the worst first"
        );
        stage.stage(&StageEvent::Disconnected {
            at: Timestamp::default(),
            message: "it stopped answering".into(),
        });
        stage.stage(&StageEvent::Reconnected {
            at: Timestamp::default(),
        });
        assert_eq!(judged(&mut stage, 2).0, Level::Fault, "back, but in alarm");
        stage.stage(&state(StageState::Homing));
        assert_eq!(judged(&mut stage, 3), (Level::Healthy, vec![], at(3)));
    }

    #[test]
    fn a_stage_that_doesnt_home_in_alarm_says_to_unlock_it_until_it_says_another_state() {
        let mut stage = Tracker::new(Role::Stage, None, None, at(0)).without_home();
        let state = |state| StageEvent::State {
            state,
            position: StagePos::default(),
        };
        stage.stage(&state(StageState::Alarm));
        assert_eq!(
            judged(&mut stage, 1),
            (
                Level::Fault,
                vec!["in alarm: unlock it to clear it".into()],
                at(1)
            )
        );
        stage.stage(&StageEvent::Reconnected {
            at: Timestamp::default(),
        });
        assert_eq!(judged(&mut stage, 2).0, Level::Fault, "still in alarm");
        // Unlocked where it stands: idle at once, with no homing between.
        stage.stage(&state(StageState::Idle));
        assert_eq!(judged(&mut stage, 3), (Level::Healthy, vec![], at(3)));
    }

    #[test]
    fn a_device_that_wasnt_made_is_degraded_whatever_it_is_told() {
        let mut missing = Tracker::new(
            Role::Camera,
            Some("basler".into()),
            Some("no camera answered".into()),
            at(0),
        );
        missing.camera(&CameraEvent::Reconnected {
            at: Timestamp::default(),
        });
        assert_eq!(
            judged(&mut missing, 1),
            (
                Level::Degraded,
                vec!["it wasn't made: no camera answered".into()],
                at(0)
            )
        );
    }

    #[test]
    fn levels_order_from_healthy_to_fault_and_say_their_names() {
        assert!(Level::Healthy < Level::Degraded && Level::Degraded < Level::Fault);
        for level in [Level::Healthy, Level::Degraded, Level::Fault] {
            assert_eq!(
                serde_json::to_string(&level).unwrap(),
                format!("\"{level}\"")
            );
        }
    }
}
