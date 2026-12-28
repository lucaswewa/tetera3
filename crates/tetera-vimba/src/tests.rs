//! The crate's code on the fake of VmbC ([`crate::fake`]), over `tetera-genicam`'s fake
//! cameras: the HAL's camera suite through VmbC's functions, on the cameras the simulator
//! has and on those it lacks (R10); a camera VmbC says has gone, and a stream that fails,
//! each opened again; frames lost; the session; the discovery event's listeners; the
//! features by their types; and a grab's frames, as VmbC takes and gives them back.

use crate::api::{NOT_FOUND, NOT_IMPLEMENTED};
use crate::fake::{IO, OTHER, Rig};
use crate::{NANOSECONDS, VimbaX};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_core::{Clock, ErrorKind, Frame, ManualClock, MonoTime, SystemClock};
use tetera_genicam::fake::{FakeSdk, Fault, Shape};
use tetera_genicam::{
    Delivery, FeatureInfo, FeatureType, FeatureValue, GenicamCamera, GenicamSdk, Lost, Settings,
    pixels,
};
use tetera_hal::contract::camera::channel_sink;
use tetera_hal::contract::{WAIT, camera};
use tetera_hal::{Camera, CameraEvent, DropReason};
use tetera_testkit::wait::until_blocking;

fn suite(shape: Shape) {
    suite_with(shape, NOT_FOUND);
}

/// The HAL's suite on a fake camera of `shape`, VmbC giving `absent` for the features it
/// hasn't.
fn suite_with(shape: Shape, absent: i32) {
    let rig = Rig::new();
    rig.absent_as(absent);
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let make = || -> Box<dyn Camera> {
        let fake = FakeSdk::new(clock.clone(), shape);
        rig.plug(&fake);
        let camera = GenicamCamera::open(rig.sdk(), Some(fake.serial()), clock.clone());
        Box::new(camera.expect("the fake camera opens through VmbC"))
    };
    camera::all(&make, WAIT);
}

#[test]
fn a_camera_shaped_as_the_simulators_is_a_camera_through_vmbc() {
    suite(Shape::Vimba);
}

#[test]
fn a_camera_with_gain_binning_and_automatic_settings_is_a_camera_through_vmbc() {
    suite(Shape::Full);
}

#[test]
fn an_older_gige_vision_camera_is_a_camera_through_vmbc() {
    suite(Shape::Old);
}

/// A real camera's description declares features its model lacks, and VmbC gives
/// `NotImplemented` for each, where the simulator gives `NotFound` for a name it hasn't:
/// the Alvium 1800 U-507m, a mono camera, did for its `BalanceWhiteAuto` (P2.26).
#[test]
fn a_feature_vmbc_says_isnt_implemented_is_one_the_camera_hasnt() {
    suite_with(Shape::Vimba, NOT_IMPLEMENTED);
    let rig = Rig::new();
    rig.absent_as(NOT_IMPLEMENTED);
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let fake = FakeSdk::new(clock.clone(), Shape::Vimba);
    rig.plug(&fake);
    let info = (rig.sdk().cameras().unwrap().into_iter())
        .find(|c| c.serial == fake.serial())
        .expect("listed");
    let device = rig.sdk().open(&info, Lost::new(|_| {})).expect("it opens");
    assert_eq!(device.feature("BalanceWhiteAuto").unwrap(), None);
    let read = device.get("BalanceWhiteAuto").unwrap_err();
    assert_eq!(read.kind(), ErrorKind::NotFound, "{read}");
}

/// A fake camera through VmbC, opened by the core, on a clock the test moves.
struct Cam {
    clock: Arc<ManualClock>,
    fake: FakeSdk,
    camera: GenicamCamera,
    events: Receiver<CameraEvent>,
    /// When the stream's next frame comes, and the time between its frames.
    next: Mutex<(MonoTime, Duration)>,
}

fn cam(rig: &Rig, shape: Shape) -> Cam {
    let clock = Arc::new(ManualClock::default());
    let fake = FakeSdk::new(clock.clone(), shape);
    rig.plug(&fake);
    let camera = GenicamCamera::open(rig.sdk(), Some(fake.serial()), clock.clone());
    let camera = camera.expect("it opens");
    let events = camera.subscribe();
    Cam {
        clock,
        fake,
        camera,
        events,
        next: Mutex::new((MonoTime::ZERO, Duration::ZERO)),
    }
}

impl Cam {
    /// Streams into a channel; the first frame is due as the fake says.
    fn stream(&self) -> Receiver<Frame> {
        let (sink, frames) = channel_sink();
        self.camera.start(sink).expect("it streams");
        self.started();
        frames
    }

    /// The stream started again, now.
    fn started(&self) {
        let first = self.clock.now().saturating_add(self.fake.latency());
        *self.next.lock().unwrap() = (first, self.fake.frame_time());
    }

    /// Moves the clock to the next frame's time once `waiters` wait on it, as the stream
    /// and the keeper do.
    fn tick(&self, waiters: usize) {
        assert!(
            self.clock.wait_for_waiters(waiters, WAIT),
            "{waiters} wait on the clock"
        );
        let mut next = self.next.lock().unwrap();
        self.clock.advance_to(next.0);
        next.0 = next.0.saturating_add(next.1);
    }

    /// The stream's next frame, the clock moved on to it.
    fn frame(&self, frames: &Receiver<Frame>) -> Frame {
        self.tick(2);
        frames.recv_timeout(WAIT).expect("a frame")
    }

    /// The first event `pick` takes, the others before it passed over.
    fn until<T>(&self, mut pick: impl FnMut(&CameraEvent) -> Option<T>) -> T {
        loop {
            let event = self.events.recv_timeout(WAIT).expect("an event");
            if let Some(found) = pick(&event) {
                return found;
            }
        }
    }
}

fn disconnected(event: &CameraEvent) -> Option<(MonoTime, String)> {
    match event {
        CameraEvent::Disconnected { at, message } => Some((at.mono, message.clone())),
        _ => None,
    }
}

fn reconnected(event: &CameraEvent) -> Option<MonoTime> {
    match event {
        CameraEvent::Reconnected { at } => Some(at.mono),
        _ => None,
    }
}

fn dropped(event: &CameraEvent) -> Option<(u64, DropReason)> {
    match event {
        CameraEvent::Dropped { count, reason } => Some((*count, *reason)),
        _ => None,
    }
}

#[test]
fn a_camera_vimba_x_says_is_missing_is_disconnected_at_once_and_opened_again() {
    let retry = Settings::default().retry_every;
    let rig = Rig::new();
    let cam = cam(&rig, Shape::Vimba);
    assert_eq!(rig.listened(), (true, 1), "VmbC's event is listened for");
    let frames = cam.stream();
    cam.frame(&frames);
    cam.fake.fault(Fault::Unplug { said: true });
    let (at, why) = cam.until(disconnected);
    assert_eq!(at, cam.clock.now(), "at once, as VmbC says it");
    let id = &cam.fake.info().id;
    assert!(
        why.contains(&format!("Vimba X says the camera {id} is missing")),
        "{why}"
    );
    assert!(rig.calls().contains(&format!("event Missing {id}")));
    // Looked for at once, then every `retry_every`: back once it answers.
    assert!(cam.clock.wait_for_waiters(1, WAIT), "the keeper waits");
    cam.fake.fault(Fault::Replug);
    cam.clock.advance_to(at.saturating_add(retry));
    assert_eq!(cam.until(reconnected), at.saturating_add(retry));
    assert_eq!(
        rig.listened(),
        (true, 2),
        "listened for again as it opens again"
    );
    cam.started();
    cam.frame(&frames);
    cam.camera.stop().expect("it stops");
    drop(cam);
    assert_eq!(rig.listened(), (false, 2), "and let go as it closes");
    let calls = rig.calls();
    let closes = calls
        .iter()
        .filter(|c| c.starts_with("VmbCameraClose"))
        .count();
    assert_eq!(closes, 2, "{calls:?}");
}

#[test]
fn a_camera_vimba_x_cant_reach_is_disconnected_and_news_of_another_is_its_own() {
    let rig = Rig::new();
    let (one, two) = (cam(&rig, Shape::Vimba), cam(&rig, Shape::Full));
    assert_eq!(rig.listened(), (true, 1), "one registration for both");
    rig.raise(&two.fake.info().id, "Detected");
    rig.raise(&two.fake.info().id, "Reachable");
    rig.raise("DEV_Elsewhere", "Missing");
    rig.raise(&one.fake.info().id, "Unreachable");
    let (_, why) = one.until(disconnected);
    let id = &one.fake.info().id;
    assert!(
        why.contains(&format!("Vimba X says the camera {id} can't be reached")),
        "{why}"
    );
    assert!(
        !two.events.try_iter().any(|e| disconnected(&e).is_some()),
        "news of a camera there, or of another, isn't a loss"
    );
    drop(one);
    assert_eq!(rig.listened(), (true, 1), "the other still listens");
    drop(two);
    assert_eq!(rig.listened(), (false, 1));
}

#[test]
fn a_stream_that_fails_says_so_and_is_opened_again() {
    let rig = Rig::new();
    let cam = cam(&rig, Shape::Vimba);
    let frames = cam.stream();
    cam.frame(&frames);
    cam.fake.fault(Fault::FailStream);
    let (_, why) = cam.until(disconnected);
    assert!(why.contains("Vimba X's stream can't go on"), "{why}");
    assert!(
        why.contains("VmbCaptureFrameQueue failed with error -20"),
        "{why}"
    );
    assert_eq!(cam.until(reconnected), cam.clock.now());
    cam.started();
    cam.frame(&frames);
    cam.camera.stop().expect("it stops");
}

#[test]
fn frames_vmbc_numbers_past_are_missed_and_numbered_as_sent() {
    let rig = Rig::new();
    let cam = cam(&rig, Shape::Vimba);
    let frames = cam.stream();
    let first = cam.frame(&frames).meta().seq;
    cam.fake.fault(Fault::SkipIds(2));
    let frame = cam.frame(&frames);
    assert_eq!(cam.until(dropped), (2, DropReason::Missed));
    assert_eq!(
        (frame.meta().seq, frame.meta().dropped_before),
        (first + 3, 2)
    );
    cam.camera.stop().expect("it stops");
}

#[test]
fn frames_vmbc_hands_incomplete_or_the_wrong_size_are_lost_and_said() {
    for (fault, reason) in [
        (Fault::Incomplete(1), DropReason::Broken),
        (Fault::Malformed(1), DropReason::Malformed),
    ] {
        let rig = Rig::new();
        let cam = cam(&rig, Shape::Old);
        let frames = cam.stream();
        let first = cam.frame(&frames).meta().seq;
        cam.fake.fault(fault);
        cam.tick(2);
        assert_eq!(cam.until(dropped), (1, reason));
        let next = cam.frame(&frames);
        assert_eq!(
            (next.meta().seq, next.meta().dropped_before),
            (first + 2, 1)
        );
        cam.camera.stop().expect("it stops");
    }
}

/// A fake camera of `shape`, listed, and the clock it runs on.
fn listed(rig: &Rig, shape: Shape) -> (FakeSdk, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::default());
    let fake = FakeSdk::new(clock.clone(), shape);
    rig.plug(&fake);
    (fake, clock)
}

/// The camera `fake` as VmbC lists it.
fn info(sdk: &dyn GenicamSdk, fake: &FakeSdk) -> tetera_genicam::CameraInfo {
    let cameras = sdk.cameras().expect("listed");
    let found = cameras.into_iter().find(|c| c.serial == fake.serial());
    found.expect("the fake camera is listed")
}

fn nothing() -> Lost {
    Lost::new(|_| {})
}

#[test]
fn the_cameras_are_listed_with_their_transport_layer_and_a_second_open_is_in_use() {
    let rig = Rig::new();
    let (fake, clock) = listed(&rig, Shape::Vimba);
    let sdk = rig.sdk();
    assert_eq!(sdk.name(), "Vimba X");
    let camera = info(&*sdk, &fake);
    assert_eq!(camera.id, fake.info().id);
    assert_eq!(camera.model, fake.info().model);
    assert_eq!(
        (camera.vendor.as_str(), camera.transport.as_str()),
        ("", "AVT Camera Simulator TL"),
        "VmbC's list names no maker"
    );
    let first = sdk.open(&camera, nothing()).expect("it opens");
    let second = sdk.open(&camera, nothing()).err().expect("VmbC refuses it");
    assert_eq!(second.kind(), ErrorKind::Busy);
    assert_eq!(
        second.message(),
        "Vimba X's VmbCameraOpen failed with error -27 (0xffffffe5): InUse"
    );
    drop(first);
    let again = sdk
        .open(&camera, nothing())
        .expect("let go, it opens again");
    drop(again);
    // Through the core, a camera this process holds is busy before VmbC is asked.
    let held = GenicamCamera::open(rig.sdk(), Some(fake.serial()), clock.clone()).unwrap();
    let opens = rig.calls().len();
    let busy = GenicamCamera::open(rig.sdk(), Some(fake.serial()), clock.clone());
    assert_eq!(busy.expect_err("busy").kind(), ErrorKind::Busy);
    let asked = rig.calls()[opens..]
        .iter()
        .any(|c| c.starts_with("VmbCameraOpen"));
    assert!(!asked, "VmbC isn't asked");
    drop(held);
    assert_eq!(rig.open(), 0);
}

#[test]
fn vimba_x_starts_once_a_process_and_stops_with_its_last_holder() {
    let mut rig = Rig::new();
    let simulator = Path::new(r"C:\Fake\Vimba X\cti\VimbaCameraSimulatorTL.cti");
    assert_eq!(rig.started(), (1, vec![None]));
    let again = rig.vimba.start(None).expect("the same, shared");
    assert!(Arc::ptr_eq(&again, rig.session()));
    let other = rig
        .vimba
        .start(Some(simulator))
        .expect_err("started already");
    assert_eq!(other.kind(), ErrorKind::Busy);
    assert!(other.message().contains("starts once a process"), "{other}");
    let elsewhere = VimbaX::fake(
        crate::fake::functions(),
        PathBuf::from(r"D:\Other\VmbC.dll"),
    );
    assert_eq!(elsewhere.start(None).unwrap_err().kind(), ErrorKind::Busy);
    assert_eq!(rig.started().0, 1, "started once");
    drop(again);
    rig.let_go();
    assert_eq!(rig.started().0, 0, "stopped with its last holder");
    let session = rig.vimba.start(Some(simulator)).expect("started anew");
    assert_eq!(session.transport(), Some(simulator));
    let (started, with) = rig.started();
    assert_eq!(started, 1);
    assert_eq!(with[1].as_deref(), simulator.to_str());
    assert_eq!(session.transports().unwrap().len(), 1);
    let found = session.simulator().expect("the simulator is loaded");
    assert_eq!(found.name, "AVT Camera Simulator TL");
    let version = rig.vimba.version().expect("a version");
    assert_eq!((version.api.as_str(), version.file), ("1.3.2", None));
    assert_eq!(rig.vimba.home(), PathBuf::from(r"C:\Fake\Vimba X"));
}

#[test]
fn vimba_x_starts_again_only_once_its_last_session_has_shut_down() {
    let mut rig = Rig::new();
    let go_on = rig.hold_shutdown();
    let session = rig.session().clone();
    rig.let_go();
    let stopping = std::thread::spawn(move || drop(session));
    let called = |what: &str| rig.calls().iter().any(|c| c == what);
    let held = until_blocking("VmbShutdown held", WAIT, || {
        called("VmbShutdown held").then_some(())
    });
    held.unwrap();
    // A start meanwhile finds no session, and waits for VmbC to have stopped.
    let vimba = rig.vimba.clone();
    let starting = std::thread::spawn(move || vimba.start(None).map(drop));
    let waits = until_blocking("the start waits", WAIT, || {
        let started = rig.started().1.len();
        (called("VmbStartup waits for VmbShutdown") || started > 1).then_some(())
    });
    waits.unwrap();
    go_on.send(()).unwrap();
    stopping.join().unwrap();
    starting.join().unwrap().expect("started again");
    let calls = rig.calls();
    let stopped = calls.iter().position(|c| c == "VmbShutdown");
    let started = calls.iter().rposition(|c| c == "VmbStartup");
    assert!(stopped < started, "stopped, then started: {calls:?}");
}

/// What a feature should read as through VmbC, from what the camera says of it: VmbC
/// names every feature, and has no text for what isn't a number, a choice, a flag, a
/// command or text.
fn through_vmbc(info: FeatureInfo) -> FeatureInfo {
    let label = info.label.or_else(|| Some(info.name.clone()));
    let kind = match info.kind {
        FeatureType::Other(_) => FeatureType::Other("raw data".into()),
        kind => kind,
    };
    FeatureInfo {
        label,
        kind,
        ..info
    }
}

#[test]
fn every_feature_reads_through_vmbc_as_the_camera_describes_it() {
    for shape in [Shape::Full, Shape::Vimba, Shape::Old] {
        let rig = Rig::new();
        let (fake, clock) = listed(&rig, shape);
        // The same camera's twin, opened directly, as the camera describes itself.
        let twin = FakeSdk::new(clock, shape);
        let direct = twin.open(twin.info(), nothing()).unwrap();
        let sdk = rig.sdk();
        let device = sdk.open(&info(&*sdk, &fake), nothing()).unwrap();
        let names = device.names().unwrap();
        assert_eq!(
            names,
            direct.names().unwrap(),
            "in order, categories left out"
        );
        for name in &names {
            let read = device.feature(name).unwrap();
            let expected = direct.feature(name).unwrap().map(through_vmbc);
            assert_eq!(read, expected, "{name} on {shape:?}");
        }
        assert_eq!(device.feature("Nothing").unwrap(), None);
        let tick = (shape != Shape::Old).then_some(NANOSECONDS);
        assert_eq!(
            device.tick_hz(),
            tick,
            "{shape:?}'s own tick, if it says it"
        );
    }
}

#[test]
fn features_are_read_and_written_by_their_types() {
    let rig = Rig::new();
    let (fake, _clock) = listed(&rig, Shape::Full);
    let sdk = rig.sdk();
    let device = sdk.open(&info(&*sdk, &fake), nothing()).unwrap();
    use FeatureValue::{Boolean, Enumeration, Float, Integer, Text};
    for (name, value) in [
        ("DigitalShift", Integer(3)),
        ("Gamma", Float(2.5)),
        ("TestPattern", Enumeration("GreyDiagonalSawtooth8".into())),
        ("LineInverter", Boolean(true)),
        ("ImageFilename", Text("bench 2.png".into())),
    ] {
        device.set(name, &value).expect(name);
        assert_eq!(device.get(name).expect(name), value, "{name}");
        assert_eq!(fake.value(name), Some(value), "{name}, on the camera");
    }
    device
        .set("Gamma", &Integer(2))
        .expect("a float takes a whole number");
    assert_eq!(device.get("Gamma").unwrap(), Float(2.0));
    device.execute("TriggerSoftware").expect("a command runs");
    // What the camera keeps through its power is never set, nor written by a command, and
    // the camera is left alone.
    fake.take_writes();
    let kept = device
        .set("DeviceUserID", &Text("bench 2".into()))
        .unwrap_err();
    assert_eq!(
        (kept.kind(), kept.message()),
        (
            ErrorKind::InvalidArgument,
            "DeviceUserID is kept by the camera through its power, so Tetera doesn't set it"
        )
    );
    let save = device.execute("UserSetSave").unwrap_err();
    assert_eq!(
        (save.kind(), save.message()),
        (
            ErrorKind::InvalidArgument,
            "UserSetSave writes what the camera keeps through its power, so Tetera doesn't run it"
        )
    );
    assert!(fake.take_writes().is_empty(), "nothing reached the camera");
    assert_eq!(fake.value("DeviceUserID"), Some(Text(String::new())));
    let wrong = device.set("DigitalShift", &Text("3".into())).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        wrong.message(),
        "DigitalShift is an integer, and can't be set to \"3\""
    );
    let command = device.get("UserSetSave").unwrap_err();
    assert_eq!(
        (command.kind(), command.message()),
        (
            ErrorKind::InvalidArgument,
            "UserSetSave is a command, which has no value to read"
        )
    );
    assert_eq!(
        device.get("Nothing").unwrap_err().kind(),
        ErrorKind::NotFound
    );
    let refused = device.set("DigitalShift", &Integer(9)).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Hardware);
    assert!(
        refused
            .message()
            .contains("VmbFeatureIntSet failed with error -11"),
        "{refused}"
    );
    let read_only = device.set("DeviceTemperature", &Float(20.0)).unwrap_err();
    assert!(read_only.message().contains("InvalidAccess"), "{read_only}");
}

/// A frame delivered: its width, height, ID, whether it came whole, and its bytes.
type Lent = (u32, u32, Option<u64>, bool, usize);

/// What a grab delivered, and whether its deliverer has gone.
#[derive(Default)]
struct Delivered {
    frames: Mutex<Vec<Lent>>,
    failures: Mutex<Vec<String>>,
    gone: AtomicBool,
}

/// Records into `delivered`, saying it has gone as it drops.
struct Recorder(Arc<Delivered>);

impl Drop for Recorder {
    fn drop(&mut self) {
        self.0.gone.store(true, Ordering::Release);
    }
}

fn recorder() -> (tetera_genicam::Deliver, Arc<Delivered>) {
    let delivered = Arc::new(Delivered::default());
    let recorder = Recorder(delivered.clone());
    let deliver: tetera_genicam::Deliver = Box::new(move |delivery: Delivery<'_>| match delivery {
        Delivery::Frame(g) => (recorder.0.frames.lock().unwrap()).push((
            g.width,
            g.height,
            g.frame_id,
            g.complete,
            g.data.len(),
        )),
        Delivery::Failed(e) => recorder.0.failures.lock().unwrap().push(e.to_string()),
    });
    (deliver, delivered)
}

/// Moves `clock` on by `step` once the grab's thread waits on it, for each of `frames`,
/// and waits for it to wait again: each frame has been handed on by then.
fn run(clock: &ManualClock, step: Duration, frames: usize) {
    for _ in 0..frames {
        assert!(clock.wait_for_waiters(1, WAIT), "the grab waits");
        clock.advance(step);
    }
    assert!(clock.wait_for_waiters(1, WAIT), "the grab waits again");
}

#[test]
fn a_grab_lends_each_frame_and_queues_it_again_then_lets_every_frame_go() {
    use FeatureValue::{Enumeration, Integer};
    let rig = Rig::new();
    let (fake, clock) = listed(&rig, Shape::Vimba);
    let sdk = rig.sdk();
    let id = fake.info().id.clone();
    let device = sdk.open(&info(&*sdk, &fake), nothing()).unwrap();
    let (deliver, delivered) = recorder();
    let grab = device.grab(3, deliver).expect("it grabs");
    assert_eq!(rig.frames(&id), Some((3, 3)), "announced and queued");
    run(&clock, fake.latency(), 1);
    run(&clock, fake.frame_time(), 2);
    let frames = delivered.frames.lock().unwrap().clone();
    let (width, height) = match (device.get("Width"), device.get("Height")) {
        (Ok(Integer(w)), Ok(Integer(h))) => (w as u32, h as u32),
        other => panic!("a size: {other:?}"),
    };
    let format = match device.get("PixelFormat").unwrap() {
        Enumeration(name) => pixels::by_name(&name).expect("a format").code,
        other => panic!("a format: {other:?}"),
    };
    let size = pixels::row_bytes(format, width) * height as usize;
    let ids: Vec<Option<u64>> = frames.iter().map(|f| f.2).collect();
    assert_eq!(frames.len(), 3, "{frames:?}");
    assert!(
        ids.windows(2).all(|w| w[1] == w[0].map(|i| i + 1)),
        "{ids:?}"
    );
    for frame in &frames {
        assert_eq!(
            (frame.0, frame.1, frame.3, frame.4),
            (width, height, true, size)
        );
    }
    assert_eq!(rig.frames(&id), Some((3, 3)), "each queued again");
    grab.stop().expect("it stops");
    assert!(
        delivered.gone.load(Ordering::Acquire),
        "its deliverer dropped"
    );
    assert_eq!(rig.frames(&id), Some((0, 0)), "every frame revoked");
    assert!(delivered.failures.lock().unwrap().is_empty());
}

#[test]
fn a_frame_that_cant_be_queued_again_fails_the_grab_once_and_nothing_more_comes() {
    let rig = Rig::new();
    let (fake, clock) = listed(&rig, Shape::Vimba);
    let sdk = rig.sdk();
    let id = fake.info().id.clone();
    let device = sdk.open(&info(&*sdk, &fake), nothing()).unwrap();
    let (deliver, delivered) = recorder();
    let grab = device.grab(3, deliver).expect("it grabs");
    rig.fail("VmbCaptureFrameQueue", OTHER);
    run(&clock, fake.latency(), 1);
    run(&clock, fake.frame_time(), 2);
    assert_eq!(
        delivered.frames.lock().unwrap().len(),
        1,
        "one frame, then none"
    );
    let failures = delivered.failures.lock().unwrap().clone();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("Vimba X's stream can't go on")
            && failures[0].contains("VmbCaptureFrameQueue failed with error -13"),
        "{failures:?}"
    );
    assert_eq!(
        rig.frames(&id),
        Some((3, 0)),
        "the frames VmbC handed on aren't queued"
    );
    grab.stop().expect("it stops");
    assert!(delivered.gone.load(Ordering::Acquire));
}

#[test]
fn a_grab_vmbc_refuses_to_start_is_undone_and_one_it_wont_end_is_left_to_it() {
    let rig = Rig::new();
    let (fake, clock) = listed(&rig, Shape::Vimba);
    let sdk = rig.sdk();
    let id = fake.info().id.clone();
    let device = sdk.open(&info(&*sdk, &fake), nothing()).unwrap();
    for function in [
        "VmbFrameAnnounce",
        "VmbCaptureStart",
        "VmbFeatureCommandRun",
    ] {
        rig.fail(function, IO);
        let (deliver, delivered) = recorder();
        let refused = device.grab(2, deliver).err().expect("refused");
        assert!(refused.message().contains(function), "{refused}");
        assert!(delivered.gone.load(Ordering::Acquire), "{function}");
        assert_eq!(
            rig.frames(&id),
            Some((0, 0)),
            "{function}: every frame revoked"
        );
    }
    // A capture VmbC won't end: the grab says so, and leaves its frames to VmbC.
    let (deliver, delivered) = recorder();
    let grab = device.grab(2, deliver).expect("it grabs");
    run(&clock, fake.latency(), 1);
    rig.fail("VmbCaptureEnd", OTHER);
    let left = crate::grab::LEFT.load(Ordering::Relaxed);
    let stopped = grab.stop().expect_err("VmbC wouldn't end it");
    assert!(
        stopped.message().contains("VmbCaptureEnd failed"),
        "{stopped}"
    );
    let now = crate::grab::LEFT.load(Ordering::Relaxed);
    assert_eq!(now, left + 2, "both frames left to VmbC, not freed");
    assert!(delivered.gone.load(Ordering::Acquire));
    assert_eq!(delivered.frames.lock().unwrap().len(), 1);
    // Closed, the camera ends its own capture.
    drop(device);
    assert_eq!(rig.open(), 0);
}

#[test]
fn a_camera_listens_for_vmbcs_news_while_it_is_open() {
    let rig = Rig::new();
    let (one, _a) = listed(&rig, Shape::Vimba);
    let (two, _b) = listed(&rig, Shape::Vimba);
    let sdk = rig.sdk();
    let (told, heard) = channel();
    let lost =
        |told: std::sync::mpsc::Sender<String>| Lost::new(move |why| told.send(why).unwrap());
    let first = sdk.open(&info(&*sdk, &one), lost(told.clone())).unwrap();
    let second = sdk.open(&info(&*sdk, &two), lost(told.clone())).unwrap();
    assert_eq!(rig.listened(), (true, 1));
    rig.raise(&one.info().id, "Missing");
    assert_eq!(
        heard.recv_timeout(WAIT).unwrap(),
        format!("Vimba X says the camera {} is missing", one.info().id)
    );
    drop(first);
    rig.raise(&one.info().id, "Missing");
    assert!(heard.try_recv().is_err(), "a camera closed hears nothing");
    drop(second);
    assert_eq!(
        rig.listened(),
        (false, 1),
        "the event is let go with its last listener"
    );
    rig.raise(&two.info().id, "Missing");
    assert!(heard.try_recv().is_err());
    // An event VmbC won't turn on leaves the camera to its silence.
    rig.fail("VmbFeatureEnumSet", OTHER);
    let quiet = sdk.open(&info(&*sdk, &one), lost(told)).unwrap();
    assert_eq!(rig.listened(), (false, 1));
    drop(quiet);
}
