//! The HAL's stage on a far end, both on a manual clock that a thread of the rig's moves on
//! a step at a time, and only once both ends have settled, so the controller's waits never
//! run out while the far end is still answering. The far end is P2.06's fake, or a session
//! recorded on grblHAL's simulator, played back leniently (P2.07).

use super::{STEP, clock, until};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, ManualClock, StagePos, SystemClock};
use tetera_grbl::{
    FakeController, FakeOptions, GrblStage, Player, Port, Recorder, Session, StageOptions,
};
use tetera_hal::stage::{Backlash, Stage, StageCapabilities, StageEvent, StageReading, Velocity};

/// What the stage is on.
pub enum Far {
    /// P2.06's fake controller.
    Fake(Arc<FakeController>),
    /// Link `a` of a session, played back leniently: the one link it has.
    Played(Arc<Player>),
}

/// The far end, the stage on it once it is open, and the test's calls to the stage under
/// way, as the stepper sees them.
struct Ends {
    far: Far,
    stage: Mutex<Option<Arc<GrblStage>>>,
    calls: AtomicUsize,
}

/// A call to the stage under way, counted while it lasts.
struct Call<'a>(&'a AtomicUsize);

impl Drop for Call<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Ends {
    /// Counts a call to the stage while it lasts: one that may wait on the clock, so the
    /// clock moves only while it does.
    fn call(&self) -> Call<'_> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Call(&self.calls)
    }

    fn stage(&self) -> Option<Arc<GrblStage>> {
        self.stage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Whether both ends have settled: the far end has given back what was due, the link's
    /// reader has taken it all, and the controller has had every line of it and come back
    /// for more, which is known once the stage is open; every wait a change
    /// woke has looked again, the stage's and its controller's; and the waits on the clock
    /// are asleep. Those are the stage's supervisor, or, while it connects again, its
    /// greeting or its pause, or, while the stage opens, the opening call's greeting; the
    /// controller's poller, while a connection is open; a wait for each of the test's calls
    /// under way, which is between its waits otherwise; and the fake's timer, or the link's
    /// reader on a session played back, which reads on the clock, while its link lasts.
    ///
    /// While it opens or connects again, the controller greeting isn't the stage's yet, and
    /// a wait of its that a line woke may still count as asleep: the clock may move a step
    /// before it looks again, and it finds the line when it does.
    fn settled(&self, clock: &ManualClock) -> bool {
        let stage = self.stage();
        if stage.as_ref().is_some_and(|s| s.woken() > 0) {
            return false;
        }
        let calls = self.calls.load(Ordering::SeqCst);
        match &self.far {
            Far::Fake(fake) => {
                if fake.due() || !fake.all_read() {
                    return false;
                }
                clock.waiting() >= 2 + usize::from(fake.connected()) + calls
            }
            Far::Played(player) => {
                if player.due() || !player.all_read() {
                    return false;
                }
                let controller = stage.as_ref().map(|s| s.controller());
                if let Some(Some(c)) = &controller
                    && c.received() != player.released()
                {
                    return false;
                }
                let linked = !matches!(controller, Some(None));
                clock.waiting() >= 1 + 2 * usize::from(linked) + calls
            }
        }
    }
}

/// A stage on a far end, on a manual clock that a thread of the rig's moves on whenever
/// both ends have settled.
pub struct Rig {
    /// The clock both ends are on.
    pub clock: ManualClock,
    ends: Arc<Ends>,
    /// The stage.
    pub stage: Arc<GrblStage>,
    stop: Cancel,
    stepper: Option<JoinHandle<()>>,
}

impl Rig {
    /// A stage with `options` on a fake as `fake` describes it, with `settings` set.
    pub fn new(fake: FakeOptions, settings: &[(u16, &str)], options: StageOptions) -> Rig {
        let clock = clock();
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let fake = Arc::new(FakeController::new(shared, fake));
        for (n, value) in settings {
            fake.set(*n, value);
        }
        let far = fake.clone();
        Rig::on(clock, Far::Fake(fake), move || Ok(far.connect()), options)
    }

    /// The defaults, both ends.
    pub fn defaults() -> Rig {
        Rig::new(FakeOptions::default(), &[], StageOptions::default())
    }

    /// A stage on the defaults, on link `a` of `session` played back leniently: as the
    /// stage that recorded it was, on grblHAL's simulator.
    pub fn played(session: &Session) -> Rig {
        let clock = clock();
        let player = Player::lenient(session, 'a', Arc::new(clock.clone()));
        let (far, given) = (player.clone(), AtomicBool::new(false));
        let connect = move || {
            if given.swap(true, Ordering::SeqCst) {
                return Err(Error::hardware("a session played back has one link"));
            }
            let port: Arc<dyn Port> = far.clone();
            Ok(port)
        };
        Rig::on(clock, Far::Played(player), connect, StageOptions::default())
    }

    fn on(
        clock: ManualClock,
        far: Far,
        connect: impl Fn() -> tetera_core::Result<Arc<dyn Port>> + Send + Sync + 'static,
        options: StageOptions,
    ) -> Rig {
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let ends = Arc::new(Ends {
            far,
            stage: Mutex::new(None),
            calls: AtomicUsize::new(0),
        });
        let stop = Cancel::new();
        let stepper = {
            let (clock, ends, stop) = (clock.clone(), ends.clone(), stop.clone());
            std::thread::spawn(move || step(&clock, &ends, &stop))
        };
        let opened = GrblStage::open(connect, Recorder::new(shared), options);
        let stage = Arc::new(opened.expect("the stage opens"));
        *ends.stage.lock().unwrap_or_else(PoisonError::into_inner) = Some(stage.clone());
        Rig {
            clock,
            ends,
            stage,
            stop,
            stepper: Some(stepper),
        }
    }

    /// The fake, on a rig on one.
    pub fn fake(&self) -> &FakeController {
        match &self.ends.far {
            Far::Fake(fake) => fake,
            Far::Played(_) => panic!("the rig is on a session played back, not on the fake"),
        }
    }

    /// The session played back, on a rig on one.
    pub fn player(&self) -> Arc<Player> {
        match &self.ends.far {
            Far::Played(player) => player.clone(),
            Far::Fake(_) => panic!("the rig is on the fake, not on a session played back"),
        }
    }

    /// The stage's reading once `what` says of it, polled.
    pub fn reading_until(
        &self,
        waiting_for: &str,
        what: impl Fn(&StageReading) -> bool,
    ) -> StageReading {
        until(waiting_for, || {
            let r = self.reading().ok()?;
            what(&r).then_some(r)
        })
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        *self
            .ends
            .stage
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.stop.cancel();
        if let Some(stepper) = self.stepper.take() {
            stepper.join().expect("the stepper");
        }
    }
}

/// Moves `clock` on a step whenever `ends` have settled, until `stop`.
fn step(clock: &ManualClock, ends: &Ends, stop: &Cancel) {
    let host = SystemClock::new();
    while !stop.is_cancelled() {
        if ends.settled(clock) {
            clock.advance(STEP);
            continue;
        }
        // Not yet: look again soon, a moment's turn first.
        let mut settled = false;
        for _ in 0..200 {
            std::thread::yield_now();
            if ends.settled(clock) {
                settled = true;
                break;
            }
        }
        if !settled {
            let _ = host.wait_for(Duration::from_millis(1), stop);
        }
    }
}

/// The rig as the suite takes a stage, each of its checks one of its own, and as the tests
/// call it: each call counted while it lasts.
impl Stage for Rig {
    fn capabilities(&self) -> StageCapabilities {
        let _call = self.ends.call();
        self.stage.capabilities()
    }
    fn reading(&self) -> tetera_core::Result<StageReading> {
        let _call = self.ends.call();
        self.stage.reading()
    }
    fn move_to(&self, target: StagePos, speed: Option<f64>) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.move_to(target, speed)
    }
    fn jog(&self, velocity: Velocity) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.jog(velocity)
    }
    fn stop_jog(&self) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.stop_jog()
    }
    fn halt(&self) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.halt()
    }
    fn home(&self) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.home()
    }
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> tetera_core::Result<StageReading> {
        let _call = self.ends.call();
        self.stage.wait(timeout, cancel)
    }
    fn backlash(&self) -> Backlash {
        let _call = self.ends.call();
        self.stage.backlash()
    }
    fn set_backlash(&self, backlash: Backlash) -> tetera_core::Result<()> {
        let _call = self.ends.call();
        self.stage.set_backlash(backlash)
    }
    fn subscribe(&self) -> Receiver<StageEvent> {
        let _call = self.ends.call();
        self.stage.subscribe()
    }
}
