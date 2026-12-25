//! A camera on the fake SDK, on a `ManualClock`, and the steps that move it on.

#![allow(dead_code)]

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Frame, ManualClock, MonoTime};
use tetera_genicam::fake::{FakeSdk, Shape};
use tetera_genicam::{GenicamCamera, Settings};
use tetera_hal::contract::WAIT;
use tetera_hal::contract::camera::channel_sink;
use tetera_hal::{Camera, CameraEvent};

/// Cancels its token as it drops: a snap waits on a clock no one moves once an
/// assertion fails beside it, and must end for the test to fail rather than hang.
pub struct CancelOnDrop<'a>(pub &'a Cancel);

impl Drop for CancelOnDrop<'_> {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

/// A fake camera, opened, on a clock the test moves.
pub struct Rig {
    pub clock: Arc<ManualClock>,
    pub sdk: Arc<FakeSdk>,
    pub camera: GenicamCamera,
    pub events: Receiver<CameraEvent>,
    /// When the stream's next frame comes, and the time between its frames.
    next: Mutex<(MonoTime, Duration)>,
}

pub fn rig(shape: Shape) -> Rig {
    rig_with(shape, Settings::default())
}

pub fn rig_with(shape: Shape, settings: Settings) -> Rig {
    let clock = Arc::new(ManualClock::default());
    let sdk = Arc::new(FakeSdk::new(clock.clone(), shape));
    let camera =
        GenicamCamera::open_with(sdk.clone(), None, clock.clone(), settings).expect("it opens");
    let events = camera.subscribe();
    Rig {
        clock,
        sdk,
        camera,
        events,
        next: Mutex::new((MonoTime::ZERO, Duration::ZERO)),
    }
}

/// The clock's time `ms` after its start.
pub fn at(ms: u64) -> MonoTime {
    MonoTime::from_duration(Duration::from_millis(ms))
}

impl Rig {
    /// Streams into a channel; the first frame is due as the fake says.
    pub fn stream(&self) -> Receiver<Frame> {
        let (sink, frames) = channel_sink();
        self.camera.start(sink).expect("it streams");
        self.started();
        frames
    }

    /// The stream started again, now: its first frame is due a frame's latency on.
    pub fn started(&self) {
        let first = self.clock.now().saturating_add(self.sdk.latency());
        *self.next.lock().unwrap() = (first, self.sdk.frame_time());
    }

    /// When the next frame is due.
    pub fn due(&self) -> MonoTime {
        self.next.lock().unwrap().0
    }

    /// Moves the clock to the next frame's time once `waiters` wait on it, as the stream
    /// and the keeper do, and passes it.
    pub fn tick(&self, waiters: usize) {
        self.tick_late(waiters, Duration::ZERO);
    }

    /// As [`Rig::tick`], to a frame that comes `late`.
    pub fn tick_late(&self, waiters: usize, late: Duration) {
        assert!(
            self.clock.wait_for_waiters(waiters, WAIT),
            "{waiters} wait on the clock"
        );
        let mut next = self.next.lock().unwrap();
        self.clock.advance_to(next.0.saturating_add(late));
        next.0 = next.0.saturating_add(next.1);
    }

    /// The stream's next frame, the clock moved on to it.
    pub fn frame(&self, frames: &Receiver<Frame>) -> Frame {
        self.tick(2);
        frames.recv_timeout(WAIT).expect("a frame")
    }

    /// A snap, the clock moved on to its frame.
    pub fn snap(&self) -> Frame {
        let camera = &self.camera;
        let cancel = Cancel::new();
        std::thread::scope(|s| {
            let shot = s.spawn(|| camera.snap(Duration::from_secs(60), &cancel));
            let _ends = CancelOnDrop(&cancel);
            assert!(
                self.clock.wait_for_waiters(2, WAIT),
                "the snap and its frame wait"
            );
            self.clock.advance(self.sdk.latency());
            shot.join().expect("the snap's thread").expect("a snap")
        })
    }

    /// The next event.
    pub fn event(&self) -> CameraEvent {
        self.events.recv_timeout(WAIT).expect("an event")
    }

    /// The first event `pick` takes, the others before it passed over.
    pub fn until<T>(&self, mut pick: impl FnMut(&CameraEvent) -> Option<T>) -> T {
        loop {
            let event = self.event();
            if let Some(found) = pick(&event) {
                return found;
            }
        }
    }

    /// The time the stream goes silent after its last frame, at `last`.
    pub fn silent_at(&self, last: MonoTime) -> MonoTime {
        let caps = self.camera.capabilities();
        let frame_time = caps
            .frame_time(&self.camera.config())
            .expect("a frame time");
        last.saturating_add(Settings::default().stall_after + frame_time * 2)
    }
}

/// Whether `event` says the camera is disconnected, and when and why.
pub fn disconnected(event: &CameraEvent) -> Option<(MonoTime, String)> {
    match event {
        CameraEvent::Disconnected { at, message } => Some((at.mono, message.clone())),
        _ => None,
    }
}

/// Whether `event` says the camera is back, and when.
pub fn reconnected(event: &CameraEvent) -> Option<MonoTime> {
    match event {
        CameraEvent::Reconnected { at } => Some(at.mono),
        _ => None,
    }
}
