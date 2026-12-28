//! Frames a real camera sent that never came whole, which P2.05 couldn't make on the
//! simulator (P2.26): the sink holds VmbC's thread while the camera's own counter of its
//! exposures passes the frames the driver has buffers for, so that VmbC has nowhere to put
//! the rest. The core counts every frame lost, missed or broken, and the stream goes on.
//! With `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it, as `camera.rs` is.

mod common;

use serde_json::{Value, json};
use std::sync::mpsc::{channel, sync_channel};
use std::sync::{Arc, Mutex};
use tetera_core::{Clock, Frame, SystemClock};
use tetera_genicam::{GenicamCamera, GenicamSdk, Settings};
use tetera_hal::{Camera, CameraEvent};
use tetera_vimba::Vimba;

/// The frame the sink holds VmbC's thread on.
const HELD: u64 = 10;

#[test]
fn frames_lost_behind_a_held_sink_are_counted_and_the_stream_goes_on() {
    let Some(id) = common::camera("frames lost by a camera") else {
        return;
    };
    let (session, info) = common::start_for(&id);
    let sdk: Arc<dyn GenicamSdk> = Arc::new(Vimba::new(session));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let camera = GenicamCamera::open(sdk, Some(&info.id), clock.clone());
    let camera = camera.unwrap_or_else(|e| panic!("{id} opens: {e}"));
    let events = camera.subscribe();

    // The camera's counter 0 counts its exposures from the stream's start, from 0: it keeps
    // its count from one stream to the next, and through a close, until it is set.
    let counter = [
        ("CounterSelector", json!("Counter0")),
        ("CounterEventSource", json!("ExposureActive")),
        ("CounterEventActivation", json!("RisingEdge")),
        ("CounterResetSource", json!("Off")),
        ("CounterTriggerSource", json!("AcquisitionActive")),
        ("CounterTriggerActivation", json!("RisingEdge")),
        ("CounterDuration", json!(0)),
        ("CounterValue", json!(0)),
    ];
    for (name, value) in &counter {
        (camera.set_feature(name, value)).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let exposures = || match camera.feature("CounterValue") {
        Ok(Value::Number(n)) => n.as_u64().expect("a count"),
        other => panic!("CounterValue: {other:?}"),
    };

    let (held, holding) = sync_channel::<()>(1);
    let (free, freed) = channel::<()>();
    let freed = Mutex::new(freed);
    let (send, frames) = channel();
    let sink = move |frame: Frame| {
        let meta = frame.meta();
        let _ = send.send((meta.seq, meta.dropped_before));
        if meta.seq == HELD {
            let _ = held.send(());
            let _ = freed.lock().expect("the release").recv();
        }
    };
    let start = exposures();
    camera.start(Arc::new(sink)).expect("it streams");
    (holding.recv_timeout(common::CAMERA_NET)).expect("the sink holds VmbC's thread");

    // Past every buffer the driver queued, and as many again: those VmbC can't keep.
    let buffers = Settings::default().buffers as u64;
    let from = exposures();
    let deadline = clock.now().saturating_add(common::CAMERA_NET);
    while exposures() < from + 2 * buffers {
        assert!(
            clock.now() < deadline,
            "the camera's counter stood at {}: is it exposing?",
            exposures()
        );
    }
    free.send(()).expect("the sink lets go");

    // Frames until one says frames were lost before it, and a few after.
    let next = || (frames.recv_timeout(common::CAMERA_NET)).expect("a frame comes");
    let mut got = vec![next()];
    while got.last().expect("a frame").1 == 0 {
        got.push(next());
        assert!(got.len() < 100, "no frame said frames were lost: {got:?}");
    }
    let gap = got.len() - 1;
    for _ in 0..5 {
        got.push(next());
    }
    camera.stop().expect("it stops");
    let exposed = exposures() - start;
    for (name, _) in &counter[1..] {
        if name.ends_with("Source") {
            let _ = camera.set_feature(name, &json!("Off"));
        }
    }

    let (seq, lost) = got[gap];
    let before = got[gap - 1].0;
    assert_eq!(
        seq,
        before + 1 + lost,
        "the lost frames keep their places: {got:?}"
    );
    for pair in (got[..gap].windows(2)).chain(got[gap..].windows(2)) {
        assert_eq!(pair[1].0, pair[0].0 + 1, "{got:?}");
    }
    assert!(got[gap + 1..].iter().all(|f| f.1 == 0), "{got:?}");
    let events: Vec<CameraEvent> = events.try_iter().collect();
    let dropped: Vec<_> = (events.iter())
        .filter_map(|e| match e {
            CameraEvent::Dropped { count, reason } => Some((*count, *reason)),
            _ => None,
        })
        .collect();
    let counted: u64 = dropped.iter().map(|d| d.0).sum();
    assert_eq!(counted, lost, "the drops said are the frame's: {dropped:?}");
    assert!(
        !(events.iter()).any(|e| matches!(e, CameraEvent::Disconnected { .. })),
        "a held sink isn't a lost camera: {events:#?}"
    );
    // Every exposure the camera counted is a frame delivered or counted lost, but for those
    // it began as the stream stopped.
    let last = got.last().expect("a frame").0;
    assert!(
        (last + 1..=last + 1 + 4).contains(&exposed),
        "the camera exposed {exposed} frames; the stream numbered {} of them",
        last + 1
    );
    eprintln!(
        "held on frame {HELD} for {} exposures: {lost} lost before frame {seq}, said as \
         {dropped:?}; the camera exposed {exposed}, the last delivered being {last}",
        2 * buffers
    );
}
