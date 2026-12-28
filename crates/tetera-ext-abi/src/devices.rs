//! A library's devices in the host's registry (ADR-0037, P2.25): each provider a proxy, a
//! [`DeviceProvider`] beside the server's own, its descriptor the library's; and each device
//! it makes a proxy of the HAL's trait for its role, whose calls go to the library.
//!
//! - **The provider's settings** are read and written by its descriptor's schema, as a
//!   library's workflow's are; their migrations and their own check are the library's, as
//!   the settings of the owner `device.<kind>`. `create` checks them across, then makes the
//!   device across, lending it the host's clock and the device's context, a [`Side`].
//! - **A device's calls** are one `call` of JSON each, from any of the host's threads at
//!   once, each numbered. Its capabilities are asked as it is made, and a camera's again
//!   each time they are wanted, as setting a vendor feature can change them (ADR-0038).
//! - **A snap, and a device's wait,** run on a thread of their own, waited for for their
//!   timeout and [`GRACE`], on the system's clock. Their caller's cancel aborts them in the
//!   library. One that outlasts its timeout by the grace is abandoned: its caller is
//!   answered `Timeout`, or `Cancelled`, and the device is failed.
//! - **A failed device's calls** are refused, saying why, but those the HAL can't fail,
//!   which answer the last value each gave.
//! - **A device dropped** stops its stream, ends its waits, and is closed in the library.

use crate::abi::{Status, Str};
use crate::asks::Ask;
use crate::host::{Call, HOST};
use crate::nodes::Shared;
use crate::side::{Emitter, Side};
use crate::workflows::{ended, step};
use serde::de::DeserializeOwned;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, ErrorKind, Frame, Result, StagePos, SystemClock};
use tetera_ext_api::devices::{DeviceDescriptor, DeviceProvider, Setup};
use tetera_ext_api::hal::{
    Backlash, Camera, CameraCapabilities, CameraConfig, CameraEvent, Feature, FrameSink,
    Illumination, IlluminationCapabilities, IlluminationEvent, LightState, Stage,
    StageCapabilities, StageEvent, StageReading, Velocity,
};
use tetera_ext_api::ui::Settings;
use tetera_ext_api::workflow::Device;

/// How long past its timeout the host waits for a library's snap, or a device's wait, on
/// the system's clock, before it abandons the call and fails the device.
pub const GRACE: Duration = Duration::from_secs(10);

/// What the proxies keep, whatever a panic left it as.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The owner a provider of `kind`'s settings are kept for, as the extension's `check` and
/// `migrate` take it.
fn owner(kind: &str) -> String {
    format!("device.{kind}")
}

/// A library's device provider, as the host's registry holds it.
pub(crate) struct ProxyProvider {
    /// Its library.
    shared: Arc<Shared>,
    /// Its descriptor, the library's, checked.
    descriptor: DeviceDescriptor,
    /// Its settings, by its descriptor's schema, migrated by the library.
    settings: Settings,
    /// How long past their timeouts its devices' calls are waited for.
    grace: Duration,
}

impl ProxyProvider {
    /// The provider `descriptor` describes, of `shared`'s library.
    pub(crate) fn new(shared: Arc<Shared>, descriptor: DeviceDescriptor) -> Self {
        let (to, owner) = (descriptor.settings.version, owner(&descriptor.kind));
        let mut settings = Settings::new(descriptor.settings.clone());
        for from in 1..to {
            let (shared, owner) = (shared.clone(), owner.clone());
            settings =
                settings.migration(from, move |values| step(&shared, &owner, from, to, values));
        }
        Self {
            shared,
            descriptor,
            settings,
            grace: GRACE,
        }
    }

    /// The same, its devices' calls waited for `grace` past their timeouts: for the tests of
    /// a call that outlasts its timeout.
    #[cfg(test)]
    pub(crate) fn with_grace(mut self, grace: Duration) -> Self {
        self.grace = grace;
        self
    }
}

impl DeviceProvider for ProxyProvider {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    #[allow(unsafe_code)]
    fn create(&self, setup: &Setup) -> Result<Device> {
        let (kind, table) = (&self.descriptor.kind, self.shared.table);
        // A device's events are its role's, and its proxy follows its events: so a role ABI 1
        // takes no device of, which the loader refuses already, is refused here too, before
        // the library is asked anything, and no role's device is made as another's.
        let role = self.descriptor.role;
        let events = Emitter::of(role).ok_or_else(|| {
            Error::internal(format!(
                "device `{kind}` fills the {role} role, which ABI 1 takes no device of: it \
                 takes a camera, a stage or a light"
            ))
        })?;
        let proxy: fn(Arc<Linked>) -> Result<Device> = match &events {
            Emitter::Camera(_) => |l| Ok(Device::Camera(Arc::new(LibraryCamera::new(l)?))),
            Emitter::Stage(_) => |l| Ok(Device::Stage(Arc::new(LibraryStage::new(l)?))),
            Emitter::Light(_) => |l| Ok(Device::Illumination(Arc::new(LibraryLight::new(l)?))),
        };
        let owner = owner(kind);
        let values = serde_json::to_string(&setup.settings)
            .map_err(|e| Error::internal(format!("`{kind}`'s settings won't serialise: {e}")))?;
        let mut checked = Call::to(&self.shared.id);
        // SAFETY: the host's table is static; the call and both texts outlive the call to
        // `check`.
        let status =
            unsafe { (table.check)(&HOST, checked.ctx(), Str::of(&owner), Str::of(&values)) };
        ended(&owner, "check", status, &checked)?;
        let what = format!("the device `{kind}` of extension `{}`", self.shared.id);
        let side = Arc::new(Side::new(what, setup.clock.clone(), events));
        let (mut made, mut handle) = (Call::to(&self.shared.id), 0);
        // SAFETY: as above; the device's context is the side, which the link keeps until the
        // library's `close` returns, and the handle's place outlives the call to `create`.
        let status = unsafe {
            (table.create)(
                &HOST,
                made.ctx(),
                Str::of(kind),
                Str::of(&values),
                side.ctx(),
                &raw mut handle,
            )
        };
        let linked = Arc::new(Linked {
            shared: self.shared.clone(),
            handle,
            side,
            next: AtomicU64::new(1),
            grace: self.grace,
            closed: AtomicBool::new(false),
        });
        if let Err(e) = ended(&owner, "create", status, &made) {
            if handle != 0 {
                linked.close();
            }
            return Err(e);
        }
        proxy(linked)
    }
}

/// A library's device, as its proxy calls it: its library, its handle, its context, and the
/// number of its next call.
pub(crate) struct Linked {
    /// Its library.
    shared: Arc<Shared>,
    /// The handle the library keeps it behind.
    handle: u64,
    /// Its context, which the library is lent until its `close` returns.
    side: Arc<Side>,
    /// The number of its next call: never 0.
    next: AtomicU64,
    /// How long past their timeouts its calls are waited for.
    grace: Duration,
    /// Whether the library has closed it.
    closed: AtomicBool,
}

/// The answer to a timed call, and the frame it gave, if it is a snap.
type Timed = (serde_json::Value, Option<Frame>);

impl Linked {
    /// The number of the next call.
    fn number(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst)
    }

    /// The refusal of a call of the device, which has failed for `why`.
    fn refused(&self, why: &str) -> Error {
        Error::hardware(format!("{} failed: {why}", self.side.what))
    }

    /// Fails the device, as `kind`, for `why`: the error its call answers.
    fn failing(&self, kind: ErrorKind, why: String) -> Error {
        let error = Error::new(kind, format!("{} failed: {why}", self.side.what));
        self.side.fail(kind, why);
        error
    }

    /// The answer to `ask`, made as call `number`, on this thread: refused if the device has
    /// failed, before the call or during it. A panic, or an answer that isn't ABI 1's, fails
    /// it.
    #[allow(unsafe_code)]
    fn call(&self, number: u64, ask: &Ask) -> Result<serde_json::Value> {
        if let Some(why) = self.side.failed() {
            return Err(self.refused(&why));
        }
        let json = ask.to_json()?;
        let mut call = Call::to(&self.shared.id);
        // SAFETY: the library's table lives as long as the process, its device's calls may
        // come from any thread at once, and the call and the request outlive the call to
        // `call`; the handle is the library's, not yet closed.
        let status = unsafe {
            (self.shared.table.call)(&HOST, call.ctx(), self.handle, number, Str::of(&json))
        };
        let name = ask.name();
        if status == Status::PANICKED {
            let why = call.why().said();
            let why = why.strip_prefix("it panicked: ").unwrap_or(&why);
            let why = format!("its `{name}` panicked: {why}");
            return Err(self.failing(ErrorKind::Internal, why));
        }
        // A rule it broke during the call fails the call too, whatever it answered.
        if let Some(why) = self.side.failed() {
            return Err(self.refused(&why));
        }
        match status {
            Status::OK if call.failures.is_empty() => {
                let answered = call.answered.take().unwrap_or_default();
                serde_json::from_str(&answered).map_err(|e| {
                    let why = format!("it answered `{name}` with what isn't JSON: {e}");
                    self.failing(ErrorKind::Internal, why)
                })
            }
            Status::OK | Status::FAILED => Err(call.why().into_error()),
            Status(other) => Err(self.failing(
                ErrorKind::Internal,
                format!("it answered `{name}` with {other}, which ABI 1 has no status for"),
            )),
        }
    }

    /// The answer to `ask`, on this thread, as a `T`: one that isn't fails the device.
    fn ask<T: DeserializeOwned>(&self, ask: Ask) -> Result<T> {
        let answer = self.call(self.number(), &ask)?;
        self.read(&ask, answer)
    }

    /// `answer`, the answer to `ask`, as a `T`: one that isn't fails the device.
    fn read<T: DeserializeOwned>(&self, ask: &Ask, answer: serde_json::Value) -> Result<T> {
        serde_json::from_value(answer).map_err(|e| {
            let why = format!(
                "it answered `{}` with what isn't its answer: {e}",
                ask.name()
            );
            self.failing(ErrorKind::Internal, why)
        })
    }

    /// `ask`, which answers nothing, made on this thread.
    fn done(&self, ask: Ask) -> Result<()> {
        self.call(self.number(), &ask).map(drop)
    }

    /// The answer to `ask`, which the HAL can't fail, as a `T`, kept in `last`: the last
    /// kept, if the device has failed, or fails now.
    fn lasting<T: DeserializeOwned + Clone>(&self, ask: Ask, last: &Mutex<T>) -> T {
        if self.side.failed().is_some() {
            return lock(last).clone();
        }
        let name = ask.name();
        match self.ask::<T>(ask) {
            Ok(answer) => {
                *lock(last) = answer.clone();
                answer
            }
            Err(e) => {
                let why = format!("its `{name}`, which can't fail, failed: {e}");
                self.side.fail(e.kind(), why);
                lock(last).clone()
            }
        }
    }

    /// The answer to `ask`, with its `timeout` and `cancel`, made on a thread of its own and
    /// waited for until its timeout and the grace have passed; and its frame, if it is a
    /// `snap`. A call that outlasts them is abandoned, and the device failed.
    fn timed(
        self: &Arc<Self>,
        ask: Ask,
        timeout: Duration,
        cancel: &Cancel,
        snap: bool,
    ) -> Result<Timed> {
        if let Some(why) = self.side.failed() {
            return Err(self.refused(&why));
        }
        if cancel.is_cancelled() {
            return Err(Error::cancelled(format!("{}: cancelled", self.side.what)));
        }
        let number = self.number();
        if snap {
            self.side.begin_snap(number);
        }
        let (done, answered) = (Cancel::new(), Arc::new(Mutex::new(None)));
        let worker = {
            let (linked, ask, done, answered) =
                (self.clone(), ask.clone(), done.clone(), answered.clone());
            move || {
                let answer = linked.call(number, &ask);
                *lock(&answered) = Some(answer);
                done.cancel();
            }
        };
        let (shared, handle) = (self.shared.clone(), self.handle);
        let _abort = cancel.on_cancel(move || abort(&shared, handle, number));
        let thread = std::thread::Builder::new().name("tetera-ext-device".into());
        if let Err(e) = thread.spawn(worker) {
            tracing::warn!(
                "{}: no thread for its `{}`, which runs on its caller's: {e}",
                self.side.what,
                ask.name()
            );
            let answer = self.call(number, &ask);
            *lock(&answered) = Some(answer);
        }
        let net = timeout.saturating_add(self.grace);
        let _ = SystemClock::new().wait_for(net, &done);
        let answer = lock(&answered).take();
        let Some(answer) = answer else {
            return Err(self.abandon(&ask, number, timeout, cancel, snap));
        };
        let (frame, kept) = match snap {
            true => self.side.end_snap(number),
            false => (None, 0),
        };
        if kept > 0 {
            let why = format!(
                "it kept {kept} buffer(s) lent for its `{}` past the call: the host keeps them \
                 for good",
                ask.name()
            );
            return Err(self.failing(ErrorKind::Internal, why));
        }
        answer.map(|answer| (answer, frame))
    }

    /// The error of call `number`, `ask`, which outlasted its `timeout` by the grace: the
    /// call aborted, its buffers kept for good, and the device failed.
    fn abandon(
        &self,
        ask: &Ask,
        number: u64,
        timeout: Duration,
        cancel: &Cancel,
        snap: bool,
    ) -> Error {
        abort(&self.shared, self.handle, number);
        if snap {
            self.side.end_snap(number);
        }
        let why = format!(
            "its `{}` outlasted its timeout of {timeout:?} by {:?}: it didn't keep its timeout",
            ask.name(),
            self.grace
        );
        let error = self.failing(ErrorKind::Timeout, why);
        match cancel.is_cancelled() {
            true => Error::cancelled(error.message()),
            false => error,
        }
    }

    /// Starts the camera's stream into `sink`: the frames given for the call that starts it
    /// go to it until the stream ends.
    fn start(&self, sink: Arc<dyn FrameSink>) -> Result<()> {
        if let Some(why) = self.side.failed() {
            return Err(self.refused(&why));
        }
        let number = self.number();
        self.side.begin_stream(number, sink);
        let started = self.call(number, &Ask::CameraStart);
        if started.is_err() {
            self.ended(number);
        }
        started.map(drop)
    }

    /// Stops the camera's stream: once the library's `stop` has returned, each stream that
    /// hasn't ended ends, and its sink is let go of. A failed device's streams have ended:
    /// it has nothing to stop, and the library's stream, if it has one, stops as it closes.
    fn stop(&self) -> Result<()> {
        if self.side.failed().is_none() {
            self.done(Ask::CameraStop)?;
        }
        for stream in self.side.streams() {
            self.ended(stream);
        }
        Ok(())
    }

    /// Ends the stream that call `number` began: a buffer of it still lent fails the device.
    fn ended(&self, number: u64) {
        let kept = self.side.end_stream(number);
        if kept > 0 {
            let why = format!(
                "it kept {kept} buffer(s) of its stream past their delivery: the host keeps them \
                 for good"
            );
            self.side.fail(ErrorKind::Internal, why);
        }
    }

    /// Drops the device, as its proxy drops: its stream stopped, then closed.
    fn drop_device(&self) {
        let streams = !self.side.streams().is_empty();
        if streams
            && self.side.failed().is_none()
            && let Err(e) = self.stop()
        {
            tracing::warn!(
                "{}: its stream didn't stop as it was dropped: {e}",
                self.side.what
            );
        }
        self.close();
    }

    /// Closes the device in the library, once: its waits ended first, and what it holds of
    /// the host's let go of after.
    #[allow(unsafe_code)]
    fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.side.close();
        let mut call = Call::to(&self.shared.id);
        // SAFETY: the library's table lives as long as the process; the call outlives the
        // call to `close`, which the host makes once, for a handle the library gave.
        unsafe { (self.shared.table.close)(&HOST, call.ctx(), self.handle) };
        let held = self.side.release();
        if held > 0 {
            tracing::error!(
                "{}: it held {held} buffer(s) as it closed: the host keeps them for good",
                self.side.what
            );
        }
    }

    /// The device's events, as `pick` finds its role's: none, if it hasn't that role's.
    fn events<E>(&self, pick: impl FnOnce(&Emitter) -> Option<Receiver<E>>) -> Receiver<E> {
        pick(&self.side.events).unwrap_or_else(|| std::sync::mpsc::channel().1)
    }
}

/// Aborts call `number` of the library's device `handle`, as its caller is cancelled or the
/// call abandoned.
#[allow(unsafe_code)]
fn abort(shared: &Shared, handle: u64, number: u64) {
    // SAFETY: the library's table lives as long as the process, and its `abort` may be called
    // from any thread, at any time.
    let status = unsafe { (shared.table.abort)(handle, number) };
    if status != Status::OK {
        let library = shared.id.as_str();
        tracing::warn!(extension = library, "its `abort` answered {}", status.0);
    }
}

/// A library's camera.
struct LibraryCamera {
    linked: Arc<Linked>,
    /// What it can do, as it said last.
    capabilities: Mutex<CameraCapabilities>,
    /// The configuration it gave last.
    config: Mutex<CameraConfig>,
    /// The features it gave last.
    features: Mutex<Vec<Feature>>,
}

impl LibraryCamera {
    /// The camera `linked` is, with what it can do: closed, if it won't say.
    fn new(linked: Arc<Linked>) -> Result<Self> {
        let capabilities: CameraCapabilities = linked
            .ask(Ask::CameraCapabilities)
            .inspect_err(|_| linked.close())?;
        let config = Mutex::new(capabilities.default_config());
        Ok(Self {
            linked,
            capabilities: Mutex::new(capabilities),
            config,
            features: Mutex::new(Vec::new()),
        })
    }
}

impl Camera for LibraryCamera {
    /// What it can do now, asked each time, as a vendor feature can change it.
    fn capabilities(&self) -> CameraCapabilities {
        self.linked
            .lasting(Ask::CameraCapabilities, &self.capabilities)
    }

    fn config(&self) -> CameraConfig {
        self.linked.lasting(Ask::CameraConfig, &self.config)
    }

    fn configure(&self, config: &CameraConfig) -> Result<()> {
        let config = config.clone();
        self.linked.done(Ask::CameraConfigure { config })
    }

    fn start(&self, sink: Arc<dyn FrameSink>) -> Result<()> {
        self.linked.start(sink)
    }

    fn stop(&self) -> Result<()> {
        self.linked.stop()
    }

    fn is_streaming(&self) -> bool {
        let streaming = Mutex::new(false);
        self.linked.lasting(Ask::CameraIsStreaming, &streaming)
            && self.linked.side.failed().is_none()
    }

    fn snap(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        let ask = Ask::CameraSnap { timeout };
        let (_, frame) = self.linked.timed(ask, timeout, cancel, true)?;
        frame.ok_or_else(|| {
            let why = "it answered a snap, and gave no frame".to_owned();
            self.linked.failing(ErrorKind::Internal, why)
        })
    }

    fn trigger(&self) -> Result<()> {
        self.linked.done(Ask::CameraTrigger)
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<CameraConfig> {
        let ask = Ask::CameraWait { timeout };
        let (answer, _) = self.linked.timed(ask.clone(), timeout, cancel, false)?;
        let config: CameraConfig = self.linked.read(&ask, answer)?;
        *lock(&self.config) = config.clone();
        Ok(config)
    }

    fn features(&self) -> Vec<Feature> {
        self.linked.lasting(Ask::CameraFeatures, &self.features)
    }

    fn feature(&self, name: &str) -> Result<serde_json::Value> {
        let name = name.to_owned();
        self.linked.ask(Ask::CameraFeature { name })
    }

    fn set_feature(&self, name: &str, value: &serde_json::Value) -> Result<()> {
        let (name, value) = (name.to_owned(), value.clone());
        self.linked.done(Ask::CameraSetFeature { name, value })
    }

    fn subscribe(&self) -> Receiver<CameraEvent> {
        self.linked.events(|events| match events {
            Emitter::Camera(events) => Some(events.subscribe()),
            _ => None,
        })
    }
}

impl Drop for LibraryCamera {
    fn drop(&mut self) {
        self.linked.drop_device();
    }
}

/// A library's stage.
struct LibraryStage {
    linked: Arc<Linked>,
    capabilities: StageCapabilities,
    /// The backlash compensation it gave last.
    backlash: Mutex<Backlash>,
}

impl LibraryStage {
    /// The stage `linked` is, with what it can do: closed, if it won't say.
    fn new(linked: Arc<Linked>) -> Result<Self> {
        let capabilities: StageCapabilities = linked
            .ask(Ask::StageCapabilities)
            .inspect_err(|_| linked.close())?;
        Ok(Self {
            linked,
            capabilities,
            backlash: Mutex::new(Backlash::default()),
        })
    }
}

impl Stage for LibraryStage {
    fn capabilities(&self) -> StageCapabilities {
        self.capabilities.clone()
    }

    fn reading(&self) -> Result<StageReading> {
        self.linked.ask(Ask::StageReading)
    }

    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        self.linked.done(Ask::StageMoveTo { target, speed })
    }

    fn move_by(&self, delta: StagePos, speed: Option<f64>) -> Result<()> {
        self.linked.done(Ask::StageMoveBy { delta, speed })
    }

    fn jog(&self, velocity: Velocity) -> Result<()> {
        self.linked.done(Ask::StageJog { velocity })
    }

    fn stop_jog(&self) -> Result<()> {
        self.linked.done(Ask::StageStopJog)
    }

    fn halt(&self) -> Result<()> {
        self.linked.done(Ask::StageHalt)
    }

    fn home(&self) -> Result<()> {
        self.linked.done(Ask::StageHome)
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        let ask = Ask::StageWait { timeout };
        let (answer, _) = self.linked.timed(ask.clone(), timeout, cancel, false)?;
        self.linked.read(&ask, answer)
    }

    fn backlash(&self) -> Backlash {
        self.linked.lasting(Ask::StageBacklash, &self.backlash)
    }

    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        self.linked.done(Ask::StageSetBacklash { backlash })?;
        *lock(&self.backlash) = backlash;
        Ok(())
    }

    fn subscribe(&self) -> Receiver<StageEvent> {
        self.linked.events(|events| match events {
            Emitter::Stage(events) => Some(events.subscribe()),
            _ => None,
        })
    }
}

impl Drop for LibraryStage {
    fn drop(&mut self) {
        self.linked.drop_device();
    }
}

/// A library's light.
struct LibraryLight {
    linked: Arc<Linked>,
    capabilities: IlluminationCapabilities,
}

impl LibraryLight {
    /// The light `linked` is, with what it can do: closed, if it won't say.
    fn new(linked: Arc<Linked>) -> Result<Self> {
        let capabilities: IlluminationCapabilities = linked
            .ask(Ask::LightCapabilities)
            .inspect_err(|_| linked.close())?;
        Ok(Self {
            linked,
            capabilities,
        })
    }
}

impl Illumination for LibraryLight {
    fn capabilities(&self) -> IlluminationCapabilities {
        self.capabilities.clone()
    }

    fn state(&self, channel: &str) -> Result<LightState> {
        let channel = channel.to_owned();
        self.linked.ask(Ask::LightState { channel })
    }

    fn set(&self, channel: &str, state: LightState) -> Result<()> {
        let channel = channel.to_owned();
        self.linked.done(Ask::LightSet { channel, state })
    }

    fn on(&self, channel: &str) -> Result<()> {
        let channel = channel.to_owned();
        self.linked.done(Ask::LightOn { channel })
    }

    fn off(&self, channel: &str) -> Result<()> {
        let channel = channel.to_owned();
        self.linked.done(Ask::LightOff { channel })
    }

    fn set_level(&self, channel: &str, level: f64) -> Result<()> {
        let channel = channel.to_owned();
        self.linked.done(Ask::LightSetLevel { channel, level })
    }

    fn flash(&self, channel: &str, level: f64, duration: Duration) -> Result<()> {
        let channel = channel.to_owned();
        self.linked.done(Ask::LightFlash {
            channel,
            level,
            duration,
        })
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<Vec<LightState>> {
        let ask = Ask::LightWait { timeout };
        let (answer, _) = self.linked.timed(ask.clone(), timeout, cancel, false)?;
        self.linked.read(&ask, answer)
    }

    fn subscribe(&self) -> Receiver<IlluminationEvent> {
        self.linked.events(|events| match events {
            Emitter::Light(events) => Some(events.subscribe()),
            _ => None,
        })
    }
}

impl Drop for LibraryLight {
    fn drop(&mut self) {
        self.linked.drop_device();
    }
}
