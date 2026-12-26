//! The contract suite (ADR-0014): public checks that a [`FrameSource`] waits as it
//! promises and ADR-0008 asks, each with a source flawed on purpose that its check must
//! catch.
//!
//! A suite runs on the source's own time, as the HAL's do: on a source whose frames come on
//! their own, on a `SystemClock`, such as one a fake camera streams into. No check sleeps a
//! set time. A check that waits does so through the source's own wait, or for a result on a
//! channel, with the **safety net** it is given: [`WAIT`] for a source that keeps its rules,
//! so that its checks never fail for being slow, and less for a source flawed on purpose,
//! so that its test needn't wait out 10 s to fail.

use crate::instrument::FrameSource;
use std::any::Any;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, Frame, MonoTime};

/// The safety net for a source that keeps its rules: how long a check waits for anything
/// before it fails.
pub const WAIT: Duration = Duration::from_secs(10);

/// How long a wait is given that should end at its timeout: long enough to measure.
const SHORT: Duration = Duration::from_millis(30);

/// A source under test: its frames, the clock they are timed on, and whatever keeps its
/// frames coming, such as the camera that streams into it, dropped when the check is done.
pub struct Source {
    /// The frames.
    pub frames: Arc<dyn FrameSource>,
    /// The clock the frames' exposures and the waits are timed on.
    pub clock: Arc<dyn Clock>,
    /// What keeps the frames coming.
    pub feed: Box<dyn Any + Send>,
}

/// Every check, each on a fresh source from `make`, each failing past `net`.
pub fn all(make: &dyn Fn() -> Source, net: Duration) {
    a_frame_is_one_exposed_since_it_was_asked_for(&make(), net);
    a_frame_there_already_comes_at_once(&make(), net);
    a_wait_for_a_frame_that_never_comes_ends_at_its_timeout(&make(), net);
    a_cancel_ends_a_wait_at_once(&make(), net);
}

/// `wait`, run on a thread of its own: what it gives comes on the channel.
fn spawned<T: Send + 'static>(wait: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(wait());
    });
    rx
}

/// What comes on `rx`: a panic saying `what` if nothing comes within `net`.
fn received<T>(rx: &Receiver<T>, net: Duration, what: &str) -> T {
    rx.recv_timeout(net)
        .unwrap_or_else(|_| panic!("{what}: nothing after {net:?}"))
}

/// The newest frame of `source` exposed since `since`, waiting up to `net`: a panic
/// saying `what` if none comes.
fn frame(source: &Source, since: MonoTime, net: Duration, what: &str) -> Frame {
    let frames = source.frames.clone();
    let rx = spawned(move || frames.latest(since, net, &Cancel::new()));
    received(&rx, net, what).unwrap_or_else(|e| panic!("{what}: {e}"))
}

fn exposed(frame: &Frame) -> MonoTime {
    frame.meta().exposure_start.mono
}

/// A frame is one whose exposure began at or after the time it was asked for, though older
/// ones are there, and the next asked for after it is a later one.
pub fn a_frame_is_one_exposed_since_it_was_asked_for(source: &Source, net: Duration) {
    // Once one frame has come, every frame there was exposed before now.
    frame(source, MonoTime::ZERO, net, "a frame of the stream comes");
    let since = source.clock.now();
    let first = frame(source, since, net, "a frame since now comes");
    assert!(
        exposed(&first) >= since,
        "a frame exposed since it was asked for: asked at {since:?}, given one from {:?}",
        exposed(&first)
    );
    let after = exposed(&first).saturating_add(Duration::from_nanos(1));
    let next = frame(source, after, net, "the next frame comes");
    assert!(
        exposed(&next) >= after && next.meta().seq > first.meta().seq,
        "the next frame asked for is a later one: frame {} from {:?} after frame {} from {:?}",
        next.meta().seq,
        exposed(&next),
        first.meta().seq,
        exposed(&first)
    );
}

/// A frame there already, exposed since the time asked for, comes at once: even with no
/// time to wait.
pub fn a_frame_there_already_comes_at_once(source: &Source, net: Duration) {
    let since = source.clock.now();
    let first = frame(source, since, net, "a frame since now comes");
    let frames = source.frames.clone();
    let rx = spawned(move || frames.latest(since, Duration::ZERO, &Cancel::new()));
    match received(&rx, net, "a frame there already comes at once") {
        Ok(frame) => assert!(
            exposed(&frame) >= since && frame.meta().seq >= first.meta().seq,
            "a frame there already comes at once: given frame {}, older than frame {}",
            frame.meta().seq,
            first.meta().seq
        ),
        Err(e) => panic!("a frame there already comes at once, with no time to wait: {e}"),
    }
}

/// A wait for a frame that never comes, exposed at the end of time, ends in `Timeout`, and
/// not before its timeout has passed on the clock.
pub fn a_wait_for_a_frame_that_never_comes_ends_at_its_timeout(source: &Source, net: Duration) {
    let (frames, clock) = (source.frames.clone(), source.clock.clone());
    // Timed in the thread that waits, from just before its wait: a thread that a busy machine
    // is slow to start would otherwise lend its start to a wait that gave up at once.
    let rx = spawned(move || {
        let started = clock.now();
        let ended = frames.latest(MonoTime::MAX, SHORT, &Cancel::new());
        (ended.map(drop), clock.now().saturating_since(started))
    });
    let what = "a wait for a frame that never comes ends at its timeout";
    let (ended, waited) = received(&rx, net, what);
    match ended {
        Err(e) if e.kind() == ErrorKind::Timeout => {}
        other => panic!("a wait for a frame that never comes ends in Timeout, not {other:?}"),
    }
    assert!(
        waited >= SHORT,
        "a wait ends at its timeout on the clock, not before: {waited:?} of {SHORT:?}"
    );
}

/// A cancel ends a wait at once with `Cancelled`, whether it comes before the wait or while
/// it waits.
pub fn a_cancel_ends_a_wait_at_once(source: &Source, net: Duration) {
    for before in [true, false] {
        let cancel = Cancel::new();
        if before {
            cancel.cancel();
        }
        let frames = source.frames.clone();
        let rx = spawned({
            let cancel = cancel.clone();
            move || {
                frames
                    .latest(MonoTime::MAX, Duration::MAX, &cancel)
                    .map(drop)
            }
        });
        cancel.cancel();
        match received(&rx, net, "a cancelled wait for a frame ends at once") {
            Err(e) if e.kind() == ErrorKind::Cancelled => {}
            other => panic!("a cancelled wait for a frame ends in Cancelled, not {other:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeFrames;
    use tetera_core::{Error, Result, SystemClock};
    use tetera_hal::camera::Camera;
    use tetera_hal::fake::camera::FakeCamera;

    /// How long a flawed source's check waits. A check the flaw doesn't touch waits for a frame
    /// from a fake camera on the system's clock, which a machine busy with builds can hold back
    /// past half a second, so the net is a few seconds. A check the flaw fails ends at the net,
    /// well before the deaf and endless sources' own wait, `WAIT`, could end it some other way.
    const NET: Duration = Duration::from_secs(4);

    // A deaf or endless source is caught at the net, not by the end of its own wait.
    const _: () = assert!(NET.as_millis() * 2 <= WAIT.as_millis());

    /// A fake camera streaming on a `SystemClock` into what `wrap` makes of [`FakeFrames`].
    fn streamed(
        wrap: impl FnOnce(Arc<FakeFrames>, Arc<dyn Clock>) -> Arc<dyn FrameSource>,
    ) -> Source {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let camera = FakeCamera::new(clock.clone(), 1_000.0);
        let mut config = camera.config();
        config.exposure = Duration::from_millis(2);
        camera.configure(&config).unwrap();
        let frames = Arc::new(FakeFrames::new(clock.clone()));
        camera.start(frames.sink()).unwrap();
        Source {
            frames: wrap(frames, clock.clone()),
            clock,
            feed: Box::new(camera),
        }
    }

    fn fake() -> Source {
        streamed(|frames, _| frames)
    }

    #[test]
    fn fake_frames_keep_every_rule() {
        all(&fake, WAIT);
    }

    /// A source with a flaw on its way to [`FakeFrames`].
    struct Flawed {
        frames: Arc<FakeFrames>,
        clock: Arc<dyn Clock>,
        flaw: Flaw,
    }

    #[derive(Clone, Copy)]
    enum Flaw {
        /// Gives the newest frame, whenever it was exposed.
        Stale,
        /// Waits for a frame exposed after it was asked, though one there will do.
        OnlyNew,
        /// Waits `WAIT`, whatever its timeout.
        Endless,
        /// Gives up before its timeout.
        Early,
        /// Ignores its cancel, waiting `WAIT` at most.
        Deaf,
    }

    impl FrameSource for Flawed {
        fn latest(&self, since: MonoTime, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
            match self.flaw {
                Flaw::Stale => self.frames.latest(MonoTime::ZERO, timeout, cancel),
                Flaw::OnlyNew => {
                    let now = self.clock.now();
                    self.frames.latest(since.max(now), timeout, cancel)
                }
                Flaw::Endless => self.frames.latest(since, WAIT, cancel),
                Flaw::Early if since == MonoTime::MAX => Err(Error::timeout("given up")),
                Flaw::Early => self.frames.latest(since, timeout, cancel),
                Flaw::Deaf => self.frames.latest(since, timeout.min(WAIT), &Cancel::new()),
            }
        }
    }

    fn flawed(flaw: Flaw) -> Source {
        streamed(move |frames, clock| {
            Arc::new(Flawed {
                frames,
                clock,
                flaw,
            })
        })
    }

    #[test]
    #[should_panic(expected = "a frame exposed since it was asked for")]
    fn a_source_that_gives_stale_frames_fails() {
        a_frame_is_one_exposed_since_it_was_asked_for(&flawed(Flaw::Stale), NET);
    }

    #[test]
    #[should_panic(expected = "a frame there already comes at once")]
    fn a_source_that_waits_for_a_new_frame_fails() {
        a_frame_there_already_comes_at_once(&flawed(Flaw::OnlyNew), NET);
    }

    #[test]
    #[should_panic(expected = "ends at its timeout: nothing after")]
    fn a_source_that_ignores_its_timeout_fails() {
        a_wait_for_a_frame_that_never_comes_ends_at_its_timeout(&flawed(Flaw::Endless), NET);
    }

    #[test]
    #[should_panic(expected = "a wait ends at its timeout on the clock, not before")]
    fn a_source_that_gives_up_early_fails() {
        a_wait_for_a_frame_that_never_comes_ends_at_its_timeout(&flawed(Flaw::Early), NET);
    }

    #[test]
    #[should_panic(expected = "a cancelled wait for a frame ends at once: nothing after")]
    fn a_source_deaf_to_its_cancel_fails() {
        a_cancel_ends_a_wait_at_once(&flawed(Flaw::Deaf), NET);
    }

    #[test]
    #[should_panic(expected = "a cancelled wait for a frame ends at once")]
    fn the_whole_suite_fails_a_flawed_source() {
        all(&|| flawed(Flaw::Deaf), NET);
    }
}
