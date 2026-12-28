//! What the tests share: a controller on a fake, or on a session played back, on a manual
//! clock, and the waits that let both ends settle before the clock moves another step.
//!
//! A test never leans on which of two threads runs first: before each step of the clock, it
//! waits until the far end has done what was due and the controller has every line it was
//! given. Every wait is for a condition; the host's time is only a safety net.

#![allow(dead_code)]

pub mod rig;
pub mod sessions;
pub mod sim;

use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, ManualClock, SystemClock};
use tetera_grbl::{
    Answer, Controller, FakeController, FakeOptions, Greeting, Options, Player, Port, Recorder,
    Session, Ticket, Timing,
};

/// A safety net in the host's time, so a broken test fails rather than hangs. A loaded
/// machine is slow, so it is long.
pub const NET: Duration = Duration::from_secs(120);
/// The clock's step.
pub const STEP: Duration = Duration::from_millis(10);
/// The most the clock moves on while a test waits, in its own time.
const LONGEST: Duration = Duration::from_secs(900);
/// How long a command's answer may take, on the clock: a safety net.
pub const ANSWER: Duration = Duration::from_secs(30);

/// A duration of `n` ms.
pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// What `what` gives once it gives something, polling; a panic naming `waiting_for` if it
/// gives nothing for [`NET`] of the host's time.
pub fn until<T>(waiting_for: &str, mut what: impl FnMut() -> Option<T>) -> T {
    let host = SystemClock::new();
    let cancel = Cancel::new();
    let start = host.now();
    loop {
        if let Some(t) = what() {
            return t;
        }
        let waited = host.now().saturating_since(start);
        assert!(waited < NET, "{waiting_for}: not after {NET:?}");
        // Only a poll's interval: what ends the wait is what it waits for.
        let _ = host.wait_for(Duration::from_millis(1), &cancel);
    }
}

/// The answer to `ticket`, which has come already, as a line's that a reset or the link's
/// loss failed has once either is seen: taken without waiting, so a test fails at once, rather
/// than waits on a clock that doesn't move, if it hasn't come.
pub fn answered(c: &Controller, ticket: Ticket) -> tetera_core::Result<Answer> {
    c.answer(ticket, Duration::ZERO, &Cancel::new())
}

/// The answer to `ticket` once it comes, with the clock still: for one that comes over a real
/// link in its own time, polled for [`NET`] of the host's time at most.
pub fn answer_in_time(c: &Controller, ticket: Ticket) -> tetera_core::Result<Answer> {
    until("the answer", || match answered(c, ticket) {
        // Not yet: no line fails with a timeout of its own.
        Err(e) if e.kind() == ErrorKind::Timeout => None,
        got => Some(got),
    })
}

/// Moves `clock` on a step at a time until `what` gives something, waiting before each step
/// until `settled` says both ends have: the far end has done what was due, every line it
/// sent was received, and every thread that waits on the clock is asleep on it again.
pub fn step_until<T>(
    clock: &ManualClock,
    settled: &dyn Fn() -> bool,
    waiting_for: &str,
    mut what: impl FnMut() -> Option<T>,
) -> T {
    let start = clock.now();
    loop {
        until(&format!("{waiting_for}: settling"), || {
            settled().then_some(())
        });
        if let Some(t) = what() {
            return t;
        }
        let gone = clock.now().saturating_since(start);
        assert!(
            gone < LONGEST,
            "{waiting_for}: not within {LONGEST:?} on the clock"
        );
        clock.advance(STEP);
    }
}

/// Runs `f` on a thread of its own while `clock` moves on, as [`step_until`] moves it, and
/// gives what it gives. `settled` is told how many waits besides its own to count on: one
/// while `f` runs, as it is asleep on the clock between its steps.
pub fn drive_with<T: Send>(
    clock: &ManualClock,
    settled: &(dyn Fn(usize) -> bool + Sync),
    f: impl FnOnce() -> T + Send,
) -> T {
    std::thread::scope(|s| {
        let job = s.spawn(f);
        let settled = || job.is_finished() && settled(0) || settled(1);
        step_until(clock, &settled, "the call to return", || {
            job.is_finished().then_some(())
        });
        job.join().expect("the call panicked")
    })
}

/// A clock for a test, its UTC on the day this was written.
pub fn clock() -> ManualClock {
    ManualClock::new("2026-12-25T09:00:00Z".parse().expect("a time"))
}

/// A fake on a manual clock, and a session's recorder on the clock, for a test that makes its
/// controller itself.
pub struct Clocked {
    /// The clock.
    pub clock: ManualClock,
    /// The fake.
    pub fake: FakeController,
    /// The session.
    pub recorder: Arc<Recorder>,
}

/// A controller on a fake, both on one manual clock, recorded.
pub struct Bench {
    /// The clock.
    pub clock: ManualClock,
    /// The fake.
    pub fake: FakeController,
    /// The session.
    pub recorder: Arc<Recorder>,
    /// The controller.
    pub controller: Controller,
    /// Whether the controller asks for reports at a pace, with a thread of its own.
    paced: bool,
}

impl Bench {
    /// A controller with `options` on a fake as `fake` describes it, over the fake's own port.
    pub fn new(fake: FakeOptions, options: Options) -> Bench {
        Bench::with(fake, options, |fake| fake.connect())
    }

    /// The defaults, both ends.
    pub fn defaults() -> Bench {
        Bench::new(FakeOptions::default(), Options::default())
    }

    /// A controller with `options` on a fake as `fake` describes it, over the port `port`
    /// gives for it.
    pub fn with(
        fake: FakeOptions,
        options: Options,
        port: impl FnOnce(&FakeController) -> Arc<dyn Port>,
    ) -> Bench {
        Bench::make(fake, options, port, Recorder::new)
    }

    /// A controller with `options` on a fake as `fake` describes it, recorded by the recorder
    /// `recorder` makes on the clock.
    pub fn recording(
        fake: FakeOptions,
        options: Options,
        recorder: impl FnOnce(Arc<dyn Clock>) -> Arc<Recorder>,
    ) -> Bench {
        Bench::make(fake, options, |fake| fake.connect(), recorder)
    }

    fn make(
        fake: FakeOptions,
        options: Options,
        port: impl FnOnce(&FakeController) -> Arc<dyn Port>,
        recorder: impl FnOnce(Arc<dyn Clock>) -> Arc<Recorder>,
    ) -> Bench {
        let clock = clock();
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let fake = FakeController::new(shared.clone(), fake);
        let recorder = recorder(shared);
        let port = port(&fake);
        let paced = options.pace.is_some();
        let controller = Controller::start(port, recorder.clone(), 'a', options).expect("started");
        Bench {
            clock,
            fake,
            recorder,
            controller,
            paced,
        }
    }

    /// Whether both ends have settled, with `more` waits besides the bench's own asleep on
    /// the clock: the fake has done what is due; the controller has every line the fake
    /// pushed, unless its link is lost, and every wait a line woke has looked again; and the
    /// fake's timer, the controller's poller while its link lasts, and the `more` are asleep.
    pub fn settled(&self, more: usize) -> bool {
        if self.fake.due() || self.controller.woken() > 0 {
            return false;
        }
        let lost = self.controller.lost().is_some();
        let heard =
            lost || (!self.fake.unread() && self.controller.received() == self.fake.pushed());
        let poller = usize::from(self.paced && !lost);
        heard && self.clock.waiting() >= 1 + poller + more
    }

    /// Moves the clock on a step at a time, letting both ends settle before each, until
    /// `what` gives something.
    pub fn run_until<T>(&self, waiting_for: &str, what: impl FnMut() -> Option<T>) -> T {
        step_until(&self.clock, &|| self.settled(0), waiting_for, what)
    }

    /// Moves the clock on by `d`, a step at a time, letting both ends settle before each.
    pub fn run_for(&self, d: Duration) {
        let end = self.clock.now().saturating_add(d);
        self.run_until("the time to pass", || {
            (self.clock.now() >= end).then_some(())
        });
    }

    /// Runs `f` on the controller, on a thread of its own, while the clock moves on.
    pub fn drive<T: Send>(&self, f: impl FnOnce(&Controller) -> T + Send) -> T {
        let controller = &self.controller;
        drive_with(&self.clock, &|more| self.settled(more), move || {
            f(controller)
        })
    }

    /// Greets the controller.
    pub fn greet(&self) -> Greeting {
        self.drive(|c| c.greet(&Cancel::new()))
            .unwrap_or_else(|e| panic!("greeting: {e}"))
    }
}

/// A controller on one link of a session played back, both on one manual clock, recorded.
pub struct Played {
    /// The clock.
    pub clock: ManualClock,
    /// The session played back.
    pub player: Arc<Player>,
    /// The session the controller records as it plays.
    pub recorder: Arc<Recorder>,
    /// The controller.
    pub controller: Controller,
}

impl Played {
    /// Link `a` of `session` played back as `timing` says, to a controller with no pace, as
    /// a session plays back only what was asked.
    pub fn new(session: &Session, timing: Timing) -> Played {
        let clock = clock();
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let player = Player::new(session, 'a', shared.clone(), timing);
        let recorder = Recorder::new(shared);
        let options = Options {
            pace: None,
            ..Options::default()
        };
        let controller =
            Controller::start(player.clone(), recorder.clone(), 'a', options).expect("started");
        Played {
            clock,
            player,
            recorder,
            controller,
        }
    }

    /// Whether both ends have settled, with `more` waits besides the bench's own asleep on
    /// the clock: the player has given back what is due; the controller has every line it
    /// gave back, unless its link is lost, and every wait a line woke has looked again; and
    /// the link's reader, while the link lasts, and the `more` are asleep.
    pub fn settled(&self, more: usize) -> bool {
        if self.player.due() || self.controller.woken() > 0 {
            return false;
        }
        let lost = self.controller.lost().is_some();
        let heard = lost || self.controller.received() == self.player.released();
        heard && self.clock.waiting() >= usize::from(!lost) + more
    }

    /// Runs `f` on the controller, on a thread of its own, while the clock moves on.
    pub fn drive<T: Send>(&self, f: impl FnOnce(&Controller) -> T + Send) -> T {
        let controller = &self.controller;
        drive_with(&self.clock, &|more| self.settled(more), move || {
            f(controller)
        })
    }

    /// Moves the clock on a step at a time, letting both ends settle before each, until
    /// `what` gives something.
    pub fn run_until<T>(&self, waiting_for: &str, what: impl FnMut() -> Option<T>) -> T {
        step_until(&self.clock, &|| self.settled(0), waiting_for, what)
    }

    /// Greets the controller.
    pub fn greet(&self) -> Greeting {
        self.drive(|c| c.greet(&Cancel::new()))
            .unwrap_or_else(|e| panic!("greeting: {e}"))
    }
}

/// A recorder's session, as its text reads back.
pub fn session_of(recorder: &Recorder, header: &[String]) -> Session {
    let mut text = Vec::new();
    recorder.write(&mut text, header).expect("written");
    let text = String::from_utf8(text).expect("text");
    Session::parse(&text).unwrap_or_else(|e| panic!("{e}: {text}"))
}
