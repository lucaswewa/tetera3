//! The stage's frame: one for every client of the instrument's stage, as OpenFlexure's zero
//! works, so that the `stage` Thing and the workflows that drive the stage count the same
//! positions, and a capture records where the Control tab shows the stage to be.
//!
//! - [`StageFrame`]: the point the stage's positions count from, in the stage's own
//!   coordinates, and the axes counted the other way from the stage's own: the origin
//!   `set_zero_position` sets, and `axis_inverted`. Until they are set, it is the stage's
//!   own.
//! - [`FramedStage`]: the stage, counting in its frame. It is a HAL [`Stage`] whose
//!   positions, targets, displacements, velocities, travel and home are the frame's, its
//!   events among them.
//!
//! The server frames the stage it gives the instrument, and puts the frame among the host's
//! services, where the `stage` Thing finds it (ADR-0015). Without one there, the Thing frames
//! the stage on its own, and the workflows keep the stage's own frame.
//!
//! **The backlash is the drive's,** along the stage's own axes, as the stage sets and tells
//! it: the frame counts where the stage is, not which way its drive takes up its slack.
//!
//! **Its events** are passed on from a thread of its own, started when the first subscriber
//! comes, and by each [`Stage::wait`] before it returns, so that the events up to its reading
//! have been passed on by then, as [`Stage`] promises. The thread is woken by a second
//! subscription to the stage, made after the first: [`Events`] tells its subscribers in the
//! order they came, so each event is there to pass on by the time its wake-up comes.

use crate::device::locked;
use crate::stage::AxisInverted;
use std::any::Any;
use std::fmt;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tetera_core::{Cancel, Result, StagePos, Um};
use tetera_hal::{
    Axis, Backlash, Events, Span, Stage, StageCapabilities, StageEvent, StageReading, Velocity,
};

/// The position whose coordinate along each axis `of` gives, in µm.
pub(crate) fn along(of: impl Fn(Axis) -> f64) -> StagePos {
    StagePos::new(Um(of(Axis::X)), Um(of(Axis::Y)), Um(of(Axis::Z)))
}

/// A frame over the stage's own: the point it counts from, in the stage's own coordinates,
/// and the axes it counts the other way.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Frame {
    origin: StagePos,
    inverted: AxisInverted,
}

impl Frame {
    fn sign(&self, axis: Axis) -> f64 {
        if self.inverted.of(axis) { -1.0 } else { 1.0 }
    }

    /// `own`, along `axis` in the stage's own coordinates, in the frame.
    fn shown_along(&self, axis: Axis, own: f64) -> f64 {
        self.sign(axis) * (own - axis.of(&self.origin).0)
    }

    /// `own`, in the stage's own coordinates, in the frame.
    fn shown(&self, own: StagePos) -> StagePos {
        along(|axis| self.shown_along(axis, axis.of(&own).0))
    }

    /// `shown`, in the frame, in the stage's own coordinates.
    fn own(&self, shown: StagePos) -> StagePos {
        along(|axis| axis.of(&self.origin).0 + self.sign(axis) * axis.of(&shown).0)
    }

    /// The displacement `by`, in the frame, along the stage's own axes.
    fn displacement(&self, by: StagePos) -> StagePos {
        along(|axis| self.sign(axis) * axis.of(&by).0)
    }

    /// The velocity `v`, in the frame, along the stage's own axes.
    fn velocity(&self, v: Velocity) -> Velocity {
        Velocity {
            x: self.sign(Axis::X) * v.x,
            y: self.sign(Axis::Y) * v.y,
            z: self.sign(Axis::Z) * v.z,
        }
    }

    /// The stage's own capabilities, in the frame: each axis's travel, and home.
    fn capabilities(&self, own: StageCapabilities) -> StageCapabilities {
        let axes = (own.axes.into_iter())
            .map(|mut a| {
                let (from, to) = (
                    self.shown_along(a.axis, a.travel.min),
                    self.shown_along(a.axis, a.travel.max),
                );
                a.travel = Span {
                    min: from.min(to),
                    max: from.max(to),
                };
                a
            })
            .collect();
        StageCapabilities {
            axes,
            home: own.home.map(|home| self.shown(home)),
            ..own
        }
    }

    /// The stage's own reading, in the frame.
    fn reading(&self, own: StageReading) -> StageReading {
        StageReading {
            position: self.shown(own.position),
            ..own
        }
    }

    /// What the stage told, in the frame: where it was, if it says.
    fn event(&self, own: StageEvent) -> StageEvent {
        match own {
            StageEvent::State { state, position } => StageEvent::State {
                state,
                position: self.shown(position),
            },
            other => other,
        }
    }
}

/// The frame a stage counts in, for every client that counts in it: the stage's own until it
/// is set. The server makes the instrument's, and puts it among the host's services; the
/// `stage` Thing sets it.
pub struct StageFrame {
    stage: Arc<dyn Stage>,
    frame: Mutex<Frame>,
}

impl fmt::Debug for StageFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let frame = self.now();
        f.debug_struct("StageFrame")
            .field("origin", &frame.origin)
            .field("inverted", &frame.inverted)
            .finish_non_exhaustive()
    }
}

impl StageFrame {
    /// The frame of `stage`, the stage's own until it is set: its origin the stage's, and no
    /// axis counted the other way.
    pub fn new(stage: Arc<dyn Stage>) -> Self {
        Self {
            stage,
            frame: Mutex::new(Frame::default()),
        }
    }

    /// The point its positions count from, in the stage's own coordinates.
    pub fn origin(&self) -> StagePos {
        self.now().origin
    }

    /// The stage it is the frame of, counting in its own.
    pub(crate) fn stage(&self) -> &Arc<dyn Stage> {
        &self.stage
    }

    /// Whether each axis counts the other way from the stage's own.
    pub(crate) fn inverted(&self) -> AxisInverted {
        self.now().inverted
    }

    /// Counts each axis as `inverted` says, from now on.
    pub(crate) fn set_inverted(&self, inverted: AxisInverted) {
        locked(&self.frame).inverted = inverted;
    }

    /// Makes where the stage is the origin, without moving it: its position then, in its own
    /// coordinates, which positions count from from now on.
    pub(crate) fn zero_here(&self) -> Result<StagePos> {
        let here = self.stage.reading()?.position;
        locked(&self.frame).origin = here;
        Ok(here)
    }

    fn now(&self) -> Frame {
        *locked(&self.frame)
    }
}

/// A stage, counting in its [`StageFrame`]: positions, targets, displacements, velocities,
/// travel and home are the frame's, and its events say where it was in the frame. Its
/// backlash is the stage's own, and [`Stage::as_any`] gives the stage's own type, for a crate
/// that knows its kind.
pub struct FramedStage {
    frame: Arc<StageFrame>,
    told: Arc<Told>,
}

impl fmt::Debug for FramedStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FramedStage")
            .field("frame", &self.frame)
            .finish_non_exhaustive()
    }
}

impl FramedStage {
    /// `frame`'s stage, counting in it.
    pub fn new(frame: Arc<StageFrame>) -> Self {
        Self::passing_on(frame, true)
    }

    /// `frame`'s stage, its events passed on by a thread of its own if `pump`; by its waits
    /// and its subscriptions alone if not, as a test needs to see them.
    fn passing_on(frame: Arc<StageFrame>, pump: bool) -> Self {
        let told = Arc::new(Told {
            frame: frame.clone(),
            events: Mutex::new(None),
            out: Events::default(),
            pump,
        });
        Self { frame, told }
    }

    /// The frame it counts in.
    pub fn frame(&self) -> &Arc<StageFrame> {
        &self.frame
    }

    fn stage(&self) -> &Arc<dyn Stage> {
        &self.frame.stage
    }
}

impl Stage for FramedStage {
    fn capabilities(&self) -> StageCapabilities {
        let own = self.stage().capabilities();
        self.frame.now().capabilities(own)
    }

    fn reading(&self) -> Result<StageReading> {
        let own = self.stage().reading()?;
        Ok(self.frame.now().reading(own))
    }

    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        let own = self.frame.now().own(target);
        self.stage().move_to(own, speed)
    }

    fn move_by(&self, delta: StagePos, speed: Option<f64>) -> Result<()> {
        let own = self.frame.now().displacement(delta);
        self.stage().move_by(own, speed)
    }

    fn jog(&self, velocity: Velocity) -> Result<()> {
        let own = self.frame.now().velocity(velocity);
        self.stage().jog(own)
    }

    fn stop_jog(&self) -> Result<()> {
        self.stage().stop_jog()
    }

    fn halt(&self) -> Result<()> {
        self.stage().halt()
    }

    fn home(&self) -> Result<()> {
        self.stage().home()
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        let waited = self.stage().wait(timeout, cancel);
        // The events up to its reading are passed on before it returns, as `Stage` promises:
        // the stage sent them before its own wait returned.
        self.told.pass_on();
        waited.map(|own| self.frame.now().reading(own))
    }

    fn backlash(&self) -> Backlash {
        self.stage().backlash()
    }

    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        self.stage().set_backlash(backlash)
    }

    fn subscribe(&self) -> Receiver<StageEvent> {
        self.told.subscribe()
    }

    fn as_any(&self) -> Option<&dyn Any> {
        self.stage().as_any()
    }
}

/// The stage's events, passed on in its frame.
struct Told {
    frame: Arc<StageFrame>,
    /// The stage's events, once the first subscriber has come.
    events: Mutex<Option<Receiver<StageEvent>>>,
    /// Who they are passed on to.
    out: Events<StageEvent>,
    /// Whether a thread passes them on as they come.
    pump: bool,
}

impl Told {
    /// Passes on, in order, what the stage has told and isn't passed on yet. Under the lock on
    /// the stage's events, so that no one else passes any on meanwhile.
    fn pass_on(&self) {
        let events = locked(&self.events);
        if let Some(events) = &*events {
            self.pass(events);
        }
    }

    fn pass(&self, events: &Receiver<StageEvent>) {
        for event in events.try_iter() {
            let event = self.frame.now().event(event);
            self.out.emit(event);
        }
    }

    /// A channel of the stage's events from now on, in the frame. The first subscriber's
    /// coming subscribes to the stage, and starts the thread that passes its events on.
    fn subscribe(self: &Arc<Self>) -> Receiver<StageEvent> {
        let mut events = locked(&self.events);
        match &*events {
            // What came before this subscriber is for those before it.
            Some(events) => self.pass(events),
            None => {
                let stage = self.frame.stage();
                // The events first, then the wake-ups: `Events` tells its subscribers in
                // the order they came, so each is here before its wake-up comes.
                *events = Some(stage.subscribe());
                if self.pump {
                    let wake = stage.subscribe();
                    let told = Arc::downgrade(self);
                    let spawned = std::thread::Builder::new()
                        .name("stage frame".into())
                        .spawn(move || pump(&told, &wake));
                    if let Err(e) = spawned {
                        tracing::error!(
                            "the stage's events will be passed on only as it is waited for: {e}"
                        );
                    }
                }
            }
        }
        // Subscribed while the lock is held, so that nothing is passed on in between.
        self.out.subscribe()
    }
}

/// Passes on what the stage tells, each time `wake` says it has told something, until the
/// stage or what passes it on has gone.
fn pump(told: &Weak<Told>, wake: &Receiver<StageEvent>) {
    while wake.recv().is_ok() {
        // One pass for each wake-up waiting.
        while wake.try_recv().is_ok() {}
        let Some(told) = told.upgrade() else {
            return;
        };
        told.pass_on();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::RecvTimeoutError;
    use tetera_core::{ManualClock, SystemClock};
    use tetera_hal::contract::{WAIT, stage as contract};
    use tetera_hal::fake::{FakeStage, Pace, StageFault};
    use tetera_hal::{AxisCapabilities, StageState};

    fn at(x: f64, y: f64, z: f64) -> StagePos {
        StagePos::new(Um(x), Um(y), Um(z))
    }

    /// Only y counts the other way.
    const Y: AxisInverted = AxisInverted {
        x: false,
        y: true,
        z: false,
    };

    #[test]
    fn the_frame_counts_from_its_origin_each_axis_the_way_it_is_told() {
        let frame = Frame {
            origin: at(100.0, 200.0, 10.0),
            inverted: Y,
        };
        let own = at(150.0, 150.0, 10.0);
        let shown = frame.shown(own);
        assert_eq!(shown, at(50.0, 50.0, 0.0));
        assert_eq!(frame.own(shown), own);
        assert_eq!(frame.displacement(at(1.0, 1.0, -1.0)), at(1.0, -1.0, -1.0));
        let v = frame.velocity(Velocity {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        });
        assert_eq!((v.x, v.y, v.z), (1.0, -2.0, 3.0));
        // With no origin set and nothing inverted, it is the stage's own.
        assert_eq!(Frame::default().shown(own), own);
        assert_eq!(Frame::default().own(own), own);
    }

    #[test]
    fn its_travel_and_home_are_the_frames_and_an_axis_counted_the_other_way_keeps_its_ends_in_order()
     {
        let frame = Frame {
            origin: at(100.0, 200.0, 10.0),
            inverted: Y,
        };
        let axis = |axis, max| AxisCapabilities {
            axis,
            travel: Span { min: 0.0, max },
            max_speed: 10.0,
            acceleration: 100.0,
        };
        let own = StageCapabilities {
            model: "a stage".into(),
            axes: vec![
                axis(Axis::X, 1000.0),
                axis(Axis::Y, 500.0),
                axis(Axis::Z, 50.0),
            ],
            resolution: Um(0.1),
            home: Some(at(0.0, 0.0, 0.0)),
        };
        let caps = frame.capabilities(own.clone());
        let travel = |axis| caps.axis(axis).unwrap().travel;
        assert_eq!(
            travel(Axis::X),
            Span {
                min: -100.0,
                max: 900.0
            }
        );
        assert_eq!(
            travel(Axis::Y),
            Span {
                min: -300.0,
                max: 200.0
            }
        );
        assert_eq!(
            travel(Axis::Z),
            Span {
                min: -10.0,
                max: 40.0
            }
        );
        assert_eq!(caps.home, Some(at(-100.0, 200.0, -10.0)));
        assert_eq!((caps.model, caps.resolution), (own.model, own.resolution));
        // Where it was is the frame's; what else it tells is the stage's.
        let state = StageEvent::State {
            state: StageState::Idle,
            position: at(150.0, 150.0, 10.0),
        };
        let StageEvent::State { position, .. } = frame.event(state) else {
            panic!("a state");
        };
        assert_eq!(position, at(50.0, 50.0, 0.0));
        let backlash = StageEvent::Backlash {
            backlash: Backlash::NONE,
        };
        assert_eq!(frame.event(backlash.clone()), backlash);
    }

    /// A framed fake stage, `pace`d on the host's clock, its frame `frame`.
    fn framed(pace: Pace, frame: Frame) -> FramedStage {
        let stage = Arc::new(FakeStage::new(Arc::new(SystemClock::new()), pace));
        let made = Arc::new(StageFrame::new(stage));
        *locked(&made.frame) = frame;
        FramedStage::new(made)
    }

    /// A frame other than the stage's own: moved, and two of its axes counted the other way.
    fn another() -> Frame {
        Frame {
            origin: at(1000.0, 2000.0, 100.0),
            inverted: AxisInverted {
                x: true,
                y: false,
                z: true,
            },
        }
    }

    #[test]
    fn a_framed_stage_keeps_the_contract_in_the_stages_own_frame_and_in_another() {
        for pace in [Pace::Instant, Pace::Timed] {
            for frame in [Frame::default(), another()] {
                contract::all(&|| Box::new(framed(pace, frame)), WAIT);
            }
        }
    }

    /// A framed fake stage that doesn't home, `pace`d on the host's clock, its frame
    /// `frame`, and the fake within, to put it in alarm.
    fn framed_unhomed(pace: Pace, frame: Frame) -> (FramedStage, Arc<FakeStage>) {
        let clock = Arc::new(SystemClock::new());
        let stage = Arc::new(FakeStage::new(clock, pace).without_home());
        let made = Arc::new(StageFrame::new(stage.clone()));
        *locked(&made.frame) = frame;
        (FramedStage::new(made), stage)
    }

    #[test]
    fn a_framed_stage_that_doesnt_home_passes_home_on_and_leaves_alarm_where_it_stands() {
        for pace in [Pace::Instant, Pace::Timed] {
            for frame in [Frame::default(), another()] {
                contract::all(&|| Box::new(framed_unhomed(pace, frame).0), WAIT);
                // In the other frame, where it stands reads moved, and two axes the other way.
                let (framed, stage) = framed_unhomed(pace, frame);
                stage.inject(StageFault::Alarm);
                assert_eq!(framed.reading().unwrap().state, StageState::Alarm);
                contract::a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&framed, WAIT);
            }
        }
    }

    #[test]
    fn a_move_goes_where_the_frame_says_and_the_origin_set_counts_from_where_it_is() {
        let clock = Arc::new(ManualClock::default());
        let stage = Arc::new(FakeStage::new(clock, Pace::Instant));
        let frame = Arc::new(StageFrame::new(stage.clone()));
        let framed = FramedStage::new(frame.clone());
        let cancel = Cancel::new();
        framed.move_to(at(500.0, 400.0, 30.0), None).unwrap();
        framed.wait(WAIT, &cancel).unwrap();
        assert_eq!(frame.zero_here().unwrap(), at(500.0, 400.0, 30.0));
        assert_eq!(frame.origin(), at(500.0, 400.0, 30.0));
        assert_eq!(framed.reading().unwrap().position, at(0.0, 0.0, 0.0));
        frame.set_inverted(Y);
        framed.move_by(at(10.0, 10.0, -10.0), None).unwrap();
        let moved = framed.wait(WAIT, &cancel).unwrap();
        assert_eq!(moved.position, at(10.0, 10.0, -10.0));
        assert_eq!(stage.reading().unwrap().position, at(510.0, 390.0, 20.0));
        framed.move_to(at(0.0, 0.0, 0.0), None).unwrap();
        framed.wait(WAIT, &cancel).unwrap();
        assert_eq!(stage.reading().unwrap().position, frame.origin());
        // Its backlash is the stage's own, and so is its own type.
        let backlash = Backlash {
            x: Um(5.0),
            y: Um(-5.0),
            z: Um(0.0),
        };
        framed.set_backlash(backlash).unwrap();
        assert_eq!((stage.backlash(), framed.backlash()), (backlash, backlash));
        let own = framed
            .as_any()
            .and_then(|any| any.downcast_ref::<FakeStage>());
        assert!(own.is_some(), "the fake, as its own type");
    }

    #[test]
    fn its_events_are_the_frames_and_each_wait_has_passed_on_those_before_it() {
        let clock = Arc::new(ManualClock::default());
        let stage = Arc::new(FakeStage::new(clock, Pace::Instant));
        let frame = Arc::new(StageFrame::new(stage.clone()));
        *locked(&frame.frame) = Frame {
            origin: at(100.0, 100.0, 0.0),
            inverted: Y,
        };
        // No thread passes them on: the wait alone does.
        let framed = FramedStage::passing_on(frame, false);
        let events = framed.subscribe();
        let cancel = Cancel::new();
        framed.move_to(at(50.0, -50.0, 5.0), None).unwrap();
        let reading = framed.wait(WAIT, &cancel).unwrap();
        assert_eq!(reading.position, at(50.0, -50.0, 5.0));
        let told: Vec<_> = events.try_iter().collect();
        let last = told.iter().rev().find_map(|e| match e {
            StageEvent::State { state, position } => Some((*state, *position)),
            _ => None,
        });
        assert_eq!(
            last,
            Some((StageState::Idle, at(50.0, -50.0, 5.0))),
            "it said where it came to rest, in the frame: {told:?}"
        );
        assert_eq!(stage.reading().unwrap().position, at(150.0, 150.0, 5.0));
        // A subscriber that comes later isn't told what came before it.
        framed.move_by(at(1.0, 0.0, 0.0), None).unwrap();
        let later = framed.subscribe();
        framed.wait(WAIT, &cancel).unwrap();
        assert_eq!(later.try_iter().count(), 0, "it came after the move");
        assert!(events.try_iter().count() > 0, "the first was told of it");
    }

    #[test]
    fn its_thread_passes_its_events_on_as_they_come_and_lets_its_subscribers_go_with_it() {
        let clock = Arc::new(ManualClock::default());
        let stage = Arc::new(FakeStage::new(clock, Pace::Instant));
        let framed = FramedStage::new(Arc::new(StageFrame::new(stage.clone())));
        let events = framed.subscribe();
        // Moved through the stage itself, never waited for through the frame: its thread
        // alone passes on what it tells.
        stage.move_to(at(10.0, 0.0, 0.0), None).unwrap();
        let mut seen = Vec::new();
        while !seen.iter().any(|e| {
            matches!(e, StageEvent::State { state: StageState::Idle, position } if *position == at(10.0, 0.0, 0.0))
        }) {
            seen.push(events.recv_timeout(WAIT).expect("an event, passed on"));
        }
        drop((framed, stage));
        // With it gone, its subscribers are let go: what is left is told, then the channel
        // ends.
        loop {
            match events.recv_timeout(WAIT) {
                Ok(_) => {}
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("its subscriber wasn't let go"),
            }
        }
    }
}
