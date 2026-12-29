//! The workflow `range_of_motion`: each end of x and y, found where the image stops following
//! the stage, within the stage's travel and the run's bound (ADR-0044).
//!
//! Ported from microscope's `stage_measure.rs` (its P30): the search, a big step of ten
//! check steps and then a check step measured, while the check moves at least
//! [`STILL_MOVING`] of itself; back by check steps until one moves the image more than
//! [`MOVING_AGAIN`] of one; the trust, sure or the move asked for to a fifth of a check step;
//! the move made again once after focusing; and the steps aside, past fields with too little
//! detail. Its check step comes from a probe ([`crate::probe`]), where microscope's came from
//! the camera–stage mapping.

use crate::probe::{Probe, probe};
use crate::rig::{Rig, Scale, across, um};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_calibration::stage::{
    AxisRange, End, Focus, Found, Framing, Range, StageCalibration, StageId,
};
use tetera_ext_api::core::{Error, ErrorKind, Result, StagePos, Um};
use tetera_ext_api::hal::stage::{Axis, StageReading};
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::ui::panel::{Button, Number, Toggle};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::workflow::parse;
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor};

/// The workflow's ID.
pub const RANGE_OF_MOTION: &str = "range_of_motion";

/// The settings' version.
pub const VERSION: u32 = 1;

/// A check step, as a share of the image's shorter side: small enough for the frames before
/// and after it to overlap well, and no more than [`REACH_USE`](crate::REACH_USE) of
/// registration's reach, a quarter of its square (ADR-0040).
pub const CHECK_SHARE: f64 = 0.15;

/// A big step, in check steps.
pub const BIG_STEP: f64 = 10.0;

/// The share of a check step the image must move by for the stage to be still moving.
pub const STILL_MOVING: f64 = 0.65;

/// The share of a check step the image must move by for the stage to be moving again.
pub const MOVING_AGAIN: f64 = 0.1;

/// How near the move asked for a registration that isn't sure must find, along the axis
/// and across it, to be trusted: a share of a check step.
pub const TRUSTED_NEAR: f64 = 0.2;

/// The most check steps back from an end.
pub const MAX_STEPS_BACK: usize = 15;

/// The most big steps towards an end.
pub const MAX_BIG_STEPS: usize = 500;

/// The most steps aside, past fields with too little detail, while finding an end.
pub const MAX_SIDESTEPS: i64 = 10;

/// What the app says `range_of_motion` does.
const BLURB: &str = "Finds how far the stage travels along x and y, by moving until the image \
                     stops following it, and keeps the range for recentring.";

/// What a run of `range_of_motion` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RangeSettings {
    /// How far it goes from where it starts, at most, each way along x and y, µm: a bound,
    /// as a stage with no end of travel would otherwise be followed to the end of its
    /// travel. 25,000.
    pub bound_um: f64,
    /// The probe's first move, µm, doubled until the image shows it: 2.
    pub probe_um: f64,
    /// Whether it focuses, where `autofocus` is registered: at the start, at each end, and
    /// before a move it didn't trust is made again. On.
    pub autofocus: bool,
}

impl Default for RangeSettings {
    fn default() -> Self {
        Self {
            bound_um: 25_000.0,
            probe_um: 2.0,
            autofocus: true,
        }
    }
}

impl RangeSettings {
    /// What is wrong with them, each said: none if they can run.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !(self.bound_um.is_finite() && self.bound_um > 0.0) {
            problems.push(format!("bound_um: above 0, not {}", self.bound_um));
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

/// The workflow `range_of_motion`.
pub(crate) struct RangeOfMotion {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl RangeOfMotion {
    /// `range_of_motion`.
    pub(crate) fn new() -> Result<Self> {
        let settings = Settings::typed::<RangeSettings>(VERSION)?;
        let descriptor = WorkflowDescriptor::new(
            RANGE_OF_MOTION,
            "Range of motion",
            Category::Calibration,
            settings.schema().clone(),
        )
        .blurb(BLURB)
        .panel(panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for RangeOfMotion {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<RangeSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: RangeSettings = parse(settings)?;
        settings.check()?;
        let range = measure(ctx, &settings)?;
        let output = serde_json::to_value(&range)
            .map_err(|e| Error::internal(format!("the range as JSON: {e}")))?;
        Ok(JobResult::summary(summary(&range)).with_output(output))
    }
}

/// The range measured, and kept in the record, from where the stage stands.
pub(crate) fn measure(ctx: &Context, settings: &RangeSettings) -> Result<Range> {
    let rig = Rig::new(ctx, settings.autofocus)?;
    let setup = rig.setup()?;
    let stage = StageId::of(&rig.caps);
    let framing = Framing::now(&*rig.stage, &**ctx.settings())?;
    ctx.progress(Progress::new("Focusing where it starts").with_fraction(0.0));
    let focus = rig.focus()?;
    let start = rig.reading()?.position;
    let rig = rig.bounded(start, settings.bound_um);
    let measured = (|| {
        let x = axis_range(&rig, Axis::X, start, focus, settings)?;
        let y = axis_range(&rig, Axis::Y, start, focus, settings)?;
        rig.move_to(start)?;
        Ok((x, y))
    })();
    let (x, y) = measured.inspect_err(|e| put_back(&rig, start, e))?;
    let range = Range {
        setup,
        made: ctx.clock().utc(),
        framing,
        x,
        y,
        recentred: None,
    };
    let store = &**ctx.settings();
    let mut record = StageCalibration::load_or_new(store, &stage)?;
    record.range = Some(range.clone());
    record.save(store)?;
    Ok(range)
}

/// After `failed`, the stage back where it started, unless the run was cancelled: a move
/// that fails too is said to the log.
pub(crate) fn put_back(rig: &Rig, start: StagePos, failed: &Error) {
    if failed.kind() == ErrorKind::Cancelled {
        return;
    }
    if let Err(e) = rig.move_to(start) {
        (rig.ctx).warn(format!("the stage couldn't go back where it started: {e}"));
    }
}

/// What a run found, in a sentence.
fn summary(range: &Range) -> String {
    let axis = |name: &str, a: &AxisRange| {
        let end = |e: &End| match e.found {
            Found::Image => um(e.at_um),
            Found::Travel => format!("{}, its travel", um(e.at_um)),
            Found::Bound => format!("{}, the bound", um(e.at_um)),
        };
        format!(
            "{name} travels {}, from {} to {}",
            um(a.travel_um),
            end(&a.min),
            end(&a.max)
        )
    };
    format!("{}; {}", axis("x", &range.x), axis("y", &range.y))
}

/// The settings' panel: the bound, the probe, focusing, and the button that runs it.
fn panel() -> Panel {
    Panel::new(vec![
        Number::new("bound_um", "Bound from the start")
            .unit("µm")
            .range(1.0, 1_000_000.0)
            .into(),
        Number::new("probe_um", "First probe move")
            .unit("µm")
            .range(0.01, 1_000.0)
            .into(),
        Toggle::new("autofocus", "Focus as it goes").into(),
        Button::new("run", "Measure the range").into(),
    ])
}

/// Both ends of `axis`, from `start`, the focus there `focus`.
fn axis_range(
    rig: &Rig,
    axis: Axis,
    start: StagePos,
    focus: Option<f64>,
    settings: &RangeSettings,
) -> Result<AxisRange> {
    let progress = |f: f64, said: &str| {
        let base = if axis == Axis::X { 0.0 } else { 0.5 };
        let name = axis.name();
        rig.ctx.progress(
            Progress::new(format!("{name}: {said}"))
                .in_phase(name)
                .with_fraction(base + f / 2.0),
        );
    };
    progress(0.0, "probing how the image moves");
    let probe = probe(rig, axis, start, settings.probe_um)?;
    let search = Search::new(rig, axis, &probe, start);
    progress(0.05, "towards its upper end");
    let (max, high) = search.find_end(1.0)?;
    progress(0.5, "towards its lower end");
    let (min, low) = search.find_end(-1.0)?;
    let shift = match (focus, low, high) {
        (Some(z), Some(low), Some(high)) => Some(Focus {
            at_min_um: low - z,
            at_max_um: high - z,
        }),
        _ => None,
    };
    Ok(AxisRange::new(
        min,
        max,
        rig.step_um(),
        search.check,
        1.0 / probe.scale.px_per_um,
        shift,
    ))
}

/// A move along the axis, measured by the image.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Measured {
    /// How far the image says the stage went, µm, the way it was asked to above 0.
    pub(crate) moved: f64,
    /// Where the stage read after it.
    pub(crate) at: StageReading,
}

/// The search for the ends of an axis.
pub(crate) struct Search<'r, 'a> {
    rig: &'r Rig<'a>,
    axis: Axis,
    scale: Scale,
    /// The check step, µm.
    pub(crate) check: f64,
    /// The image's shorter side, µm: a step aside.
    side: f64,
    start: StagePos,
}

impl<'r, 'a> Search<'r, 'a> {
    /// The search along `axis` from `start`, its steps sized by `probe`.
    pub(crate) fn new(rig: &'r Rig<'a>, axis: Axis, probe: &Probe, start: StagePos) -> Self {
        Self {
            rig,
            axis,
            scale: probe.scale,
            check: probe.measured_um(CHECK_SHARE),
            side: probe.share_um(1.0),
            start,
        }
    }

    /// Finds the end of the axis in `direction`, 1 up it and −1 down it, from the start,
    /// then goes back there: the end, and the z the focus was at there, where it focused.
    /// Where a check step can't be measured, it steps aside to a fresh field and carries on.
    pub(crate) fn find_end(&self, direction: f64) -> Result<(End, Option<f64>)> {
        let (axis, check) = (self.axis, self.check);
        let (limit, limit_is) = self.rig.limit(axis).end(direction);
        let (mut big_steps, mut sidesteps) = (0, 0);
        self.rig.move_to(self.start)?;
        let end = 'search: loop {
            loop {
                let here = axis.of(&self.rig.reading()?.position).0;
                let room = (limit - here) * direction;
                if room < check {
                    // At the limit: the end is the limit, not one the image found.
                    let at = axis.with(self.rig.reading()?.position, Um(limit));
                    self.rig.move_to(at)?;
                    break 'search End {
                        at_um: limit,
                        found: limit_is,
                    };
                }
                let big = (BIG_STEP * check).min(room - check);
                self.rig.move_by(axis, direction * big)?;
                match self.measured_move(direction * check, true)? {
                    Some(m) if m.moved < STILL_MOVING * check => break,
                    Some(_) => {}
                    None => self.sidestep(&mut sidesteps)?,
                }
                big_steps += 1;
                if big_steps == MAX_BIG_STEPS {
                    return Err(Error::invalid_argument(format!(
                        "no end of travel along {} within {MAX_BIG_STEPS} big steps, at {}",
                        axis.name(),
                        self.at()?
                    )));
                }
            }
            // Back until it moves again: the end is where that step ended, and its motion.
            for _ in 0..MAX_STEPS_BACK {
                match self.measured_move(-direction * check, false)? {
                    Some(m) if m.moved > MOVING_AGAIN * check => {
                        let here = axis.of(&m.at.position).0;
                        break 'search End {
                            at_um: self.rig.limit(axis).clamp(here + direction * m.moved),
                            found: Found::Image,
                        };
                    }
                    Some(_) => {}
                    // A step back that moved can't be told from one that didn't, so it
                    // isn't made again here. Refocused, and from a fresh field: back to the
                    // end, and back from it again.
                    None => {
                        self.rig.focus()?;
                        self.sidestep(&mut sidesteps)?;
                        continue 'search;
                    }
                }
            }
            // It never moved again: a field that only looks still, as a pattern fixed in
            // the frame makes one (ADR-0040, 8). From a fresh field, the end again.
            self.rig.ctx.warn(format!(
                "the image didn't move again in {MAX_STEPS_BACK} steps back from an end \
                 along {}, at {}: stepping aside",
                axis.name(),
                self.at()?
            ));
            self.sidestep(&mut sidesteps)?;
        };
        let focus = self.rig.focus()?;
        self.rig.move_to(self.start)?;
        Ok((end, focus))
    }

    /// Moves `by` µm along the axis, and measures from the image how far the stage truly
    /// went. If the registration isn't trusted, and `again`, the move is made again once,
    /// after focusing, where it can. None, if none is trusted.
    fn measured_move(&self, by: f64, again: bool) -> Result<Option<Measured>> {
        for attempt in 0..2 {
            if attempt == 1 && (!again || self.rig.focus()?.is_none()) {
                break;
            }
            let before = self.rig.frame()?;
            let at = self.rig.move_by(self.axis, by)?;
            let after = self.rig.frame()?;
            let shift = self.rig.shift(&before, &after)?;
            let along = self.scale.along(&shift);
            let across = self.scale.across(&shift);
            if trusted(shift.is_sure(), along, across, by, self.check) {
                return Ok(Some(Measured {
                    moved: along * by.signum(),
                    at,
                }));
            }
        }
        Ok(None)
    }

    /// Steps across the axis to a field that may have more detail: the image's shorter
    /// side to one side of where the first step aside began, then to the other, then twice
    /// as far, and so on. After [`MAX_SIDESTEPS`], it is an error.
    fn sidestep(&self, sidesteps: &mut i64) -> Result<()> {
        if *sidesteps == MAX_SIDESTEPS {
            return Err(Error::invalid_argument(format!(
                "the image has too little detail to follow along {} at {}: the sample must \
                 have detail over the stage's whole range, in focus",
                self.axis.name(),
                self.at()?
            )));
        }
        // The k-th step aside ends 1, −1, 2, −2, … sides from where the first began.
        let offset = |k: i64| if k % 2 == 1 { (k + 1) / 2 } else { -k / 2 };
        *sidesteps += 1;
        let sides = offset(*sidesteps) - offset(*sidesteps - 1);
        self.rig
            .move_by(across(self.axis), sides as f64 * self.side)?;
        Ok(())
    }

    /// Where the stage is in x and y, for an error.
    fn at(&self) -> Result<String> {
        let here = self.rig.reading()?.position;
        Ok(format!("x {}, y {}", um(here.x.0), um(here.y.0)))
    }
}

/// Whether a registration of a move of `by` µm, `sure` or not, finding `along` µm along the
/// axis and `across` µm across it, is trusted: if it is sure, or if it found just the move
/// asked for, to within [`TRUSTED_NEAR`] of a check step of `check` µm, along and across.
pub(crate) fn trusted(sure: bool, along: f64, across: f64, by: f64, check: f64) -> bool {
    let near = TRUSTED_NEAR * check;
    sure || ((along - by).abs() < near && across.abs() < near)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registration_is_trusted_if_sure_or_if_it_found_the_move_asked_for() {
        // As microscope's: a check of 100, so near is 20.
        assert!(trusted(true, 60.0, 0.0, 100.0, 100.0), "sure");
        assert!(
            !trusted(false, 60.0, 0.0, 100.0, 100.0),
            "unsure, and short"
        );
        assert!(trusted(false, 90.0, 10.0, 100.0, 100.0), "unsure, as asked");
        assert!(trusted(false, -90.0, 10.0, -100.0, 100.0), "the other way");
        assert!(!trusted(false, 90.0, 30.0, 100.0, 100.0), "too far across");
        assert!(
            !trusted(false, 120.0, 0.0, 100.0, 100.0),
            "at the edge, not within"
        );
    }

    #[test]
    fn the_settings_default_as_documented_and_refuse_what_cant_run() {
        let settings = RangeSettings::default();
        assert_eq!(
            (settings.bound_um, settings.probe_um, settings.autofocus),
            (25_000.0, 2.0, true)
        );
        assert!(settings.check().is_ok());
        let wrong = RangeSettings {
            bound_um: 0.0,
            probe_um: f64::NAN,
            autofocus: false,
        };
        let refused = wrong.check().unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidArgument);
        assert!(
            refused.message().contains("bound_um") && refused.message().contains("probe_um"),
            "{refused}"
        );
    }
}
