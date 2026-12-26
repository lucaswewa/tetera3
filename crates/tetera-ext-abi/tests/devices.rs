//! The devices fixture's library, loaded as the server loads it (P2.25): the HAL's camera,
//! stage and illumination suites pass on its devices through ABI 1, on a `ManualClock` the
//! test drives, as they pass on the HAL's fakes built in on the same clock; its frames are
//! the host's, on the host's time; a call that panics fails its device alone, saying why; and
//! a camera dropped while it streams stops, and lets go of its sink.
//!
//! The library is built by the gates before the tests: see `libraries.rs`. This test's
//! allocator watches where its large allocations are, so that a test can tell the host's
//! buffers from a library's, which the library's own allocator makes, as `frames.rs`'s does.

mod common;

use common::{about, library};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, Frame, ManualClock, Result, StagePos, SystemClock};
use tetera_ext_api::devices::Setup;
use tetera_ext_api::hal::contract::{self, WAIT, camera::channel_sink};
use tetera_ext_api::hal::fake::{FakeCamera, FakeIllumination, FakeStage, Pace};
use tetera_ext_api::hal::{
    Backlash, Camera, CameraCapabilities, CameraConfig, CameraEvent, Feature, FrameSink,
    Illumination, IlluminationCapabilities, IlluminationEvent, LightState, Stage,
    StageCapabilities, StageEvent, StageReading, Velocity,
};
use tetera_ext_api::ui::Values;
use tetera_ext_api::workflow::{Device, Devices};
use tetera_ext_api::{Provides, Registrar};

/// The fixture's extension.
const DEVICES: &str = "org.example.devices";

/// The system's allocator, which also keeps where each of its live allocations of
/// [`WATCHED`] bytes or more is.
struct Watching;

#[global_allocator]
static ALLOCATOR: Watching = Watching;

/// Allocations this large are watched: frames', not the many small ones.
const WATCHED: usize = 64 << 10;

/// Where the live watched allocations start, 0 for a free slot, and how long each is.
static LIVE: [(AtomicUsize, AtomicUsize); 256] =
    [const { (AtomicUsize::new(0), AtomicUsize::new(0)) }; 256];

/// Notes that an allocation of `size` bytes starts at `at`, if it is watched.
fn watch(at: *mut u8, size: usize) {
    if at.is_null() || size < WATCHED {
        return;
    }
    let at = at as usize;
    let free = |(start, len): &(AtomicUsize, AtomicUsize)| {
        let taken = start.compare_exchange(0, at, Ordering::AcqRel, Ordering::Relaxed);
        taken.is_ok() && {
            len.store(size, Ordering::Release);
            true
        }
    };
    // Full, it misses one: a test then fails, never passes, for it.
    let _ = LIVE.iter().any(free);
}

/// Notes that the allocation of `size` bytes at `at` is freed.
fn unwatch(at: *mut u8, size: usize) {
    if size < WATCHED {
        return;
    }
    let at = at as usize;
    let freed = |(start, _): &(AtomicUsize, AtomicUsize)| {
        (start.compare_exchange(at, 0, Ordering::AcqRel, Ordering::Relaxed)).is_ok()
    };
    let _ = LIVE.iter().any(freed);
}

/// Whether `at` is within a live allocation of this test's of [`WATCHED`] bytes or more: the
/// host's. A library's allocations are its own allocator's, which this one never sees.
fn the_hosts(at: *const u8) -> bool {
    let at = at as usize;
    LIVE.iter().any(|(start, len)| {
        let start = start.load(Ordering::Acquire);
        start != 0 && (start..start + len.load(Ordering::Acquire)).contains(&at)
    })
}

// SAFETY: each function is the system allocator's, called as it was; watching notes
// addresses alone, and allocates nothing.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as the caller ensures for this allocator.
        let at = unsafe { System.alloc(layout) };
        watch(at, layout.size());
        at
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as the caller ensures for this allocator.
        let at = unsafe { System.alloc_zeroed(layout) };
        watch(at, layout.size());
        at
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        unwatch(at, layout.size());
        // SAFETY: as the caller ensures: `at` is this allocator's, of `layout`.
        unsafe { System.dealloc(at, layout) };
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: as the caller ensures: `at` is this allocator's, of `layout`.
        let moved = unsafe { System.realloc(at, layout, size) };
        if !moved.is_null() {
            unwatch(at, layout.size());
            watch(moved, size);
        }
        moved
    }
}

#[test]
fn the_test_allocator_watches_its_large_allocations_while_they_live() {
    let frame = vec![0_u8; WATCHED];
    assert!(the_hosts(frame.as_ptr()));
    assert!(the_hosts(frame[WATCHED - 1..].as_ptr()), "all of it");
    let small = Box::new([0_u8; 64]);
    assert!(!the_hosts(small.as_ptr()), "a small one isn't watched");
    let at = frame.as_ptr();
    drop(frame);
    assert!(!the_hosts(at), "freed");
}

/// The kinds its library registers, as its manifest provides them.
const KINDS: [&str; 4] = [
    "example-camera",
    "example-light",
    "example-panics",
    "example-stage",
];

/// The fixture's library, loaded and checked as the server loads a package's, and installed.
fn loaded() -> Registrar {
    let path = library("ext-fixture-devices");
    let mut library = tetera_ext_abi::load(about(DEVICES), &path).unwrap();
    let provides = Provides {
        devices: KINDS.map(str::to_owned).to_vec(),
        ..Provides::default()
    };
    library.check(&provides).unwrap();
    library.permit(&[]);
    let mut registrar = Registrar::new();
    registrar.install(&library).unwrap();
    registrar
}

/// A device of `kind`, of `registrar`'s, on `clock`, with its settings' defaults.
fn made(registrar: &Registrar, kind: &str, clock: &ManualClock) -> Device {
    let setup = Setup {
        clock: Arc::new(clock.clone()),
        settings: Values::new(),
        devices: &Devices::new(),
    };
    registrar.devices().create(kind, &setup).unwrap()
}

/// A `ManualClock`, driven at the system's pace by a thread of the test's while this lasts:
/// so that the suites, whose nets are the system's time, run on it.
struct Paced {
    clock: ManualClock,
    stop: Cancel,
    thread: Option<JoinHandle<()>>,
}

impl Paced {
    fn new() -> Self {
        let (clock, stop) = (ManualClock::default(), Cancel::new());
        let (driven, until) = (clock.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let system = SystemClock::new();
            let mut last = system.now();
            while system.wait_for(Duration::from_millis(1), &until).is_ok() {
                let now = system.now();
                driven.advance(now.saturating_since(last));
                last = now;
            }
        });
        Self {
            clock,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Paced {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(thread) = self.thread.take() {
            thread.join().expect("the clock's driver");
        }
    }
}

/// A device the suites take as their own: a library's, which the registry gives shared.
struct Held<T: ?Sized>(Arc<T>);

impl Camera for Held<dyn Camera> {
    fn capabilities(&self) -> CameraCapabilities {
        self.0.capabilities()
    }
    fn config(&self) -> CameraConfig {
        self.0.config()
    }
    fn configure(&self, config: &CameraConfig) -> Result<()> {
        self.0.configure(config)
    }
    fn start(&self, sink: Arc<dyn FrameSink>) -> Result<()> {
        self.0.start(sink)
    }
    fn stop(&self) -> Result<()> {
        self.0.stop()
    }
    fn is_streaming(&self) -> bool {
        self.0.is_streaming()
    }
    fn snap(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
        self.0.snap(timeout, cancel)
    }
    fn trigger(&self) -> Result<()> {
        self.0.trigger()
    }
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<CameraConfig> {
        self.0.wait(timeout, cancel)
    }
    fn features(&self) -> Vec<Feature> {
        self.0.features()
    }
    fn feature(&self, name: &str) -> Result<serde_json::Value> {
        self.0.feature(name)
    }
    fn set_feature(&self, name: &str, value: &serde_json::Value) -> Result<()> {
        self.0.set_feature(name, value)
    }
    fn subscribe(&self) -> Receiver<CameraEvent> {
        self.0.subscribe()
    }
}

impl Stage for Held<dyn Stage> {
    fn capabilities(&self) -> StageCapabilities {
        self.0.capabilities()
    }
    fn reading(&self) -> Result<StageReading> {
        self.0.reading()
    }
    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        self.0.move_to(target, speed)
    }
    fn move_by(&self, delta: StagePos, speed: Option<f64>) -> Result<()> {
        self.0.move_by(delta, speed)
    }
    fn jog(&self, velocity: Velocity) -> Result<()> {
        self.0.jog(velocity)
    }
    fn stop_jog(&self) -> Result<()> {
        self.0.stop_jog()
    }
    fn halt(&self) -> Result<()> {
        self.0.halt()
    }
    fn home(&self) -> Result<()> {
        self.0.home()
    }
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        self.0.wait(timeout, cancel)
    }
    fn backlash(&self) -> Backlash {
        self.0.backlash()
    }
    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        self.0.set_backlash(backlash)
    }
    fn subscribe(&self) -> Receiver<StageEvent> {
        self.0.subscribe()
    }
}

impl Illumination for Held<dyn Illumination> {
    fn capabilities(&self) -> IlluminationCapabilities {
        self.0.capabilities()
    }
    fn state(&self, channel: &str) -> Result<LightState> {
        self.0.state(channel)
    }
    fn set(&self, channel: &str, state: LightState) -> Result<()> {
        self.0.set(channel, state)
    }
    fn on(&self, channel: &str) -> Result<()> {
        self.0.on(channel)
    }
    fn off(&self, channel: &str) -> Result<()> {
        self.0.off(channel)
    }
    fn set_level(&self, channel: &str, level: f64) -> Result<()> {
        self.0.set_level(channel, level)
    }
    fn flash(&self, channel: &str, level: f64, duration: Duration) -> Result<()> {
        self.0.flash(channel, level, duration)
    }
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<Vec<LightState>> {
        self.0.wait(timeout, cancel)
    }
    fn subscribe(&self) -> Receiver<IlluminationEvent> {
        self.0.subscribe()
    }
}

fn camera(device: Device) -> Arc<dyn Camera> {
    match device {
        Device::Camera(camera) => camera,
        _ => panic!("a camera"),
    }
}

#[test]
fn the_hals_suites_pass_on_the_libraries_devices_through_the_abi_on_a_manual_clock() {
    let registrar = loaded();
    let paced = Paced::new();
    let clock = &paced.clock;
    contract::camera::all(
        &|| Box::new(Held(camera(made(&registrar, "example-camera", clock)))),
        WAIT,
    );
    contract::stage::all(
        &|| match made(&registrar, "example-stage", clock) {
            Device::Stage(stage) => Box::new(Held(stage)),
            _ => panic!("a stage"),
        },
        WAIT,
    );
    contract::illumination::all(
        &|| match made(&registrar, "example-light", clock) {
            Device::Illumination(light) => Box::new(Held(light)),
            _ => panic!("a light"),
        },
        WAIT,
    );
}

#[test]
fn the_hals_suites_pass_on_its_fakes_built_in_on_the_same_clock() {
    let paced = Paced::new();
    let clock: Arc<dyn Clock> = Arc::new(paced.clock.clone());
    contract::camera::all(&|| Box::new(FakeCamera::new(clock.clone(), 30.0)), WAIT);
    contract::stage::all(
        &|| Box::new(FakeStage::new(clock.clone(), Pace::Timed)),
        WAIT,
    );
    contract::illumination::all(&|| Box::new(FakeIllumination::new(clock.clone())), WAIT);
}

#[test]
fn a_librarys_frame_is_the_hosts_on_the_hosts_time() {
    let registrar = loaded();
    let clock = ManualClock::default();
    clock.advance(Duration::from_secs(60));
    let camera = camera(made(&registrar, "example-camera", &clock));
    let exposure = camera.config().exposure;
    let start = clock.now();
    let frame = std::thread::scope(|scope| {
        let snap = scope.spawn(|| camera.snap(WAIT, &Cancel::new()));
        assert!(
            clock.wait_for_waiters(1, WAIT),
            "the snap waits on the clock"
        );
        clock.advance(exposure);
        snap.join().unwrap().unwrap()
    });
    let meta = frame.meta();
    assert_eq!(meta.exposure_start.mono, start);
    assert_eq!(meta.exposure_start.utc, clock.stamp().utc_at(start));
    assert_eq!(meta.exposure_end, start.saturating_add(exposure));
    let layout = camera.capabilities().layout(&camera.config()).unwrap();
    assert_eq!(
        (*frame.layout(), frame.data().len()),
        (layout, layout.bytes())
    );
    assert!(frame.data().len() >= WATCHED, "a frame is watched");
    assert!(
        the_hosts(frame.data().as_ptr()),
        "its samples are in a buffer the host made"
    );
}

#[test]
fn a_call_that_panics_fails_its_device_alone_saying_why() {
    let registrar = loaded();
    let clock = ManualClock::default();
    let panics = camera(made(&registrar, "example-panics", &clock));
    let events = panics.subscribe();
    let (sink, _frames) = channel_sink();
    let e = panics.start(sink.clone()).unwrap_err();
    let why = "its `camera.start` panicked: the example camera panics in `start`, on purpose";
    assert_eq!(
        e.message(),
        format!("the device `example-panics` of extension `{DEVICES}` failed: {why}")
    );
    assert_eq!(e.kind(), ErrorKind::Internal);
    let said: Vec<CameraEvent> = events.try_iter().collect();
    assert!(
        said.contains(&CameraEvent::Error {
            kind: ErrorKind::Internal,
            message: why.into()
        }),
        "{said:?}"
    );
    assert_eq!(
        Arc::strong_count(&sink),
        1,
        "the failed stream's sink let go of"
    );
    // From then on it is refused, saying why, and what can't fail answers its last.
    let refused = panics.trigger().unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Hardware);
    assert!(refused.message().ends_with(why), "{refused}");
    assert_eq!(panics.config(), panics.capabilities().default_config());
    // The library's other devices go on.
    let camera = camera(made(&registrar, "example-camera", &clock));
    camera.configure(&camera.config()).unwrap();
}

#[test]
fn a_camera_dropped_while_it_streams_stops_and_lets_go_of_its_sink() {
    let registrar = loaded();
    let paced = Paced::new();
    let camera = camera(made(&registrar, "example-camera", &paced.clock));
    let events = camera.subscribe();
    let (sink, frames) = channel_sink();
    camera.start(sink.clone()).unwrap();
    for _ in 0..3 {
        let frame = frames.recv_timeout(WAIT).expect("a frame while it streams");
        assert!(
            the_hosts(frame.data().as_ptr()),
            "a streamed frame is the host's"
        );
    }
    drop(camera);
    assert_eq!(
        Arc::strong_count(&sink),
        1,
        "once it is dropped, neither side holds its sink"
    );
    let said: Vec<CameraEvent> = events.try_iter().collect();
    assert_eq!(said.first(), Some(&CameraEvent::Started), "{said:?}");
    assert_eq!(said.last(), Some(&CameraEvent::Stopped), "{said:?}");
}
