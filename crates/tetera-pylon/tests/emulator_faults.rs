//! pylon's emulator's faults, with `TETERA_PYLON=1` and `PYLON_CAMEMU` set, which the gates
//! don't set: a failed buffer is seen as a frame dropped broken, and an unplugging, pylon's
//! removal callback, as the camera disconnected, which comes back set as it was, its stream
//! on; and a camera this process holds isn't opened again. Its one test opens the emulator,
//! so it runs alone in its process (common/mod.rs says how to run it).

mod common;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::Duration;
use tetera_ext_api::core::{Clock, ErrorKind, Frame, SystemClock};
use tetera_ext_api::hal::{Camera, CameraEvent, DropReason, FrameSink};
use tetera_genicam::{GenicamCamera, GenicamSdk, Lost, Settings};
use tetera_pylon::Fault;

/// How long an event or a frame may take: seconds, not milliseconds.
const NET: Duration = Duration::from_secs(30);

/// A sink that holds two frames the test hasn't read, and lets the others go at once, so
/// that frames no one reads never hold the core's buffers.
fn sink() -> (Arc<dyn FrameSink>, Receiver<Frame>) {
    let (tx, frames) = sync_channel(2);
    let sink: Arc<dyn FrameSink> = Arc::new(move |frame: Frame| {
        let _ = tx.try_send(frame);
    });
    (sink, frames)
}

/// The first of `events` that `pick` takes within the net, on `clock`, the others before it
/// passed over: however many others come, it fails once the net has passed.
fn until<T>(
    clock: &dyn Clock,
    events: &Receiver<CameraEvent>,
    mut pick: impl FnMut(&CameraEvent) -> Option<T>,
) -> T {
    let deadline = clock.now().saturating_add(NET);
    loop {
        let left = deadline.saturating_since(clock.now());
        let event =
            (events.recv_timeout(left)).unwrap_or_else(|e| panic!("no event in the net: {e}"));
        if let Some(found) = pick(&event) {
            return found;
        }
    }
}

#[test]
fn a_failed_buffer_and_an_unplugging_are_each_seen() {
    let Some(sdk) = common::emulator() else {
        return;
    };
    let sdk = Arc::new(sdk);
    let info = sdk.cameras().unwrap().remove(0);
    let serial = info.serial.clone();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let as_genicam: Arc<dyn GenicamSdk> = sdk.clone();
    // Looked for again only an hour after a try that fails: so it's back at the keeper's
    // first look, or not within the test's net.
    let settings = Settings {
        retry_every: Duration::from_secs(3_600),
        ..Settings::default()
    };
    let camera =
        GenicamCamera::open_with(as_genicam.clone(), Some(&serial), clock.clone(), settings)
            .expect("the emulated camera opens");
    assert_eq!(camera.info().serial, serial);
    // Held once in this process: by the core, and by pylon's SDK, whoever asks.
    let again = GenicamCamera::open(as_genicam, Some(&serial), clock.clone());
    assert_eq!(again.err().map(|e| e.kind()), Some(ErrorKind::Busy));
    let second = sdk.open(&info, Lost::new(|_| {}));
    let second = second.err().expect("a second open of it is refused");
    assert_eq!(second.kind(), ErrorKind::Busy);
    assert!(
        second.message().contains("would break the first's grab"),
        "{second}"
    );
    // Streaming.
    let events = camera.subscribe();
    let (sink, frames) = sink();
    camera.start(sink).expect("it streams");
    let size = |frame: &Frame| (frame.layout().width, frame.layout().height);
    let first = size(&frames.recv_timeout(NET).expect("a frame"));
    let config = camera.config();
    // A failed buffer: a frame dropped, broken.
    sdk.fault(&serial, Fault::FailBuffers(2))
        .expect("buffers fail");
    let broken = until(&*clock, &events, |e| match e {
        CameraEvent::Dropped {
            count,
            reason: DropReason::Broken,
        } => Some(*count),
        _ => None,
    });
    assert!(broken >= 1, "{broken}");
    // An unplugging: disconnected, at once, and back at the first look, set as it was, its
    // stream on: the fault held the camera only while its command ran.
    sdk.fault(&serial, Fault::Removal)
        .expect("pylon calls its removal callback");
    let why = until(&*clock, &events, |e| match e {
        CameraEvent::Disconnected { message, .. } => Some(message.clone()),
        _ => None,
    });
    assert!(why.contains("pylon says the camera was removed"), "{why}");
    until(&*clock, &events, |e| {
        matches!(e, CameraEvent::Reconnected { .. }).then_some(())
    });
    assert_eq!(camera.config(), config, "set as it was");
    // Its frames come again, into the same sink.
    let before = frames.try_iter().count();
    let after = frames.recv_timeout(NET).expect("a frame, once it's back");
    assert_eq!(size(&after), first, "after {before} more");
    camera.stop().expect("it stops");
    // A fault on a camera this process doesn't hold open is refused.
    drop(camera);
    let closed = sdk.fault(&serial, Fault::Removal).expect_err("none open");
    assert_eq!(closed.kind(), ErrorKind::NotFound);
}
