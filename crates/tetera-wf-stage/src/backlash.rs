//! The workflow `backlash`: the motion the stage loses turning back, along x and y, by
//! registration, with its compensation off (ADR-0044). Kept for the app to set as the
//! `stage` owner's `backlash_steps`, with the user's word (ADR-0039, 10).
//!
//! Along each axis, a probe ([`crate::probe`]) sizes a move of [`MOVE_SHARE`] of the image's
//! shorter side. Each turn moves one way, a move at a time, each registered against the
//! frame before, until a move shows all of itself in the image: the motion lost on that turn
//! is the moves' sum less the image's. The first, up the axis, takes up the slack, and isn't
//! counted, as its loss depends on where the drive stood. Then turns go down the axis and up
//! it in turn, and their median is the axis's backlash. It focuses first, where it can; where
//! that fails, it measures all the same, by the image, and its summary says so.

use crate::probe::{Probe, probe};
use crate::range::{MAX_SIDESTEPS, put_back, trusted};
use crate::rig::{Focused, Rig, across, um};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tetera_calibration::stage::{AxisBacklash, MeasuredBacklash, StageCalibration, StageId};
use tetera_ext_api::core::{Error, Result, StagePos};
use tetera_ext_api::hal::stage::{Axis, Backlash, Stage};
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::ui::panel::{Button, Integer, Number, Toggle};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::workflow::parse;
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor};

/// The workflow's ID.
pub const BACKLASH: &str = "backlash";

/// The settings' version.
pub const VERSION: u32 = 1;

/// A move, as a share of the image's shorter side: or less, within registration's reach
/// ([`REACH_USE`](crate::REACH_USE)).
pub const MOVE_SHARE: f64 = 0.10;

/// The share of a move the image must show for the slack to have been taken up before it:
/// all of it, to a tenth, as the image's noise allows.
pub const FULL: f64 = 0.9;

/// The most moves a turn makes: one the image never follows in as many is refused, as the
/// stage may be against an end of its travel, or lose more turning than twice the image's
/// shorter side.
pub const MAX_TURN_MOVES: usize = 20;

/// The most turns each way.
pub const MOST_TURNS: u32 = 10;

/// What the app says `backlash` does.
const BLURB: &str = "Measures how far the stage loses its motion turning back, along x and y, \
                     by the image, for the stage's backlash compensation.";

/// What a run of `backlash` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct BacklashSettings {
    /// Turns each way along each axis, their median the backlash: 2.
    pub turns: u32,
    /// The probe's first move, µm, doubled until the image shows it: 2, or a step of the
    /// stage's where that is longer, as a shorter move may not move it at all.
    pub probe_um: f64,
    /// Whether it focuses first, where `autofocus` is registered: on.
    pub autofocus: bool,
}

impl Default for BacklashSettings {
    fn default() -> Self {
        Self {
            turns: 2,
            probe_um: 2.0,
            autofocus: true,
        }
    }
}

impl BacklashSettings {
    /// What is wrong with them, each said: none if they can run.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !(1..=MOST_TURNS).contains(&self.turns) {
            problems.push(format!("turns: 1 to {MOST_TURNS}, not {}", self.turns));
        }
        if !(self.probe_um.is_finite() && self.probe_um > 0.0 && self.probe_um <= 1_000.0) {
            problems.push(format!(
                "probe_um: above 0, to 1,000, not {}",
                self.probe_um
            ));
        }
        problems
    }

    /// Refused, saying what is wrong, unless they can run.
    pub fn check(&self) -> Result<()> {
        match self.problems().as_slice() {
            [] => Ok(()),
            problems => Err(Error::invalid_argument(problems.join("; "))),
        }
    }
}

/// The workflow `backlash`.
pub(crate) struct BacklashWorkflow {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl BacklashWorkflow {
    /// `backlash`.
    pub(crate) fn new() -> Result<Self> {
        let settings = Settings::typed::<BacklashSettings>(VERSION)?;
        let descriptor = WorkflowDescriptor::new(
            BACKLASH,
            "Backlash",
            Category::Calibration,
            settings.schema().clone(),
        )
        .blurb(BLURB)
        .panel(Panel::new(vec![
            Integer::new("turns", "Turns each way")
                .range(1, i64::from(MOST_TURNS))
                .into(),
            Number::new("probe_um", "First probe move")
                .unit("µm")
                .range(0.01, 1_000.0)
                .into(),
            Toggle::new("autofocus", "Focus first").into(),
            Button::new("run", "Measure the backlash").into(),
        ]));
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for BacklashWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<BacklashSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: BacklashSettings = parse(settings)?;
        settings.check()?;
        let (measured, focused) = measure(ctx, &settings)?;
        let output = serde_json::to_value(&measured)
            .map_err(|e| Error::internal(format!("the backlash as JSON: {e}")))?;
        Ok(JobResult::summary(summary(&measured, focused)).with_output(output))
    }
}

/// What a run says it measured: each axis's loss, in µm and in the stage's steps; and that
/// it measured without focusing first, where its focus failed.
fn summary(measured: &MeasuredBacklash, focused: Focused) -> String {
    let axis = |name: &str, a: &AxisBacklash| {
        let steps = if a.steps == 1 { "step" } else { "steps" };
        format!("{name} loses {}, {} {steps}", um(a.um), a.steps)
    };
    let mut said = format!(
        "Turning back, {}; {}",
        axis("x", &measured.x),
        axis("y", &measured.y)
    );
    if focused == Focused::Failed {
        said.push_str("; measured without focusing first, as autofocus failed");
    }
    said
}

/// The backlash measured, and kept in the record, from where the stage stands; and what its
/// focus there came to.
fn measure(ctx: &Context, settings: &BacklashSettings) -> Result<(MeasuredBacklash, Focused)> {
    let rig = Rig::new(ctx, settings.autofocus)?;
    let setup = rig.setup()?;
    let stage = StageId::of(&rig.caps);
    let off = Uncompensated::new(rig.stage.clone())?;
    ctx.progress(Progress::new("Focusing where it starts").with_fraction(0.0));
    let focused = rig.focused()?;
    let start = rig.reading()?.position;
    let measured = (|| {
        let x = axis_backlash(&rig, Axis::X, start, settings)?;
        let y = axis_backlash(&rig, Axis::Y, start, settings)?;
        Ok((x, y))
    })();
    // The compensation back first, then the stage back where it started.
    let restored = off.restore();
    let (x, y) = measured.inspect_err(|e| put_back(&rig, start, e))?;
    restored?;
    rig.move_to(start)?;
    let measured = MeasuredBacklash {
        setup,
        made: ctx.clock().utc(),
        x,
        y,
    };
    let store = &**ctx.settings();
    let mut record = StageCalibration::load_or_new(store, &stage)?;
    record.backlash = Some(measured.clone());
    record.save(store)?;
    Ok((measured, focused))
}

/// The backlash along `axis`, from `start`.
fn axis_backlash(
    rig: &Rig,
    axis: Axis,
    start: StagePos,
    settings: &BacklashSettings,
) -> Result<AxisBacklash> {
    let name = axis.name();
    let base = if axis == Axis::X { 0.0 } else { 0.5 };
    let progress = |done: usize, total: usize, said: &str| {
        rig.ctx.progress(
            Progress::new(format!("{name}: {said}"))
                .in_phase(name)
                .with_fraction(base + 0.5 * done as f64 / (total + 1) as f64)
                .with_items(done as u64, Some(total as u64)),
        );
    };
    let total = 2 * settings.turns as usize;
    progress(0, total, "probing how the image moves");
    let probe = probe(rig, axis, start, settings.probe_um)?;
    let step = probe.measured_um(MOVE_SHARE);
    let side = probe.share_um(1.0);
    rig.move_to(start)?;
    // The slack taken up moving up, by a turn not counted; then down and up in turn. A turn
    // the image can't follow is made again from a fresh field, after the slack is taken up
    // the other way there, also not counted.
    let (mut turns, mut sidesteps) = (Vec::new(), 0);
    let (mut direction, mut counted) = (1.0, false);
    while turns.len() < total {
        let way = if direction > 0.0 { "up" } else { "down" };
        let said = if counted {
            format!("turning {way}")
        } else {
            format!("taking up the slack, moving {way}")
        };
        progress(turns.len(), total, &said);
        match turn(rig, axis, &probe, direction, step)? {
            Some(lost) => {
                if counted {
                    turns.push(lost);
                }
                (direction, counted) = (-direction, true);
            }
            None => {
                if sidesteps == MAX_SIDESTEPS {
                    let here = rig.reading()?.position;
                    return Err(Error::invalid_argument(format!(
                        "the image has too little detail to follow along {name} at x {}, \
                         y {}: the sample must have detail, in focus",
                        um(here.x.0),
                        um(here.y.0)
                    )));
                }
                // To a fresh field, there to take up the slack the other way, then to
                // make this turn again.
                sidesteps += 1;
                let offset = |k: i64| if k % 2 == 1 { (k + 1) / 2 } else { -k / 2 };
                let sides = offset(sidesteps) - offset(sidesteps - 1);
                rig.move_by(across(axis), sides as f64 * side)?;
                (direction, counted) = (-direction, false);
            }
        }
    }
    Ok(AxisBacklash::new(turns, rig.step_um(), step))
}

/// One turn: moves by `step` µm in `direction`, each move registered against the frame
/// before, until a move shows all of itself in the image: the motion lost, µm, the moves'
/// sum less the image's. None if a registration isn't trusted. Refused if no move showed
/// all of itself in [`MAX_TURN_MOVES`].
fn turn(rig: &Rig, axis: Axis, probe: &Probe, direction: f64, step: f64) -> Result<Option<f64>> {
    let (mut asked, mut seen) = (0.0, 0.0);
    let mut before = rig.frame()?;
    let mut from = rig.reading()?;
    for _ in 0..MAX_TURN_MOVES {
        let at = rig.move_by(axis, direction * step)?;
        let made = (axis.of(&at.position).0 - axis.of(&from.position).0) * direction;
        if made < step / 2.0 {
            let here = at.position;
            return Err(Error::invalid_argument(format!(
                "the stage is too near the end of its travel along {} to measure its \
                 backlash, at x {}, y {}: move it nearer the middle",
                axis.name(),
                um(here.x.0),
                um(here.y.0)
            )));
        }
        let after = rig.frame()?;
        let shift = rig.shift(&before, &after)?;
        let along = probe.scale.along(&shift);
        let across = probe.scale.across(&shift);
        if !trusted(shift.is_sure(), along, across, direction * made, step) {
            return Ok(None);
        }
        let moved = along * direction;
        asked += made;
        seen += moved;
        if moved >= FULL * made {
            return Ok(Some(asked - seen));
        }
        (before, from) = (after, at);
    }
    let here = rig.reading()?.position;
    let way = if direction > 0.0 { "up" } else { "down" };
    Err(Error::invalid_argument(format!(
        "the image never showed the whole of a move along {} in {MAX_TURN_MOVES} moves of {} \
         turning {way}, at x {}, y {}: the stage may be against an end of its travel; move it \
         away from its ends, as recentring does",
        axis.name(),
        um(step),
        um(here.x.0),
        um(here.y.0)
    )))
}

/// The stage's backlash compensation off, until it is put back, or this is dropped.
struct Uncompensated {
    stage: Arc<dyn Stage>,
    was: Backlash,
    put_back: bool,
}

impl Uncompensated {
    /// `stage`'s compensation turned off, what it was kept.
    fn new(stage: Arc<dyn Stage>) -> Result<Self> {
        let was = stage.backlash();
        stage.set_backlash(Backlash::NONE)?;
        Ok(Self {
            stage,
            was,
            put_back: false,
        })
    }

    /// Its compensation put back as it was.
    fn restore(mut self) -> Result<()> {
        self.put_back = true;
        self.stage.set_backlash(self.was)
    }
}

impl Drop for Uncompensated {
    fn drop(&mut self) {
        if !self.put_back {
            let _ = self.stage.set_backlash(self.was);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::{ErrorKind, ManualClock, Um};
    use tetera_ext_api::hal::fake::{FakeStage, Pace};

    #[test]
    fn the_compensation_is_put_back_however_the_run_ends() {
        let stage: Arc<dyn Stage> = Arc::new(FakeStage::new(
            Arc::new(ManualClock::default()),
            Pace::Instant,
        ));
        let set = Backlash {
            x: Um(5.0),
            y: Um(-3.0),
            z: Um(0.0),
        };
        stage.set_backlash(set).unwrap();
        let off = Uncompensated::new(stage.clone()).unwrap();
        assert_eq!(stage.backlash(), Backlash::NONE, "off for the run");
        off.restore().unwrap();
        assert_eq!(stage.backlash(), set, "put back");
        let dropped = Uncompensated::new(stage.clone()).unwrap();
        assert_eq!(stage.backlash(), Backlash::NONE);
        drop(dropped);
        assert_eq!(
            stage.backlash(),
            set,
            "put back as it is dropped, by a failure"
        );
    }

    #[test]
    fn the_settings_default_as_documented_and_refuse_what_cant_run() {
        assert!(BacklashSettings::default().check().is_ok());
        assert_eq!(BacklashSettings::default().turns, 2);
        let wrong = BacklashSettings {
            turns: 0,
            ..BacklashSettings::default()
        };
        let refused = wrong.check().unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidArgument);
        assert!(refused.message().contains("turns"), "{refused}");
    }
}
