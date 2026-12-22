//! The objective turret's contract suite: what any turret must do, as checks that panic with
//! what went wrong. Each turret's tests run [`all`]: the fake and the manual turret now, a
//! motorised driver later. As the stage's suite, it runs on the turret's own time and never
//! sleeps for a set time: it waits through [`ObjectiveTurret::wait`], and checks that
//! nothing more comes once a wait has returned. A check fails past the safety net it is
//! given, `net`: [`WAIT`](super::WAIT) for a turret that keeps its rules.

use crate::objective::{ObjectiveTurret, TurretCapabilities, TurretEvent, TurretReading};
use std::time::Duration;
use tetera_core::{Cancel, ErrorKind};

/// Every check, each on a fresh turret from `make`, each failing past `net`.
pub fn all(make: &dyn Fn() -> Box<dyn ObjectiveTurret>, net: Duration) {
    capabilities_are_sound(&*make(), net);
    selecting_puts_each_objective_in_place(&*make(), net);
    an_objective_it_doesnt_have_is_refused(&*make(), net);
    a_cancel_ends_a_wait(&*make(), net);
}

/// Its reading once it is still, waited for, `after` what.
fn still(turret: &dyn ObjectiveTurret, net: Duration, after: &str) -> TurretReading {
    turret
        .wait(net, &Cancel::new())
        .unwrap_or_else(|e| panic!("{after}, a wait: {e}"))
}

/// Its positions are sound, the objective in place is one of them, and its capabilities
/// survive JSON.
pub fn capabilities_are_sound(turret: &dyn ObjectiveTurret, net: Duration) {
    let caps = turret.capabilities();
    caps.check().expect("a turret's positions are sound");
    let json = serde_json::to_string(&caps).expect("capabilities are JSON");
    assert_eq!(
        serde_json::from_str::<TurretCapabilities>(&json).expect("and back"),
        caps
    );
    let reading = still(turret, net, "to begin with");
    if let Some(o) = reading.objective {
        assert!(
            caps.positions.contains(&o),
            "the objective in place is one of its own: {o:?}"
        );
    }
}

/// Each objective selected is in place once the turret is still, and it says so; a
/// motorised turret says it turned.
pub fn selecting_puts_each_objective_in_place(turret: &dyn ObjectiveTurret, net: Duration) {
    let caps = turret.capabilities();
    for o in caps.positions.iter().rev() {
        let events = turret.subscribe();
        turret.select(&o.name).expect("a selection");
        let reading = still(turret, net, "after a selection");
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

/// A name it doesn't have is refused: nothing changes, and nothing is said.
pub fn an_objective_it_doesnt_have_is_refused(turret: &dyn ObjectiveTurret, net: Duration) {
    let caps = turret.capabilities();
    turret.select(&caps.positions[0].name).expect("a selection");
    let before = still(turret, net, "after a selection");
    let events = turret.subscribe();
    assert_eq!(
        turret.select("no such objective").err().map(|e| e.kind()),
        Some(ErrorKind::NotFound),
        "an objective it doesn't have"
    );
    assert_eq!(
        still(turret, net, "after a refusal"),
        before,
        "a refusal changes nothing"
    );
    let seen: Vec<TurretEvent> = events.try_iter().collect();
    assert!(seen.is_empty(), "a refusal says nothing: {seen:?}");
}

/// A wait whose cancel has come, during a turn, ends at once as cancelled; or, if the turn
/// has ended by then, gives the objective in place.
pub fn a_cancel_ends_a_wait(turret: &dyn ObjectiveTurret, net: Duration) {
    let caps = turret.capabilities();
    let Some(last) = caps.positions.last() else {
        return;
    };
    turret.select(&caps.positions[0].name).expect("a selection");
    still(turret, net, "after a selection");
    turret.select(&last.name).expect("a selection");
    let cancel = Cancel::new();
    cancel.cancel();
    let waited = turret.wait(net, &cancel);
    still(turret, net, "after a selection");
    match waited {
        Err(e) => assert_eq!(
            e.kind(),
            ErrorKind::Cancelled,
            "a cancelled wait ends at once, as cancelled: {e}"
        ),
        Ok(reading) => assert_eq!(
            (reading.objective.as_ref(), reading.turning_to),
            (Some(last), None),
            "a cancelled wait ends at once, as cancelled, while the turret turns"
        ),
    }
}

#[cfg(test)]
mod tests {
    //! The suite's own tests: a turret flawed on purpose, in one way for each check, fails it.
    use super::*;
    use crate::contract::WAIT;
    use crate::fake::objective::FakeTurret;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};
    use tetera_core::{Cancel, Result, SystemClock};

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
        /// A cancelled wait gives its reading, as if the turn had ended.
        CancelReadsAsDone,
        /// It says it turned to the objective in place, when refusing a name.
        SaysRefusals,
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
                Flaw::SaysRefusals if !names.iter().any(|n| n == name) => {
                    if let Some(o) = self.turret.reading()?.objective {
                        self.turret.select(&o.name)?;
                        self.turret.wait(WAIT, &Cancel::new())?;
                    }
                    self.turret.select(name)
                }
                _ => self.turret.select(name),
            }
        }

        fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<TurretReading> {
            if self.flaw == Flaw::CancelReadsAsDone && cancel.is_cancelled() {
                return self.turret.reading();
            }
            self.turret.wait(timeout, cancel)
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
        capabilities_are_sound(&flawed(Flaw::NoPositions), WAIT);
    }

    #[test]
    #[should_panic(expected = "the objective selected is in place")]
    fn a_turret_that_turns_to_the_wrong_objective_fails() {
        selecting_puts_each_objective_in_place(&flawed(Flaw::OffByOne), WAIT);
    }

    #[test]
    #[should_panic(expected = "it says 50x is in place")]
    fn a_silent_turret_fails() {
        selecting_puts_each_objective_in_place(&flawed(Flaw::Silent), WAIT);
    }

    #[test]
    #[should_panic(expected = "an objective it doesn't have")]
    fn a_turret_that_takes_any_name_fails() {
        an_objective_it_doesnt_have_is_refused(&flawed(Flaw::TakesAnyName), WAIT);
    }

    #[test]
    #[should_panic(expected = "a refusal says nothing")]
    fn a_turret_that_says_a_refusal_fails() {
        an_objective_it_doesnt_have_is_refused(&flawed(Flaw::SaysRefusals), WAIT);
    }

    #[test]
    #[should_panic(expected = "a cancelled wait ends at once")]
    fn a_turret_whose_cancelled_wait_reads_as_done_fails() {
        a_cancel_ends_a_wait(&flawed(Flaw::CancelReadsAsDone), WAIT);
    }
}
