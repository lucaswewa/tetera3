//! The fake turret: motorised, with Mitutoyo's four objectives, turning in a set time on the
//! clock; it fails when asked. A turn ends when its time is up, seen whenever the turret is
//! read, and on time by a thread of its own, as the fake stage's motions do.

use super::{Look, on_time, wait};
use crate::event::Events;
use crate::objective::{
    Objective, ObjectiveTurret, TurretCapabilities, TurretEvent, TurretReading, mitutoyo_plan_apo,
};
use std::any::Any;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Error, MonoTime, Result};

/// How long the fake turret takes to turn, from any position to any other.
pub const TURN: Duration = Duration::from_millis(200);

/// A fault the fake turret shows when asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurretFault {
    /// The next turn is refused, as a hardware error.
    RefuseSetting,
}

struct State {
    in_place: Option<Objective>,
    /// The objective it is turning to, and when it gets there.
    turning: Option<(Objective, MonoTime)>,
    finisher: Cancel,
    waits: Vec<Cancel>,
    refuse: bool,
}

struct Shared {
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
    events: Events<TurretEvent>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Brings `s` to `now`: a turn whose time is up ends, its objective in place.
    fn settle(&self, s: &mut State, now: MonoTime) {
        if s.turning.as_ref().is_none_or(|(_, end)| now < *end) {
            return;
        }
        if let Some((objective, _)) = s.turning.take() {
            s.in_place = Some(objective.clone());
            self.events.emit(TurretEvent::InPlace { objective });
        }
        for wait in s.waits.drain(..) {
            wait.cancel();
        }
    }
}

/// A fake motorised turret, with [`mitutoyo_plan_apo`]'s objectives, the first in place.
pub struct FakeTurret {
    capabilities: TurretCapabilities,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for FakeTurret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeTurret").finish_non_exhaustive()
    }
}

impl FakeTurret {
    /// A fake turret, its time from `clock`.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        let positions = mitutoyo_plan_apo();
        Self {
            shared: Arc::new(Shared {
                clock,
                state: Mutex::new(State {
                    in_place: positions.first().cloned(),
                    turning: None,
                    finisher: Cancel::new(),
                    waits: Vec::new(),
                    refuse: false,
                }),
                events: Events::default(),
            }),
            capabilities: TurretCapabilities {
                model: "Tetera fake turret".into(),
                positions,
                motorised: true,
            },
        }
    }

    /// Shows `fault`.
    pub fn inject(&self, fault: TurretFault) {
        match fault {
            TurretFault::RefuseSetting => self.shared.lock().refuse = true,
        }
    }

    /// Its state, brought to now, and now.
    fn now(&self) -> (MutexGuard<'_, State>, MonoTime) {
        let mut s = self.shared.lock();
        let now = self.shared.clock.now();
        self.shared.settle(&mut s, now);
        (s, now)
    }
}

fn read(s: &State) -> TurretReading {
    TurretReading {
        objective: s.in_place.clone(),
        turning_to: s.turning.as_ref().map(|(o, _)| o.name.clone()),
    }
}

impl ObjectiveTurret for FakeTurret {
    fn capabilities(&self) -> TurretCapabilities {
        self.capabilities.clone()
    }

    fn reading(&self) -> Result<TurretReading> {
        Ok(read(&self.now().0))
    }

    fn select(&self, name: &str) -> Result<()> {
        let objective = self.capabilities.get(name)?.clone();
        let (mut s, now) = self.now();
        if let Some((to, _)) = &s.turning {
            return Err(Error::busy(format!("the turret is turning to {}", to.name)));
        }
        if std::mem::take(&mut s.refuse) {
            return Err(Error::hardware("the turret refused to turn"));
        }
        let end = now.saturating_add(TURN);
        s.in_place = None;
        s.turning = Some((objective, end));
        self.shared
            .events
            .emit(TurretEvent::Turning { to: name.into() });
        let finisher = Cancel::new();
        s.finisher = finisher.clone();
        drop(s);
        let shared = self.shared.clone();
        on_time(
            &self.shared.clock,
            end,
            finisher,
            "fake turret",
            move |now| {
                shared.settle(&mut shared.lock(), now);
            },
        )
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<TurretReading> {
        wait(&self.shared.clock, "turret", timeout, cancel, || {
            let (mut s, _) = self.now();
            let Some(end) = s.turning.as_ref().map(|(_, end)| *end) else {
                return Look::Done(Ok(read(&s)));
            };
            let wake = Cancel::new();
            s.waits.push(wake.clone());
            Look::NotYet {
                doing: "turning".into(),
                end,
                wake,
            }
        })
    }

    fn subscribe(&self) -> Receiver<TurretEvent> {
        self.shared.events.subscribe()
    }

    /// Itself, so that a test reaches [`FakeTurret::inject`] through the trait object.
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

impl Drop for FakeTurret {
    fn drop(&mut self) {
        let mut s = self.shared.lock();
        s.finisher.cancel();
        for wait in s.waits.drain(..) {
            wait.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{WAIT, objective as contract};
    use tetera_core::{ErrorKind, ManualClock, SystemClock};

    #[test]
    fn the_fake_turret_keeps_the_contract() {
        contract::all(
            &|| Box::new(FakeTurret::new(Arc::new(SystemClock::new()))),
            WAIT,
        );
    }

    #[test]
    fn a_turn_takes_its_time_and_refuses_another_meanwhile() {
        let clock = ManualClock::default();
        let turret = FakeTurret::new(Arc::new(clock.clone()));
        let events = turret.subscribe();
        assert_eq!(turret.reading().unwrap().objective.unwrap().name, "5x");
        turret.select("20x").unwrap();
        let turning = turret.reading().unwrap();
        assert_eq!(
            (turning.objective, turning.turning_to.as_deref()),
            (None, Some("20x"))
        );
        assert_eq!(turret.select("10x").unwrap_err().kind(), ErrorKind::Busy);
        clock.advance(TURN / 2);
        let e = turret.wait(Duration::ZERO, &Cancel::new()).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Timeout, "still turning, halfway");
        assert!(e.message().contains("the turret was still turning"), "{e}");
        let cancel = Cancel::new();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| turret.wait(TURN, &cancel));
            assert!(clock.wait_for_waiters(2, Duration::from_secs(30)));
            cancel.cancel();
            let e = waiting.join().unwrap().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Cancelled, "a cancel ends a wait");
        });
        clock.advance(TURN / 2);
        let there = turret.wait(Duration::ZERO, &Cancel::new()).unwrap();
        assert_eq!(
            (there.objective.unwrap().name, there.turning_to),
            ("20x".into(), None)
        );
        let seen: Vec<TurretEvent> = events.try_iter().collect();
        assert!(
            matches!(&seen[..], [TurretEvent::Turning { to }, TurretEvent::InPlace { objective }] if to == "20x" && objective.name == "20x"),
            "{seen:?}"
        );
    }

    #[test]
    fn a_refused_turn_comes_when_asked_and_changes_nothing() {
        let turret = FakeTurret::new(Arc::new(ManualClock::default()));
        turret.inject(TurretFault::RefuseSetting);
        assert_eq!(
            turret.select("50x").unwrap_err().kind(),
            ErrorKind::Hardware
        );
        assert_eq!(turret.reading().unwrap().objective.unwrap().name, "5x");
        assert!(format!("{turret:?}").contains("FakeTurret"));
    }
}
