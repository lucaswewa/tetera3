//! The `status` Thing: each device's health, from its events; the jobs running and waiting;
//! who holds the instrument lock and who waits for it; and the instrument's health, the worst
//! of its devices': Healthy, Degraded or Fault. Its `changed` event says each change. After
//! Tetera's `status` Thing, which read the instrument each second; this one follows the
//! devices' events instead, and the jobs' and the lock's.
//!
//! What makes a device less than healthy, and what ends it:
//!
//! | What | Health | Until |
//! |---|---|---|
//! | The configuration names it, but it wasn't made | Degraded | the server is restarted |
//! | It disconnected | Degraded | it says it is back |
//! | A stage in alarm | Fault | it says another state, once it is homed |
//! | It said it failed (its `Error` event) | Degraded | it shows it works again: a camera that streams, is configured or is back; a stage that moves or stops; a light that is set; a turret in place |
//!
//! A device whose events say none of these is Healthy. A device the configuration doesn't
//! name isn't listed.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use teta_wot::prelude::{Event, EventSpec, FunctionalProperty, Thing, ThingCtx, ThingDefinition};
use tetera_api_core::Host;
use tetera_api_core::forward::Forwarder;
use tetera_core::{Clock, UtcTime};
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

/// The instrument's status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// Its health: its worst device's, and healthy if it has none.
    pub level: Level,
    /// Each device's health, in the order a host makes them: stage, objective, illumination,
    /// camera.
    pub devices: Vec<DeviceHealth>,
    /// The jobs running and waiting to run, in the order they were submitted.
    pub jobs: Vec<JobSummary>,
    /// Who holds the instrument lock, and who waits for it, in the order they will be
    /// served.
    pub lock: LockStatus,
    /// When it last changed, in UTC.
    pub at: UtcTime,
}

impl Status {
    /// Whether it says the same as `other`, whenever each was read.
    fn says_as(&self, other: &Status) -> bool {
        self.level == other.level
            && self.devices == other.devices
            && self.jobs == other.jobs
            && self.lock == other.lock
    }

    /// Each device's reasons, by role: what a log line says.
    fn reasons(&self) -> String {
        let said: Vec<String> = (self.devices.iter())
            .filter(|d| d.level > Level::Healthy)
            .map(|d| format!("{}: {}", d.role, d.reasons.join("; ")))
            .collect();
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
            failed: None,
            level: Level::Healthy,
            since: at,
        };
        tracker.level = tracker.judged().0;
        tracker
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
        }
    }

    /// Its level, and why, the worst first.
    fn judged(&self) -> (Level, Vec<String>) {
        let mut said: Vec<(Level, String)> = Vec::new();
        if let Some(why) = &self.missing {
            said.push((Level::Degraded, format!("it wasn't made: {why}")));
        }
        if self.alarm {
            said.push((Level::Fault, "in alarm: home it to clear it".to_owned()));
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

/// What the Thing was told, by whom.
enum Told {
    Camera(CameraEvent),
    Stage(StageEvent),
    Illumination(IlluminationEvent),
    Objective(TurretEvent),
    Jobs(JobEvent),
    Lock,
}

impl Told {
    /// The role of the device that told it, if a device did.
    fn role(&self) -> Option<Role> {
        match self {
            Told::Camera(_) => Some(Role::Camera),
            Told::Stage(_) => Some(Role::Stage),
            Told::Illumination(_) => Some(Role::Illumination),
            Told::Objective(_) => Some(Role::Objective),
            Told::Jobs(_) | Told::Lock => None,
        }
    }
}

/// What the Thing knows, and last said.
struct Known {
    /// Each device's, in role order.
    trackers: Vec<Tracker>,
    /// The status it last said, if it has said one.
    said: Option<Status>,
}

/// The `status` Thing.
pub(crate) struct StatusThing {
    /// The devices it follows.
    devices: Devices,
    /// The jobs.
    jobs: Arc<dyn JobService>,
    /// The clock that times each change.
    clock: Arc<dyn Clock>,
    /// What it knows.
    known: Mutex<Known>,
    /// Each change.
    changed: Event<Status>,
    /// Follow the devices, in role order, then the jobs, then the lock.
    followers: Vec<Forwarder>,
}

impl StatusThing {
    /// The Thing for `host`: each device the configuration names, made or not.
    pub(crate) fn new(host: &Host) -> Self {
        let clock = host.clock().clone();
        let at = clock.utc();
        let devices = host.devices().clone();
        let trackers = Role::ORDER
            .into_iter()
            .filter_map(|role| {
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
                Some(Tracker::new(role, kind, missing, at))
            })
            .collect();
        Self {
            devices,
            jobs: host.jobs().clone(),
            clock,
            known: Mutex::new(Known {
                trackers,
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
        let level = devices.iter().map(|d| d.level).max().unwrap_or_default();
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
                Told::Jobs(_) | Told::Lock => {}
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
        for role in Role::ORDER {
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
             its devices'; each device's, with why; the jobs running and waiting to run; who \
             holds the instrument lock, and who waits for it; and when it last changed. \
             `changed` says each change.",
            );
        let level = FunctionalProperty::<StatusThing, Level>::blocking_getter(|t| {
            Ok(t.status().level)
        })
        .read_only()
        .doc(
            "The instrument's health.\n\n`healthy`, `degraded` or `fault`: the worst of its \
             devices'.",
        );
        let changed = EventSpec::new(|t: &StatusThing| &t.changed).doc(
            "The status changed.\n\nThe status as it is now: a device's health, the jobs \
             running or waiting, or who holds the lock or waits for it. Not a job's progress, \
             which its invocation's log says.",
        );
        ThingDefinition::new("Status")
            .description(
                "The instrument's health, from its devices' events: Healthy, Degraded or Fault, \
                 with why; the jobs running; and who holds the instrument lock.",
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
