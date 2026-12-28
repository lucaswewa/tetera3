//! A real camera unplugged while it streams, and plugged back in, by someone's hands (P0.14's
//! "what an unplugged camera does on Windows", on an Allied Vision camera, P2.26): the core
//! says the camera has gone, every call that needs it fails as `Hardware` meanwhile, and once
//! it is back the core opens it again, set as it was, and the stream delivers into the same
//! sink. With `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it, and `TETERA_VIMBA_UNPLUG=1`,
//! as it waits for hands: up to half an hour for each.

mod common;

use std::sync::Arc;
use std::sync::mpsc::sync_channel;
use std::time::Duration;
use tetera_core::{Clock, ErrorKind, Frame, SystemClock};
use tetera_genicam::{GenicamCamera, GenicamSdk};
use tetera_hal::{Camera, CameraEvent};
use tetera_vimba::Vimba;

/// The variable that says someone is there to unplug the camera and plug it back in.
const UNPLUG: &str = "TETERA_VIMBA_UNPLUG";

/// How long the test waits for each of the hands' steps: a net, not a measure.
const HANDS: Duration = Duration::from_secs(30 * 60);

#[test]
fn an_unplugged_camera_is_said_gone_and_opened_again_when_it_is_back() {
    let Some(id) = common::camera("a camera unplugged") else {
        return;
    };
    if !tetera_testkit::is_on(std::env::var(UNPLUG).ok().as_deref()) {
        eprintln!("skipped a camera unplugged: set {UNPLUG}=1, with someone there to do it");
        return;
    }
    let (session, info) = common::start_for(&id);
    let sdk: Arc<dyn GenicamSdk> = Arc::new(Vimba::new(session));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let camera = GenicamCamera::open(sdk, Some(&info.id), clock.clone());
    let camera = camera.unwrap_or_else(|e| panic!("{id} opens: {e}"));
    let events = camera.subscribe();
    let config = camera.config();
    // The sink keeps the last two frames' numbers, and never holds the core's pool.
    let (send, frames) = sync_channel(2);
    let sink = move |frame: Frame| {
        let _ = send.try_send(frame.meta().seq);
    };
    camera.start(Arc::new(sink)).expect("it streams");
    (frames.recv_timeout(common::CAMERA_NET)).expect("a frame comes");
    eprintln!("{id} streams: unplug its cable now, and plug it back in after about 10 s");

    let deadline = clock.now().saturating_add(HANDS);
    let next = || {
        let left = deadline.saturating_since(clock.now());
        events
            .recv_timeout(left)
            .expect("the hands came within half an hour")
    };
    let gone = loop {
        match next() {
            CameraEvent::Disconnected { at, message } => break (at, message),
            CameraEvent::Reconnected { .. } => panic!("back before it was gone"),
            _ => {}
        }
    };
    eprintln!("gone at {:?}: {}", gone.0, gone.1);
    // Gone, every call that needs it fails as `Hardware`, and the stream delivers nothing:
    // what came before is let go.
    let configured = camera.configure(&config).expect_err("gone");
    assert_eq!(configured.kind(), ErrorKind::Hardware, "{configured}");
    let set = (camera.set_feature("TestPattern", &serde_json::json!("Off"))).expect_err("gone");
    assert_eq!(set.kind(), ErrorKind::Hardware, "{set}");
    while frames.try_recv().is_ok() {}

    let deadline = clock.now().saturating_add(HANDS);
    let back = loop {
        let left = deadline.saturating_since(clock.now());
        match events
            .recv_timeout(left)
            .expect("plugged back in within half an hour")
        {
            CameraEvent::Reconnected { .. } => break clock.now(),
            CameraEvent::Disconnected { .. } => {}
            _ => {}
        }
    };
    eprintln!(
        "back, {:?} after it was gone",
        back.saturating_since(gone.0.mono)
    );
    let after = (frames.recv_timeout(common::CAMERA_NET)).expect("the stream delivers again");
    assert_eq!(camera.config(), config, "set as it was");
    assert!(camera.is_streaming());
    camera.stop().expect("it stops");
    eprintln!("the stream delivered again into the same sink, from frame {after}");
}
