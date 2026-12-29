//! The three workflows' settings, each at [`VERSION`], with their limits, and the problems
//! each refuses before it moves anything.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::core::{Error, Result};
use tetera_imaging::focus::Measure;

/// The settings' version, each workflow's.
pub const VERSION: u32 = 1;

/// The most an autofocus's range reaches, µm: 2 mm, a fifth of the simulated stage's travel.
pub const MOST_RANGE_UM: f64 = 2_000.0;

/// The least step, µm.
pub const LEAST_STEP_UM: f64 = 0.05;

/// The most planes in a basic stack.
pub const MOST_PLANES: u32 = 1_001;

/// The most a stack's step is, µm.
pub const MOST_STEP_UM: f64 = 500.0;

/// The most take-up, µm.
pub const MOST_TAKE_UP_UM: f64 = 500.0;

/// How autofocus searches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Sweeps through the range while frames stream, then finely about the sharpest part:
    /// the default.
    #[default]
    Fast,
    /// Steps through the range, a still frame at each, then finer steps about the sharpest
    /// part.
    Looping,
}

/// What a run of `autofocus` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AutofocusSettings {
    /// How it searches.
    pub mode: Mode,
    /// The measure of sharpness.
    pub measure: Measure,
    /// How far it searches, µm, centred on where the stage stands: half below it, half above.
    #[schemars(range(min = 0.1, max = 2000.0))]
    pub range_um: f64,
    /// The coarse pass's step, µm: between frames as it sweeps, or between its steps.
    #[schemars(range(min = 0.05, max = 2000.0))]
    pub step_um: f64,
    /// How far the fine pass reaches, µm, centred on the coarse pass's focus.
    #[schemars(range(min = 0.05, max = 2000.0))]
    pub fine_range_um: f64,
    /// The fine pass's step, µm.
    #[schemars(range(min = 0.05, max = 2000.0))]
    pub fine_step_um: f64,
    /// How far below each position the stage goes first, µm, so that it reaches it from below
    /// and the play in its drive is taken up: more than its backlash.
    #[schemars(range(min = 0.0, max = 500.0))]
    pub take_up_um: f64,
}

impl Default for AutofocusSettings {
    /// A fast search through 120 µm, frames 4 µm apart, then through 24 µm, frames 1 µm apart,
    /// by the normalised variance, taking up 10 µm: the simulator's 10× in focus from 50 µm
    /// out.
    fn default() -> Self {
        Self {
            mode: Mode::Fast,
            measure: Measure::default(),
            range_um: 120.0,
            step_um: 4.0,
            fine_range_um: 24.0,
            fine_step_um: 1.0,
            take_up_um: 10.0,
        }
    }
}

impl AutofocusSettings {
    /// What is wrong with them, each said: none if they can run.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let length = |problems: &mut Vec<String>, name: &str, v: f64, least: f64| {
            if !(v.is_finite() && (least..=MOST_RANGE_UM).contains(&v)) {
                problems.push(format!("{name} is {least} to {MOST_RANGE_UM} µm, not {v}"));
            }
        };
        length(&mut problems, "the range", self.range_um, 0.1);
        length(&mut problems, "the step", self.step_um, LEAST_STEP_UM);
        length(
            &mut problems,
            "the fine range",
            self.fine_range_um,
            LEAST_STEP_UM,
        );
        length(
            &mut problems,
            "the fine step",
            self.fine_step_um,
            LEAST_STEP_UM,
        );
        if self.step_um > self.range_um {
            problems.push(format!(
                "the step, {} µm, is longer than the range, {} µm",
                self.step_um, self.range_um
            ));
        }
        if self.fine_step_um > self.fine_range_um {
            problems.push(format!(
                "the fine step, {} µm, is longer than the fine range, {} µm",
                self.fine_step_um, self.fine_range_um
            ));
        }
        take_up(&mut problems, self.take_up_um);
        problems
    }

    /// Refused, saying what is wrong, unless they can run.
    pub fn check(&self) -> Result<()> {
        refuse(self.problems())
    }
}

/// Where a basic stack's planes lie about where the stage stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Starting where it stands, going up.
    Start,
    /// Centred on where it stands: the default.
    #[default]
    Centre,
    /// Ending where it stands.
    End,
}

/// What a run of `z_stack` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ZStackSettings {
    /// How many planes.
    #[schemars(range(min = 1, max = 1001))]
    pub planes: u32,
    /// The step between planes, µm.
    #[schemars(range(min = 0.05, max = 500.0))]
    pub step_um: f64,
    /// Where the planes lie about where the stage stands.
    pub origin: Origin,
    /// How far below the first plane the stage goes first, µm, so that it climbs to it.
    #[schemars(range(min = 0.0, max = 500.0))]
    pub take_up_um: f64,
    /// Its dataset's name: by the time of its first frame if empty.
    pub name: String,
}

impl Default for ZStackSettings {
    /// Nine planes 2 µm apart, centred on the stage, taking up 10 µm.
    fn default() -> Self {
        Self {
            planes: 9,
            step_um: 2.0,
            origin: Origin::Centre,
            take_up_um: 10.0,
            name: String::new(),
        }
    }
}

impl ZStackSettings {
    /// What is wrong with them, each said: none if they can run.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !(1..=MOST_PLANES).contains(&self.planes) {
            problems.push(format!(
                "a stack has 1 to {MOST_PLANES} planes, not {}",
                self.planes
            ));
        }
        step(&mut problems, self.step_um);
        take_up(&mut problems, self.take_up_um);
        problems
    }

    /// Refused, saying what is wrong, unless they can run.
    pub fn check(&self) -> Result<()> {
        refuse(self.problems())
    }
}

/// What a run of `smart_stack` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SmartStackSettings {
    /// How many planes it keeps, centred on the one in focus: odd, at most `window`.
    #[schemars(range(min = 1, max = 9))]
    pub planes: u32,
    /// How many of the latest planes it judges together: odd, 3 to 9.
    #[schemars(range(min = 3, max = 9))]
    pub window: u32,
    /// The step between planes, µm.
    #[schemars(range(min = 0.05, max = 500.0))]
    pub step_um: f64,
    /// The measure of sharpness.
    pub measure: Measure,
    /// Whether it keeps the planes about the sharpest even when it finds no focus.
    pub save_on_failure: bool,
    /// How far below its first plane the stage goes first, µm, so that it climbs to it.
    #[schemars(range(min = 0.0, max = 500.0))]
    pub take_up_um: f64,
    /// Its dataset's name: by the time of its first frame if empty.
    pub name: String,
}

impl Default for SmartStackSettings {
    /// The plane in focus alone, judged nine at a time, 2 µm apart, by the normalised
    /// variance, nothing kept without a focus, taking up 10 µm.
    fn default() -> Self {
        Self {
            planes: 1,
            window: 9,
            step_um: 2.0,
            measure: Measure::default(),
            save_on_failure: false,
            take_up_um: 10.0,
            name: String::new(),
        }
    }
}

impl SmartStackSettings {
    /// What is wrong with them, each said: none if they can run. Even counts, and more planes
    /// than the window, are raised to the next odd count and lowered to the window as it runs,
    /// as microscope's are, and its log says so.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !(1..=9).contains(&self.planes) {
            problems.push(format!(
                "a smart stack keeps 1 to 9 planes, not {}",
                self.planes
            ));
        }
        if !(3..=9).contains(&self.window) {
            problems.push(format!(
                "a smart stack judges 3 to 9 planes together, not {}",
                self.window
            ));
        }
        step(&mut problems, self.step_um);
        take_up(&mut problems, self.take_up_um);
        problems
    }

    /// Refused, saying what is wrong, unless they can run.
    pub fn check(&self) -> Result<()> {
        refuse(self.problems())
    }
}

/// A stack's step, said if it is wrong.
fn step(problems: &mut Vec<String>, step: f64) {
    if !(step.is_finite() && (LEAST_STEP_UM..=MOST_STEP_UM).contains(&step)) {
        problems.push(format!(
            "a stack's step is {LEAST_STEP_UM} to {MOST_STEP_UM} µm, not {step}"
        ));
    }
}

/// A take-up, said if it is wrong.
fn take_up(problems: &mut Vec<String>, take_up: f64) {
    if !(take_up.is_finite() && (0.0..=MOST_TAKE_UP_UM).contains(&take_up)) {
        problems.push(format!(
            "the take-up is 0 to {MOST_TAKE_UP_UM} µm, not {take_up}"
        ));
    }
}

/// `problems` as one error, if there are any.
fn refuse(problems: Vec<String>) -> Result<()> {
    match problems.as_slice() {
        [] => Ok(()),
        problems => Err(Error::invalid_argument(problems.join("; "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_run() {
        assert_eq!(
            AutofocusSettings::default().problems(),
            Vec::<String>::new()
        );
        assert_eq!(ZStackSettings::default().problems(), Vec::<String>::new());
        assert_eq!(
            SmartStackSettings::default().problems(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn what_cant_run_is_refused_saying_why() {
        let base = AutofocusSettings::default();
        for (bad, says) in [
            (
                AutofocusSettings {
                    range_um: 0.0,
                    ..base.clone()
                },
                "the range",
            ),
            (
                AutofocusSettings {
                    range_um: f64::NAN,
                    ..base.clone()
                },
                "the range",
            ),
            (
                AutofocusSettings {
                    range_um: 2_001.0,
                    ..base.clone()
                },
                "the range",
            ),
            (
                AutofocusSettings {
                    step_um: 0.0,
                    ..base.clone()
                },
                "the step",
            ),
            (
                AutofocusSettings {
                    step_um: 121.0,
                    ..base.clone()
                },
                "longer than the range",
            ),
            (
                AutofocusSettings {
                    fine_range_um: -1.0,
                    ..base.clone()
                },
                "the fine range",
            ),
            (
                AutofocusSettings {
                    fine_step_um: 0.01,
                    ..base.clone()
                },
                "the fine step",
            ),
            (
                AutofocusSettings {
                    fine_step_um: 25.0,
                    ..base.clone()
                },
                "longer than the fine range",
            ),
            (
                AutofocusSettings {
                    take_up_um: -1.0,
                    ..base.clone()
                },
                "take-up",
            ),
            (
                AutofocusSettings {
                    take_up_um: f64::INFINITY,
                    ..base.clone()
                },
                "take-up",
            ),
        ] {
            let e = bad.check().unwrap_err();
            assert!(e.message().contains(says), "{bad:?}: {e}");
        }
        // Steps as long as their ranges run.
        let edge = AutofocusSettings {
            step_um: 120.0,
            fine_step_um: 24.0,
            take_up_um: 0.0,
            ..base
        };
        assert!(edge.check().is_ok());
        let stack = ZStackSettings::default();
        for bad in [
            ZStackSettings {
                planes: 0,
                ..stack.clone()
            },
            ZStackSettings {
                planes: 1_002,
                ..stack.clone()
            },
            ZStackSettings {
                step_um: 0.0,
                ..stack.clone()
            },
            ZStackSettings {
                take_up_um: -0.1,
                ..stack.clone()
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        let smart = SmartStackSettings::default();
        for bad in [
            SmartStackSettings {
                planes: 0,
                ..smart.clone()
            },
            SmartStackSettings {
                planes: 10,
                ..smart.clone()
            },
            SmartStackSettings {
                window: 2,
                ..smart.clone()
            },
            SmartStackSettings {
                window: 10,
                ..smart.clone()
            },
            SmartStackSettings {
                step_um: f64::NAN,
                ..smart.clone()
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        // Even counts run, made odd as it runs.
        assert!(
            SmartStackSettings {
                planes: 4,
                window: 8,
                ..smart
            }
            .check()
            .is_ok()
        );
    }

    #[test]
    fn they_read_from_json_with_their_defaults_and_refuse_strangers() {
        let read: AutofocusSettings =
            serde_json::from_value(serde_json::json!({"mode": "looping", "range_um": 60.0}))
                .unwrap();
        assert_eq!(read.mode, Mode::Looping);
        assert_eq!(read.range_um, 60.0);
        assert_eq!(read.step_um, AutofocusSettings::default().step_um);
        assert_eq!(
            serde_json::to_value(AutofocusSettings::default()).unwrap()["measure"],
            "normalised_variance"
        );
        assert!(
            serde_json::from_value::<AutofocusSettings>(serde_json::json!({"rnage_um": 1.0}))
                .is_err()
        );
        let origin: ZStackSettings =
            serde_json::from_value(serde_json::json!({"origin": "end"})).unwrap();
        assert_eq!(origin.origin, Origin::End);
    }
}
