//! A library's devices, both sides of ABI 1 in the process (P2.25, ADR-0037): the tests'
//! extension's camera, stage and light, the HAL's fakes, made across the boundary on the
//! host's clock, through the glue as `export!` makes it, and a stage that doesn't home taken
//! out of alarm across it (P2.28); and the crafted library's cameras,
//! each breaking one of ABI 1's rules for devices, for the host to catch. The fixture's
//! library, and the HAL's suites on its devices, are in `tests/devices.rs`.

use super::about;
use super::crafted::{self, Dev};
use crate::abi::{ExtensionTable, Status, Str};
use crate::devices::ProxyProvider;
use crate::host::{Call, HOST};
use crate::library;
use crate::nodes::Shared;
use crate::side::{Emitter, PANIC_IN, Side};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, ManualClock, MonoTime, Result};
use tetera_ext_api::devices::{DeviceDescriptor, DeviceProvider, Setup};
use tetera_ext_api::hal::contract::camera::channel_sink;
use tetera_ext_api::hal::contract::stage::a_stage_that_doesnt_home_leaves_alarm_where_it_stands;
use tetera_ext_api::hal::fake::{FakeCamera, FakeIllumination, FakeStage, Pace, StageFault};
use tetera_ext_api::hal::{
    Camera, CameraCapabilities, CameraConfig, CameraEvent, Feature, FrameSink, StageEvent,
    StageState,
};
use tetera_ext_api::schemars::JsonSchema;
use tetera_ext_api::ui::{Settings, Values};
use tetera_ext_api::workflow::{Device, Devices, Role};
use tetera_ext_api::{About, Extension, Registrar};

/// The in-process device extension's ID.
pub(super) const DEVS: &str = "org.example.devs";

/// The safety net of a wait for what is due.
const NET: Duration = Duration::from_secs(30);

/// The tests' device extension, made in the process: `devs-camera`, `devs-stage` and
/// `devs-light`, the HAL's fakes; `devs-unhomed`, the fake stage made without a home, at
/// once; `devs-panics`, a camera whose calls panic, but its
/// capabilities and its events; and `devs-narrows`, the fake camera, whose exposures run half
/// as long once a vendor feature is set.
pub(super) struct Devs;

impl Extension for Devs {
    fn about(&self) -> About {
        about(DEVS)
    }

    fn register(&self, r: &mut Registrar) -> Result<()> {
        let kinds = [
            ("devs-camera", Role::Camera),
            ("devs-stage", Role::Stage),
            ("devs-unhomed", Role::Stage),
            ("devs-light", Role::Illumination),
            ("devs-panics", Role::Camera),
            ("devs-narrows", Role::Camera),
        ];
        for (kind, role) in kinds {
            r.device(Arc::new(Faked::new(kind, role)?))?;
        }
        Ok(())
    }
}

/// A fake's settings.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Rate {
    /// The camera's most frames a second.
    max_fps: f64,
}

impl Default for Rate {
    fn default() -> Self {
        Self { max_fps: 30.0 }
    }
}

thread_local! {
    /// The clock the tests' providers were lent last on this thread, as a device is made on
    /// the thread that asks for it.
    static LENT: RefCell<Option<Arc<dyn Clock>>> = const { RefCell::new(None) };
    /// The stage made without a home last on this thread, for a test to put in alarm on the
    /// library's side.
    static UNHOMED: RefCell<Option<Arc<FakeStage>>> = const { RefCell::new(None) };
}

/// A provider of one of the HAL's fakes.
struct Faked {
    descriptor: DeviceDescriptor,
    settings: Settings,
}

impl Faked {
    fn new(kind: &str, role: Role) -> Result<Self> {
        let settings = Settings::typed::<Rate>(1)?;
        let schema = settings.schema().clone();
        let descriptor = DeviceDescriptor::new(kind, role, format!("A fake {role}"), schema)
            .blurb(format!("The HAL's fake {role}, from a library."));
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl DeviceProvider for Faked {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn create(&self, setup: &Setup) -> Result<Device> {
        let rate: Rate =
            serde_json::from_value(serde_json::Value::Object(setup.settings.clone())).unwrap();
        let clock = setup.clock.clone();
        LENT.set(Some(clock.clone()));
        Ok(match self.descriptor.kind.as_str() {
            "devs-camera" => Device::Camera(Arc::new(FakeCamera::new(clock, rate.max_fps))),
            "devs-stage" => Device::Stage(Arc::new(FakeStage::new(clock, Pace::Timed))),
            "devs-unhomed" => {
                let stage = Arc::new(FakeStage::new(clock, Pace::Instant).without_home());
                UNHOMED.set(Some(stage.clone()));
                Device::Stage(stage)
            }
            "devs-light" => Device::Illumination(Arc::new(FakeIllumination::new(clock))),
            "devs-narrows" => {
                Device::Camera(Arc::new(Narrows::new(FakeCamera::new(clock, rate.max_fps))))
            }
            _ => Device::Camera(Arc::new(Panics(FakeCamera::new(clock, rate.max_fps)))),
        })
    }
}

/// The fake camera, whose exposures run half as long once a vendor feature is set, as a
/// GenICam camera's do once its link's throughput limit is lowered (ADR-0038).
pub(super) struct Narrows {
    camera: FakeCamera,
    set: AtomicBool,
}

impl Narrows {
    /// `camera`, whose exposures narrow once a vendor feature is set.
    pub(super) fn new(camera: FakeCamera) -> Self {
        Self {
            camera,
            set: AtomicBool::new(false),
        }
    }
}

impl Camera for Narrows {
    fn capabilities(&self) -> CameraCapabilities {
        let mut caps = self.camera.capabilities();
        if self.set.load(Ordering::Acquire) {
            for f in caps.modes.iter_mut().flat_map(|m| m.formats.iter_mut()) {
                f.exposure_ms.span.max /= 2.0;
            }
        }
        caps
    }
    fn config(&self) -> CameraConfig {
        self.camera.config()
    }
    fn configure(&self, config: &CameraConfig) -> Result<()> {
        self.camera.configure(config)
    }
    fn start(&self, sink: Arc<dyn FrameSink>) -> Result<()> {
        self.camera.start(sink)
    }
    fn stop(&self) -> Result<()> {
        self.camera.stop()
    }
    fn is_streaming(&self) -> bool {
        self.camera.is_streaming()
    }
    fn snap(&self, timeout: Duration, cancel: &Cancel) -> Result<tetera_core::Frame> {
        self.camera.snap(timeout, cancel)
    }
    fn trigger(&self) -> Result<()> {
        self.camera.trigger()
    }
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<CameraConfig> {
        self.camera.wait(timeout, cancel)
    }
    fn features(&self) -> Vec<Feature> {
        self.camera.features()
    }
    fn feature(&self, name: &str) -> Result<serde_json::Value> {
        self.camera.feature(name)
    }
    fn set_feature(&self, name: &str, value: &serde_json::Value) -> Result<()> {
        self.camera.set_feature(name, value)?;
        self.set.store(true, Ordering::Release);
        Ok(())
    }
    fn subscribe(&self) -> Receiver<CameraEvent> {
        self.camera.subscribe()
    }
}

/// A camera whose calls panic, but its capabilities and its events.
struct Panics(FakeCamera);

impl Camera for Panics {
    fn capabilities(&self) -> CameraCapabilities {
        self.0.capabilities()
    }
    fn config(&self) -> CameraConfig {
        panic!("a test's camera panics in `config`")
    }
    fn configure(&self, _: &CameraConfig) -> Result<()> {
        panic!("a test's camera panics in `configure`")
    }
    fn start(&self, _: Arc<dyn FrameSink>) -> Result<()> {
        panic!("a test's camera panics in `start`")
    }
    fn stop(&self) -> Result<()> {
        panic!("a test's camera panics in `stop`")
    }
    fn is_streaming(&self) -> bool {
        panic!("a test's camera panics in `is_streaming`")
    }
    fn snap(&self, _: Duration, _: &Cancel) -> Result<tetera_core::Frame> {
        panic!("a test's camera panics in `snap`")
    }
    fn trigger(&self) -> Result<()> {
        panic!("a test's camera panics in `trigger`")
    }
    fn wait(&self, _: Duration, _: &Cancel) -> Result<CameraConfig> {
        panic!("a test's camera panics in `wait`")
    }
    fn features(&self) -> Vec<Feature> {
        panic!("a test's camera panics in `features`")
    }
    fn feature(&self, _: &str) -> Result<serde_json::Value> {
        panic!("a test's camera panics in `feature`")
    }
    fn set_feature(&self, _: &str, _: &serde_json::Value) -> Result<()> {
        panic!("a test's camera panics in `set_feature`")
    }
    fn subscribe(&self) -> Receiver<CameraEvent> {
        self.0.subscribe()
    }
}

/// The tests' device extension's table, through the glue, in a slot of its own.
fn devs() -> *const ExtensionTable {
    crate::__table!(|| -> Box<dyn Extension> { Box::new(Devs) })
}

/// A device of `kind`, of the tests' extension loaded from its table, on `clock`.
#[allow(unsafe_code)]
fn made(kind: &str, clock: &ManualClock) -> Result<Device> {
    // SAFETY: the glue's table is static.
    let library = unsafe { library::from_table(about(DEVS), Path::new(r"C:\devs.dll"), devs()) }?;
    let mut registrar = Registrar::new();
    registrar.install(&library)?;
    let made = Devices::new();
    let setup = Setup::new(Arc::new(clock.clone()), Values::new(), &made);
    registrar.devices().create(kind, &setup)
}

fn camera(device: Device) -> Arc<dyn Camera> {
    match device {
        Device::Camera(camera) => camera,
        _ => panic!("a camera"),
    }
}

/// The events `events` holds now.
fn seen<E>(events: &Receiver<E>) -> Vec<E> {
    events.try_iter().collect()
}

/// The message of the last `Error` event in `events`.
fn error_said(events: &[CameraEvent]) -> String {
    let error = events.iter().rev().find_map(|e| match e {
        CameraEvent::Error { message, .. } => Some(message.clone()),
        _ => None,
    });
    error.unwrap_or_else(|| panic!("an error said: {events:?}"))
}

#[test]
fn what_a_librarys_camera_can_do_is_asked_again_once_a_vendor_feature_changes_it() {
    let clock = ManualClock::default();
    let camera = camera(made("devs-narrows", &clock).unwrap());
    let longest = |caps: CameraCapabilities| caps.modes[0].formats[0].exposure_ms.span.max;
    let before = longest(camera.capabilities());
    camera
        .set_feature("Gamma", &serde_json::json!(2.0))
        .unwrap();
    assert_eq!(longest(camera.capabilities()), before / 2.0);
}

#[test]
fn a_librarys_camera_snaps_on_the_hosts_clock_into_the_hosts_buffer_as_a_fake_built_in_does() {
    let clock = ManualClock::default();
    clock.advance(Duration::from_secs(5));
    let camera = camera(made("devs-camera", &clock).unwrap());
    let built_in = FakeCamera::new(Arc::new(clock.clone()), 30.0);
    assert_eq!(camera.capabilities(), built_in.capabilities());
    assert_eq!(camera.config(), built_in.config());

    // Both snap at once, on the host's clock, which the test drives.
    let start = clock.now();
    let exposure = camera.config().exposure;
    let (across, here) = std::thread::scope(|scope| {
        let across = scope.spawn(|| camera.snap(NET, &Cancel::new()));
        let here = scope.spawn(|| built_in.snap(NET, &Cancel::new()));
        assert!(
            clock.wait_for_waiters(2, NET),
            "both snaps wait on the clock"
        );
        clock.advance(exposure);
        (
            across.join().unwrap().unwrap(),
            here.join().unwrap().unwrap(),
        )
    });
    assert_eq!(across.layout(), here.layout());
    assert_eq!(across.data(), here.data(), "the same picture");
    let (a, b) = (across.meta(), here.meta());
    assert_eq!(
        (a.seq, a.exposure_start, a.exposure_end, a.exposure, a.gain),
        (b.seq, b.exposure_start, b.exposure_end, b.exposure, b.gain),
        "the same metadata, on the host's clock"
    );
    assert_eq!(a.exposure_start.mono, start);
    assert_eq!(a.exposure_start.utc, clock.stamp().utc_at(start));

    // The clock it was lent reads the host's, until the device is closed.
    let lent = LENT.take().expect("the clock the camera was lent");
    assert_eq!(lent.now(), clock.now());
    drop(camera);
    let last = lent.now();
    clock.advance(Duration::from_secs(1));
    assert_eq!(lent.now(), last, "a closed device's clock stands still");
    let waited = lent.wait_until(MonoTime(u64::MAX), &Cancel::new());
    assert!(waited.is_err(), "a closed device's waits end at once");
}

#[test]
fn a_librarys_snap_ends_as_the_hosts_call_is_cancelled_and_keeps_its_timeout() {
    let clock = ManualClock::default();
    let camera = camera(made("devs-camera", &clock).unwrap());
    let long = CameraConfig {
        exposure: Duration::from_secs(1),
        ..camera.config()
    };
    camera.configure(&long).unwrap();
    let cancel = Cancel::new();
    let cancelled = std::thread::scope(|scope| {
        let snap = scope.spawn(|| camera.snap(NET, &cancel));
        assert!(
            clock.wait_for_waiters(1, NET),
            "the snap waits on the clock"
        );
        cancel.cancel();
        snap.join().unwrap().unwrap_err()
    });
    assert_eq!(cancelled.kind(), ErrorKind::Cancelled, "{cancelled}");
    // Its timeout, on the host's clock: a snap longer than it is refused at its end.
    let timed_out = std::thread::scope(|scope| {
        let snap = scope.spawn(|| camera.snap(Duration::from_millis(100), &Cancel::new()));
        assert!(
            clock.wait_for_waiters(1, NET),
            "the snap waits on the clock"
        );
        clock.advance(Duration::from_millis(100));
        snap.join().unwrap().unwrap_err()
    });
    assert_eq!(timed_out.kind(), ErrorKind::Timeout, "{timed_out}");
    // Neither failed the device.
    camera
        .configure(&camera.capabilities().default_config())
        .unwrap();
}

#[test]
fn a_librarys_stage_and_light_answer_across_and_say_their_events() {
    let clock = ManualClock::default();
    let Device::Stage(stage) = made("devs-stage", &clock).unwrap() else {
        panic!("a stage");
    };
    let events = stage.subscribe();
    let target = tetera_core::StagePos {
        x: tetera_core::Um(100.0),
        ..stage.reading().unwrap().position
    };
    stage.move_to(target, None).unwrap();
    let reading = std::thread::scope(|scope| {
        let waiting = scope.spawn(|| stage.wait(NET, &Cancel::new()));
        // The move's timer, and the wait.
        assert!(clock.wait_for_waiters(2, NET), "the move takes time");
        clock.advance(Duration::from_secs(1));
        waiting.join().unwrap().unwrap()
    });
    assert_eq!(reading.position.x, tetera_core::Um(100.0));
    let said = seen(&events);
    assert!(
        said.iter().any(|e| matches!(e, StageEvent::State { .. })),
        "{said:?}"
    );

    let Device::Illumination(light) = made("devs-light", &clock).unwrap() else {
        panic!("a light");
    };
    let channel = light.capabilities().channels[0].name.clone();
    light.set_level(&channel, 0.25).unwrap();
    light.on(&channel).unwrap();
    let state = light.state(&channel).unwrap();
    assert_eq!((state.on, state.level), (true, 0.25));
    assert!(light.state("no such channel").is_err());
}

#[test]
fn a_librarys_stage_that_doesnt_home_leaves_alarm_where_it_stands_across() {
    let clock = ManualClock::default();
    let Device::Stage(stage) = made("devs-unhomed", &clock).unwrap() else {
        panic!("a stage");
    };
    assert_eq!(stage.capabilities().home, None);
    // In alarm on the library's side: the host is told by its event alone.
    let fake = UNHOMED.take().expect("the fake the library made");
    fake.inject(StageFault::Alarm);
    assert_eq!(stage.reading().unwrap().state, StageState::Alarm);
    a_stage_that_doesnt_home_leaves_alarm_where_it_stands(stage.as_ref(), NET);
}

#[test]
fn a_call_that_panics_fails_the_device_which_says_why_and_the_host_goes_on() {
    let clock = ManualClock::default();
    let camera = camera(made("devs-panics", &clock).unwrap());
    let events = camera.subscribe();
    let config = camera.capabilities().default_config();
    let e = camera.configure(&config).unwrap_err();
    let why = "its `camera.configure` panicked: a test's camera panics in `configure`";
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(
        e.message(),
        format!("the device `devs-panics` of extension `{DEVS}` failed: {why}")
    );
    assert_eq!(error_said(&seen(&events)), why);
    // Failed from then on, saying why: but what can't fail answers as it last did.
    let refused = camera.trigger().unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Hardware);
    assert!(refused.message().ends_with(why), "{refused}");
    assert_eq!(camera.config(), config);
    assert!(!camera.is_streaming());
    assert!(camera.features().is_empty());
    camera.stop().expect("a failed camera has nothing to stop");
    // The process goes on: another device of the library is made, and answers.
    let other = self::camera(made("devs-camera", &clock).unwrap());
    other.configure(&config).unwrap();
}

#[test]
fn a_device_dropped_while_it_streams_stops_and_lets_go_of_its_sink() {
    let clock = ManualClock::default();
    let camera = camera(made("devs-camera", &clock).unwrap());
    let events = camera.subscribe();
    let (sink, frames) = channel_sink();
    camera.start(sink.clone()).unwrap();
    assert!(camera.is_streaming());
    // A frame, on the host's clock.
    assert!(
        clock.wait_for_waiters(1, NET),
        "the stream waits on the clock"
    );
    clock.advance(Duration::from_secs(1));
    let frame = frames.recv_timeout(NET).expect("a frame");
    drop(frame);
    drop(camera);
    assert_eq!(
        Arc::strong_count(&sink),
        1,
        "once the camera is dropped, neither side holds its sink"
    );
    let said = seen(&events);
    assert_eq!(said.first(), Some(&CameraEvent::Started), "{said:?}");
    assert_eq!(said.last(), Some(&CameraEvent::Stopped), "{said:?}");
}

#[test]
fn a_device_dropped_while_it_streams_is_stopped_before_it_is_closed() {
    let (camera, handle) = crafted(Dev::Streams, Duration::from_secs(10));
    let (sink, _frames) = channel_sink();
    camera.start(sink.clone()).unwrap();
    // Its device wouldn't stop as it is closed: the host stops it first.
    drop(camera);
    assert!(crafted::closed(handle, NET), "the device is closed");
    assert!(
        !crafted::closed_streaming(handle),
        "the device was stopped before it was closed"
    );
    assert_eq!(Arc::strong_count(&sink), 1, "neither side holds its sink");
}

#[test]
#[allow(unsafe_code)]
fn a_call_aborted_before_it_begins_begins_cancelled() {
    let clock = ManualClock::default();
    let table = devs();
    // SAFETY: the glue's table is static.
    let library = unsafe { library::from_table(about(DEVS), Path::new(r"C:\devs.dll"), table) };
    drop(library.unwrap());
    // SAFETY: as above.
    let table: &ExtensionTable = unsafe { &*table };
    let side = Arc::new(Side::new(
        "a device".into(),
        Arc::new(clock.clone()),
        Emitter::of(Role::Camera).unwrap(),
    ));
    let (mut call, mut handle) = (Call::to(DEVS), 0);
    // SAFETY: the host's table is static; the call, the texts, the side and the handle's
    // place outlive the calls; the device is closed once.
    unsafe {
        let made = (table.create)(
            &HOST,
            call.ctx(),
            Str::of("devs-camera"),
            Str::of("{}"),
            side.ctx(),
            &raw mut handle,
        );
        assert_eq!(made, Status::OK, "{:?}", call.failures);
        assert_eq!((table.abort)(handle, 5), Status::OK);
        // A snap with no time for its exposure: its timeout, at once, unless it begins
        // cancelled, as its clock sees its cancel first.
        let mut snap = Call::to(DEVS);
        let request = r#"{"call":"camera.snap","timeout":{"secs":0,"nanos":0}}"#;
        let status = (table.call)(&HOST, snap.ctx(), handle, 5, Str::of(request));
        assert_eq!(status, Status::FAILED);
        assert_eq!(snap.why().kind, ErrorKind::Cancelled, "{:?}", snap.why());
        assert_eq!(clock.waiting(), 0, "it never waited");
        // A device it hasn't, and an abort after its call, do nothing.
        assert_eq!((table.abort)(handle + 1, 6), Status::OK);
        let mut config = Call::to(DEVS);
        let request = r#"{"call":"camera.config"}"#;
        let status = (table.call)(&HOST, config.ctx(), handle, 6, Str::of(request));
        assert_eq!(status, Status::OK, "{:?}", config.failures);
        (table.close)(&HOST, call.ctx(), handle);
        // A closed device's calls are refused.
        let mut after = Call::to(DEVS);
        let status = (table.call)(&HOST, after.ctx(), handle, 7, Str::of(request));
        assert_eq!(status, Status::FAILED);
        assert!(
            after.why().message.contains("`close` dropped it"),
            "{:?}",
            after.why()
        );
    }
}

/// A crafted camera of `dev`, its calls waited for `grace` past their timeouts: and its
/// handle.
fn crafted(dev: Dev, grace: Duration) -> (Arc<dyn Camera>, u64) {
    let shared = Arc::new(Shared {
        id: "org.example.crafted".into(),
        table: &crafted::TABLE,
    });
    let settings = Settings::typed::<Rate>(1).unwrap().schema().clone();
    let descriptor = DeviceDescriptor::new(dev.kind(), Role::Camera, "A crafted camera", settings)
        .blurb("A camera made by hand.");
    let provider = ProxyProvider::new(shared, descriptor).with_grace(grace);
    let made = Devices::new();
    let setup = Setup::new(Arc::new(ManualClock::default()), Values::new(), &made);
    let camera = camera(provider.create(&setup).unwrap());
    (camera, crafted::handle_of(dev).unwrap())
}

#[test]
fn a_device_of_a_role_abi_1_takes_none_of_is_refused_before_the_library_is_asked_anything() {
    let shared = Arc::new(Shared {
        id: "org.example.crafted".into(),
        table: &crafted::TABLE,
    });
    // A turret past the loader, which refuses one as it reads a library's description. The
    // crafted library makes no device of its kind, so a library asked for one says so.
    let settings = Settings::typed::<Rate>(1).unwrap().schema().clone();
    let descriptor = DeviceDescriptor::new(
        "crafted-turret",
        Role::Objective,
        "A crafted turret",
        settings,
    )
    .blurb("A turret made by hand.");
    let provider = ProxyProvider::new(shared, descriptor);
    let made = Devices::new();
    let setup = Setup::new(Arc::new(ManualClock::default()), Values::new(), &made);
    let Err(e) = provider.create(&setup) else {
        panic!("a turret was made from a library");
    };
    assert_eq!(
        e.message(),
        "device `crafted-turret` fills the objective role, which ABI 1 takes no device of: it \
         takes a camera, a stage or a light"
    );
}

/// That `result` failed the crafted camera `camera`, whose events are `events`, saying
/// `why`: in its error, in an event, and in each call's refusal from then on.
fn fails<T: std::fmt::Debug>(
    camera: &dyn Camera,
    events: &Receiver<CameraEvent>,
    result: Result<T>,
    why: &str,
) {
    let e = result.unwrap_err();
    assert!(e.message().contains(why), "{e}");
    let said = error_said(&seen(events));
    assert!(said.contains(why), "{said}");
    let refused = camera.trigger().unwrap_err();
    assert!(refused.message().contains(why), "{refused}");
}

#[test]
fn a_buffer_kept_past_its_delivery_is_refused_and_fails_the_device() {
    let quick = Duration::from_secs(10);
    let cases = [
        (
            Dev::KeepsBuffer,
            "it kept 1 buffer(s) lent for its `camera.snap` past the call",
        ),
        (
            Dev::DeliversTwice,
            "a buffer the host didn't lend it, or gave one back twice",
        ),
        (
            Dev::DeliversStranger,
            "a buffer the host didn't lend it, or gave one back twice",
        ),
        (
            Dev::BadLayout,
            "it asked for a frame whose layout isn't one",
        ),
    ];
    for (dev, why) in cases {
        let (camera, _) = crafted(dev, quick);
        let events = camera.subscribe();
        fails(&*camera, &events, camera.snap(quick, &Cancel::new()), why);
    }
    // A stream's buffer, still lent as the stream ends.
    let (camera, _) = crafted(Dev::StreamKeeps, quick);
    let events = camera.subscribe();
    let (sink, _frames) = channel_sink();
    let started = camera.start(sink.clone());
    fails(
        &*camera,
        &events,
        started,
        "it kept 1 buffer(s) of its stream past their delivery",
    );
    assert_eq!(Arc::strong_count(&sink), 1, "the stream's sink let go of");
}

#[test]
fn a_hosts_cancel_aborts_a_librarys_call_across() {
    let (camera, handle) = crafted(Dev::WaitsForAbort, Duration::from_secs(10));
    let cancel = Cancel::new();
    let e = std::thread::scope(|scope| {
        // Its net, its timeout and the grace, is long enough that only an abort ends it first.
        let snap = scope.spawn(|| camera.snap(Duration::from_secs(20), &cancel));
        // Its first call was its capabilities'; the snap is its second.
        assert!(crafted::under_way(handle, 2, NET), "the snap is under way");
        cancel.cancel();
        snap.join().unwrap().unwrap_err()
    });
    assert_eq!(e.kind(), ErrorKind::Cancelled, "{e}");
    assert_eq!(e.message(), "the crafted snap was aborted");
    camera.trigger().expect("an aborted call fails no device");
}

#[test]
fn a_call_that_outlasts_its_timeout_is_abandoned_and_fails_the_device() {
    let (camera, handle) = crafted(Dev::Hangs, Duration::from_millis(50));
    let events = camera.subscribe();
    let timeout = Duration::from_millis(10);
    let why = "its `camera.snap` outlasted its timeout of 10ms by 50ms: it didn't keep its timeout";
    let e = camera.snap(timeout, &Cancel::new());
    assert_eq!(e.as_ref().unwrap_err().kind(), ErrorKind::Timeout);
    fails(&*camera, &events, e, why);
    // The call goes on in the library, its answer dropped; the device closes as it drops.
    crafted::let_go();
    drop(camera);
    assert!(crafted::closed(handle, NET), "the device is closed");
}

#[test]
fn answers_that_arent_abi_1s_fail_the_device_and_what_cant_fail_answers_its_last() {
    let quick = Duration::from_secs(10);
    let cases = [
        (
            Dev::Status,
            "it answered `camera.config` with 9, which ABI 1 has no status for",
        ),
        (
            Dev::NotJson,
            "it answered `camera.config` with what isn't JSON",
        ),
        (
            Dev::NotConfig,
            "it answered `camera.config` with what isn't its answer",
        ),
    ];
    for (dev, why) in cases {
        let (camera, _) = crafted(dev, quick);
        let events = camera.subscribe();
        let config = camera.config();
        assert_eq!(config, camera.capabilities().default_config());
        let said = error_said(&seen(&events));
        assert!(said.contains(why), "{said}");
        assert!(camera.trigger().unwrap_err().message().contains(why));
    }
}

#[test]
fn an_event_that_isnt_one_is_dropped_and_the_device_goes_on() {
    let (camera, _) = crafted(Dev::Events, Duration::from_secs(10));
    let events = camera.subscribe();
    camera
        .configure(&camera.capabilities().default_config())
        .unwrap();
    assert_eq!(seen(&events), [CameraEvent::Started]);
    camera.trigger().expect("the device goes on");
}

#[test]
#[allow(unsafe_code)]
fn a_failed_devices_events_are_taken_no_more_once_it_has_said_why_and_it_tells_those_after() {
    let side = Arc::new(Side::new(
        "a device".into(),
        Arc::new(ManualClock::default()),
        Emitter::of(Role::Camera).unwrap(),
    ));
    let Emitter::Camera(emitter) = &side.events else {
        unreachable!("a camera's events")
    };
    let events = emitter.subscribe();
    let started = serde_json::to_string(&CameraEvent::Started).unwrap();
    // SAFETY: the side, and so its context, and the text outlive each call.
    let said = |json: &str| unsafe { crate::side::event(side.ctx(), Str::of(json)) };
    assert_eq!(said(&started), Status::OK);
    side.fail(ErrorKind::Hardware, "a test's failure");
    assert_eq!(said(&started), Status::CANCELLED);
    let failure = CameraEvent::Error {
        kind: ErrorKind::Hardware,
        message: "a test's failure".into(),
    };
    assert_eq!(seen(&events), [CameraEvent::Started, failure.clone()]);
    // One who subscribes after, as the server's status may, is told why first.
    let after = emitter.subscribe();
    assert_eq!(said(&started), Status::CANCELLED);
    assert_eq!(seen(&after), [failure]);
}

#[test]
fn a_panic_in_the_hosts_device_function_fails_the_device_not_the_server() {
    let (camera, _) = crafted(Dev::Stamps, Duration::from_secs(10));
    let events = camera.subscribe();
    let config = camera.config();
    PANIC_IN.set(Some("stamp"));
    assert_eq!(
        camera.config(),
        config,
        "what can't fail answers as it last did"
    );
    PANIC_IN.set(None);
    let why = "the host's `stamp` panicked: a test's panic in the host's `stamp`";
    assert_eq!(error_said(&seen(&events)), why);
    assert!(camera.trigger().unwrap_err().message().ends_with(why));
}
