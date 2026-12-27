//! Objectives: the turret's positions, each an objective with its magnification, numerical
//! aperture and pixel size; the trait every turret implements; and [`ManualTurret`], turned
//! by hand, where the user says which objective is in place. The rules every device keeps
//! are ADR-0008's.

use crate::event::Events;
use crate::problem::{Problem, refuse};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::sync::mpsc::Receiver;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tetera_core::{Cancel, Error, ErrorKind, Result, Um};

/// An objective, as the instrument's configuration describes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Objective {
    /// The name the user knows it by, such as `10x`.
    pub name: String,
    /// Its maker and model.
    pub model: String,
    /// Its magnification, with the tube lens it was made for.
    pub magnification: f64,
    /// Its numerical aperture. It is dry, so below 1.
    pub numerical_aperture: f64,
    /// From its front to the sample in focus, in mm.
    pub working_distance_mm: f64,
    /// The size at the sample of one of the camera's pixels, unbinned, seen through it, in
    /// µm: the nominal one, until a calibration measures it.
    pub pixel_size: Um,
}

/// What a turret can do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TurretCapabilities {
    /// Its maker and model.
    pub model: String,
    /// Its positions, in order, each holding an objective.
    pub positions: Vec<Objective>,
    /// Whether it turns itself; if not, the user turns it, or swaps the objective, and says
    /// which is in place.
    pub motorised: bool,
}

impl TurretCapabilities {
    /// Everything wrong with its positions, each by its path in them, such as
    /// `positions[1].numerical_aperture`: it has one, and every objective is sound and named
    /// once. None if they are sound.
    pub fn problems(&self) -> Vec<Problem> {
        if self.positions.is_empty() {
            return vec![Problem::new("positions", "the turret has none")];
        }
        let mut problems = Vec::new();
        let above_zero = |v: f64| v.is_finite() && v > 0.0;
        for (i, o) in self.positions.iter().enumerate() {
            let mut bad = |field: &str, why: String| {
                problems.push(Problem::new(format!("positions[{i}].{field}"), why));
            };
            if o.name.trim().is_empty() {
                bad("name", "it has no name".into());
            } else if self.positions[..i].iter().any(|p| p.name == o.name) {
                bad("name", format!("{:?} is named twice", o.name));
            }
            if !above_zero(o.magnification) {
                bad(
                    "magnification",
                    format!("{} isn't above zero", o.magnification),
                );
            }
            if !(o.numerical_aperture > 0.0 && o.numerical_aperture < 1.0) {
                bad(
                    "numerical_aperture",
                    format!(
                        "{} isn't between 0 and 1, as a dry objective's is",
                        o.numerical_aperture
                    ),
                );
            }
            if !above_zero(o.working_distance_mm) {
                bad(
                    "working_distance_mm",
                    format!("{} mm isn't above zero", o.working_distance_mm),
                );
            }
            if !above_zero(o.pixel_size.um()) {
                bad(
                    "pixel_size",
                    format!("{} µm isn't above zero", o.pixel_size.um()),
                );
            }
        }
        problems
    }

    /// Whether its positions are sound: an [`ErrorKind::InvalidArgument`] error naming every
    /// problem ([`TurretCapabilities::problems`]) if they aren't. Every turret checks the
    /// objectives it is given with this.
    pub fn check(&self) -> Result<()> {
        refuse(&self.problems())
    }

    /// The objective named `name`.
    pub fn get(&self, name: &str) -> Result<&Objective> {
        self.positions
            .iter()
            .find(|o| o.name == name)
            .ok_or_else(|| {
                Error::not_found(format!(
                    "the turret has no objective named {name:?}, only {}",
                    self.names().join(", ")
                ))
            })
    }

    /// Its objectives' names, in order.
    pub fn names(&self) -> Vec<&str> {
        self.positions.iter().map(|o| o.name.as_str()).collect()
    }
}

/// Which objective a turret has in place, and which it is turning to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurretReading {
    /// The objective in place: none while it turns, or before the user has said.
    pub objective: Option<Objective>,
    /// The name of the objective it is turning to, while it turns.
    pub turning_to: Option<String>,
}

/// What a turret tells its subscribers.
///
/// A 1.x may add an event (ADR-0035). So a match outside this crate has an arm for one it
/// doesn't know:
///
/// ```
/// use tetera_hal::TurretEvent;
///
/// fn said(event: &TurretEvent) -> &'static str {
///     match event {
///         TurretEvent::Turning { .. } => "turning",
///         TurretEvent::InPlace { .. } => "in place",
///         TurretEvent::Error { .. } => "failed",
///         _ => "another event",
///     }
/// }
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_hal::TurretEvent;
/// # fn said(event: &TurretEvent) -> &'static str {
/// match event {
///     TurretEvent::Turning { .. } => "turning",
///     TurretEvent::InPlace { .. } => "in place",
///     TurretEvent::Error { .. } => "failed",
/// }
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
#[non_exhaustive]
pub enum TurretEvent {
    /// It began turning to the objective named `to`.
    Turning {
        /// The objective's name.
        to: String,
    },
    /// This objective is in place.
    InPlace {
        /// The objective.
        objective: Objective,
    },
    /// It failed.
    Error {
        /// The kind of failure.
        kind: ErrorKind,
        /// What went wrong.
        message: String,
    },
}

/// An objective turret, shared by every thread that uses it. Its methods block only as long
/// as it takes to answer, except `wait`.
///
/// Errors: an objective it doesn't have is [`ErrorKind::NotFound`], as for the camera's
/// features; a turn while it turns is [`ErrorKind::Busy`]; a fault, or a turret that has
/// gone, is [`ErrorKind::Hardware`]. A refused call changes nothing, and sends no event.
pub trait ObjectiveTurret: Send + Sync {
    /// What it can do.
    fn capabilities(&self) -> TurretCapabilities;

    /// Which objective is in place.
    fn reading(&self) -> Result<TurretReading>;

    /// Starts turning to the objective named `name`, or, turned by hand, records that the
    /// user has put it in place. A name it doesn't have is refused (`NotFound`), as is a
    /// turn while it turns (`Busy`).
    fn select(&self, name: &str) -> Result<()>;

    /// Waits until it is still, and gives its reading then; at once if it is. Past
    /// `timeout`, by the turret's clock, it is [`ErrorKind::Timeout`]; once `cancel` is
    /// cancelled, [`ErrorKind::Cancelled`]. Once it has returned, the events up to it have
    /// been sent, and the turret says nothing more until another turn.
    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<TurretReading>;

    /// A channel of its events from now on.
    fn subscribe(&self) -> Receiver<TurretEvent>;

    /// The turret as its own type, for a crate that knows its kind: a simulator's controls,
    /// or a driver's own features. `None` unless the implementation offers it, as
    /// `Some(self)`, which [`FakeTurret`](crate::fake::FakeTurret) does, and
    /// [`ManualTurret`] doesn't. Never for what this trait already says (ADR-0008, rule 9);
    /// [`Stage::as_any`](crate::Stage::as_any) shows its use.
    fn as_any(&self) -> Option<&dyn Any> {
        None
    }
}

/// A turret turned by hand, or a single mount whose objectives are swapped by hand: the user
/// says which is in place. None is known to begin with.
#[derive(Debug)]
pub struct ManualTurret {
    capabilities: TurretCapabilities,
    in_place: Mutex<Option<Objective>>,
    events: Events<TurretEvent>,
}

impl ManualTurret {
    /// A turret named `model`, with the objectives in `positions`, once they are checked.
    pub fn new(model: impl Into<String>, positions: Vec<Objective>) -> Result<Self> {
        let capabilities = TurretCapabilities {
            model: model.into(),
            positions,
            motorised: false,
        };
        capabilities.check()?;
        Ok(Self {
            capabilities,
            in_place: Mutex::new(None),
            events: Events::default(),
        })
    }
}

impl ObjectiveTurret for ManualTurret {
    fn capabilities(&self) -> TurretCapabilities {
        self.capabilities.clone()
    }

    fn reading(&self) -> Result<TurretReading> {
        Ok(TurretReading {
            objective: self
                .in_place
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            turning_to: None,
        })
    }

    fn select(&self, name: &str) -> Result<()> {
        let objective = self.capabilities.get(name)?.clone();
        *self.in_place.lock().unwrap_or_else(PoisonError::into_inner) = Some(objective.clone());
        self.events.emit(TurretEvent::InPlace { objective });
        Ok(())
    }

    fn wait(&self, _timeout: Duration, _cancel: &Cancel) -> Result<TurretReading> {
        self.reading()
    }

    fn subscribe(&self) -> Receiver<TurretEvent> {
        self.events.subscribe()
    }
}

/// Mitutoyo's four M Plan Apo objectives, for a 200 mm tube lens, with their pixel sizes
/// for the MIChrome 20's 2.4 µm pixels: the instrument's, and the fakes'.
pub fn mitutoyo_plan_apo() -> Vec<Objective> {
    [
        (5.0, 0.14, 34.0),
        (10.0, 0.28, 33.5),
        (20.0, 0.42, 20.0),
        (50.0, 0.55, 13.0),
    ]
    .into_iter()
    .map(
        |(magnification, numerical_aperture, working_distance_mm)| Objective {
            name: format!("{magnification}x"),
            model: format!("Mitutoyo M Plan Apo {magnification}X"),
            magnification,
            numerical_aperture,
            working_distance_mm,
            pixel_size: Um(2.4 / magnification),
        },
    )
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{WAIT, objective as contract};

    fn caps(positions: Vec<Objective>) -> TurretCapabilities {
        TurretCapabilities {
            model: "a turret".into(),
            positions,
            motorised: false,
        }
    }

    #[test]
    fn the_mitutoyo_objectives_are_sound() {
        let four = caps(mitutoyo_plan_apo());
        four.check().unwrap();
        assert_eq!(four.names(), ["5x", "10x", "20x", "50x"]);
        let twenty = four.get("20x").unwrap();
        assert_eq!(
            (twenty.numerical_aperture, twenty.pixel_size),
            (0.42, Um(0.12))
        );
        let e = four.get("40x").unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
        assert!(
            e.message()
                .contains("the turret has no objective named \"40x\", only 5x, 10x, 20x, 50x"),
            "{e}"
        );
    }

    #[test]
    fn each_thing_wrong_with_a_turret_is_said() {
        let ten = || mitutoyo_plan_apo().swap_remove(1);
        let with = |f: &dyn Fn(&mut Objective)| {
            let mut o = ten();
            f(&mut o);
            caps(vec![o])
        };
        for (turret, says) in [
            (caps(vec![]), "positions: the turret has none"),
            (
                with(&|o| o.name = " ".into()),
                "positions[0].name: it has no name",
            ),
            (
                caps(vec![ten(), ten()]),
                "positions[1].name: \"10x\" is named twice",
            ),
            (
                with(&|o| o.magnification = 0.0),
                "positions[0].magnification: 0 isn't above zero",
            ),
            (
                with(&|o| o.magnification = f64::INFINITY),
                "positions[0].magnification: inf isn't above zero",
            ),
            (
                with(&|o| o.numerical_aperture = 0.0),
                "positions[0].numerical_aperture: 0 isn't between 0 and 1, as a dry objective's is",
            ),
            (
                with(&|o| o.numerical_aperture = 1.0),
                "positions[0].numerical_aperture: 1 isn't",
            ),
            (
                with(&|o| o.numerical_aperture = f64::NAN),
                "positions[0].numerical_aperture: NaN isn't",
            ),
            (
                with(&|o| o.working_distance_mm = -1.0),
                "positions[0].working_distance_mm: -1 mm isn't above zero",
            ),
            (
                with(&|o| o.pixel_size = Um(0.0)),
                "positions[0].pixel_size: 0 µm isn't above zero",
            ),
            (
                with(&|o| o.pixel_size = Um(f64::NAN)),
                "positions[0].pixel_size: NaN µm",
            ),
            (
                with(&|o| {
                    o.name = String::new();
                    o.pixel_size = Um(-1.0);
                }),
                "positions[0].name: it has no name; positions[0].pixel_size: -1 µm",
            ),
        ] {
            let e = turret.check().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert!(e.message().starts_with(says), "{e}");
        }
        assert!(caps(mitutoyo_plan_apo()).problems().is_empty());
        let two = caps(vec![ten(), ten()]).problems();
        assert_eq!(
            two,
            [Problem::new("positions[1].name", "\"10x\" is named twice")]
        );
        let json = r#"{"model":"m","positions":[],"motorised":false,"zoom":2}"#;
        let e = serde_json::from_str::<TurretCapabilities>(json).unwrap_err();
        assert!(e.to_string().contains("unknown field `zoom`"), "{e}");
    }

    #[test]
    fn the_user_says_which_objective_is_in_place() {
        let by_hand = || ManualTurret::new("by hand", mitutoyo_plan_apo()).unwrap();
        contract::all(&|| Box::new(by_hand()), WAIT);
        let turret = ManualTurret::new("by hand", mitutoyo_plan_apo()).unwrap();
        assert!(!turret.capabilities().motorised);
        let events = turret.subscribe();
        assert_eq!(
            turret.reading().unwrap().objective,
            None,
            "none known, to begin with"
        );
        turret.select("20x").unwrap();
        assert_eq!(
            turret
                .wait(Duration::ZERO, &Cancel::new())
                .unwrap()
                .objective
                .unwrap()
                .name,
            "20x"
        );
        assert_eq!(
            turret.select("40x").unwrap_err().kind(),
            ErrorKind::NotFound
        );
        assert_eq!(
            turret.reading().unwrap().objective.unwrap().name,
            "20x",
            "unchanged"
        );
        let seen: Vec<TurretEvent> = events.try_iter().collect();
        assert!(
            matches!(&seen[..], [TurretEvent::InPlace { objective }] if objective.name == "20x")
        );
        let json = serde_json::to_string(&TurretEvent::Turning { to: "5x".into() }).unwrap();
        assert_eq!(json, r#"{"event":"turning","to":"5x"}"#);
        let e = ManualTurret::new("empty", vec![]).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    }
}
