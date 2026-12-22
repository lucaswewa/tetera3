//! The objective turret's contract suite: what any turret must do, as checks that panic with
//! what went wrong. Each turret's tests run [`all`]: the fake and the manual turret now, a
//! motorised driver later. As the stage's suite, it runs on the turret's own time, and waits
//! through [`ObjectiveTurret::wait`].

use crate::objective::{ObjectiveTurret, TurretCapabilities, TurretEvent};
use std::time::Duration;
use tetera_core::ErrorKind;

/// How long the suite waits for a turn to end.
const WAIT: Duration = Duration::from_secs(30);

/// Every check, each on a fresh turret from `make`.
pub fn all(make: &dyn Fn() -> Box<dyn ObjectiveTurret>) {
    capabilities_are_sound(&*make());
    selecting_puts_each_objective_in_place(&*make());
    an_objective_it_doesnt_have_is_refused(&*make());
}

/// Its positions are sound, the objective in place is one of them, and its capabilities
/// survive JSON.
pub fn capabilities_are_sound(turret: &dyn ObjectiveTurret) {
    let caps = turret.capabilities();
    caps.check().expect("a turret's positions are sound");
    let json = serde_json::to_string(&caps).expect("capabilities are JSON");
    assert_eq!(
        serde_json::from_str::<TurretCapabilities>(&json).expect("and back"),
        caps
    );
    let reading = turret.wait(WAIT).expect("a reading");
    if let Some(o) = reading.objective {
        assert!(
            caps.positions.contains(&o),
            "the objective in place is one of its own: {o:?}"
        );
    }
}

/// Each objective selected is in place once the turret is still, and it says so; a
/// motorised turret says it turned.
pub fn selecting_puts_each_objective_in_place(turret: &dyn ObjectiveTurret) {
    let caps = turret.capabilities();
    for o in caps.positions.iter().rev() {
        let events = turret.subscribe();
        turret.select(&o.name).expect("a selection");
        let reading = turret.wait(WAIT).expect("still");
        assert_eq!(
            reading.objective.as_ref(),
            Some(o),
            "the objective selected is in place"
        );
        assert_eq!(reading.turning_to, None, "still, so not turning");
        let seen: Vec<TurretEvent> = events.try_iter().collect();
        assert!(
            matches!(seen.last(), Some(TurretEvent::InPlace { objective }) if objective == o),
            "it says {} is in place: {seen:?}",
            o.name
        );
        if caps.motorised {
            assert!(
                matches!(seen.first(), Some(TurretEvent::Turning { to }) if *to == o.name),
                "it says it turned to {}: {seen:?}",
                o.name
            );
        }
    }
}

/// A name it doesn't have is refused, and nothing changes.
pub fn an_objective_it_doesnt_have_is_refused(turret: &dyn ObjectiveTurret) {
    let caps = turret.capabilities();
    turret.select(&caps.positions[0].name).expect("a selection");
    let before = turret.wait(WAIT).expect("still");
    assert_eq!(
        turret.select("no such objective").err().map(|e| e.kind()),
        Some(ErrorKind::NotFound),
        "an objective it doesn't have"
    );
    assert_eq!(
        turret.wait(WAIT).expect("still"),
        before,
        "a refusal changes nothing"
    );
}

#[cfg(test)]
mod tests {
    //! The suite's own tests: a turret flawed on purpose, in one way for each check, fails it.
    use super::*;
    use crate::fake::objective::FakeTurret;
    use crate::objective::TurretReading;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};
    use tetera_core::{Result, SystemClock};

    /// What is wrong with a flawed turret.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Flaw {
        /// It has no positions.
        NoPositions,
        /// It turns to the position after the one selected.
        OffByOne,
        /// It says nothing.
        Silent,
        /// It takes a name it doesn't have as its first.
        TakesAnyName,
    }

    struct Flawed {
        turret: FakeTurret,
        flaw: Flaw,
    }

    fn flawed(flaw: Flaw) -> Flawed {
        Flawed {
            turret: FakeTurret::new(Arc::new(SystemClock::new())),
            flaw,
        }
    }

    impl ObjectiveTurret for Flawed {
        fn capabilities(&self) -> TurretCapabilities {
            let mut caps = self.turret.capabilities();
            if self.flaw == Flaw::NoPositions {
                caps.positions.clear();
            }
            caps
        }

        fn reading(&self) -> Result<TurretReading> {
            self.turret.reading()
        }

        fn select(&self, name: &str) -> Result<()> {
            let names: Vec<String> = self
                .turret
                .capabilities()
                .names()
                .iter()
                .map(|n| n.to_string())
                .collect();
            match self.flaw {
                Flaw::OffByOne => {
                    let i = names.iter().position(|n| n == name).unwrap_or(0);
                    self.turret.select(&names[(i + 1) % names.len()])
                }
                Flaw::TakesAnyName if !names.iter().any(|n| n == name) => {
                    self.turret.select(&names[0])
                }
                _ => self.turret.select(name),
            }
        }

        fn wait(&self, timeout: Duration) -> Result<TurretReading> {
            self.turret.wait(timeout)
        }

        fn subscribe(&self) -> Receiver<TurretEvent> {
            if self.flaw == Flaw::Silent {
                return channel().1;
            }
            self.turret.subscribe()
        }
    }

    #[test]
    #[should_panic(expected = "a turret's positions are sound")]
    fn a_turret_without_positions_fails() {
        capabilities_are_sound(&flawed(Flaw::NoPositions));
    }

    #[test]
    #[should_panic(expected = "the objective selected is in place")]
    fn a_turret_that_turns_to_the_wrong_objective_fails() {
        selecting_puts_each_objective_in_place(&flawed(Flaw::OffByOne));
    }

    #[test]
    #[should_panic(expected = "it says 50x is in place")]
    fn a_silent_turret_fails() {
        selecting_puts_each_objective_in_place(&flawed(Flaw::Silent));
    }

    #[test]
    #[should_panic(expected = "an objective it doesn't have")]
    fn a_turret_that_takes_any_name_fails() {
        an_objective_it_doesnt_have_is_refused(&flawed(Flaw::TakesAnyName));
    }
}
