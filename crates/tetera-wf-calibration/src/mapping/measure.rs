//! Measuring (ADR-0041, 7 to 13): the step sized on each axis, the runs, the moves left out,
//! and the stage back where it started. Ported from microscope's
//! `microscope-things/src/mapping.rs`, on P3.01's registration.

use super::fit::run_backlash;
use std::time::Duration;
use tetera_calibration::mapping::{AxisMeasured, LeftOut, Move};
use tetera_ext_api::core::{
    Cancel, Error, ErrorKind, Frame, Result, StagePos, Um, VectorPx, VectorUm,
};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::stage::{Axis, Stage, StageReading};
use tetera_ext_api::job::Progress;
use tetera_ext_api::workflow::Context;
use tetera_imaging::register::{self, Options, Shift};

/// Runs of moves on each axis, turning back and forth: +, −, +, −.
pub const RUNS: u32 = 4;

/// Moves in each run.
pub const MOVES: usize = 5;

/// The fewest moves on each axis the fit may keep.
pub const LEAST_KEPT: u32 = 5;

/// How far the search for the step goes, µm, before it says the image didn't move.
pub const SEARCH_UM: f64 = 2_000.0;

/// The least move of the image, pixels, that the search takes as the image moving.
pub const LEAST_MOTION_PX: f64 = 1.0;

/// How long a wait for the stage to be still may take: a net, for a loaded machine.
pub const STAGE_WAIT: Duration = Duration::from_secs(120);

/// How long a wait for a frame allows beyond two of the camera's frame times and its
/// exposure: a net, for a loaded machine.
pub const SLACK: Duration = Duration::from_secs(10);

/// What the runs measured on both axes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Measured {
    /// Each axis's, x and then y.
    pub axes: Vec<AxisMeasured>,
    /// Every move of the runs, in the order they were made.
    pub moves: Vec<Move>,
}

/// The instrument as a run of the mapping uses it, and how it moves.
pub(crate) struct Rig<'a, 'c> {
    /// The run's context.
    pub ctx: &'a Context<'c>,
    /// The camera, as it is set.
    pub camera: &'a dyn Camera,
    /// The stage.
    pub stage: &'a dyn Stage,
    /// The stage's step, µm.
    pub step_um: f64,
    /// How long the stage settles after each move.
    pub settle: Duration,
    /// How far each move is to move the image, as a share of the frames' shorter side.
    pub share: f64,
    /// How frames are registered.
    pub options: Options,
}

impl Rig<'_, '_> {
    /// A frame exposed from now on, with the camera as it is set: a snap; or, while the camera
    /// streams for the preview, the preview's first frame exposed from now.
    pub fn frame(&self) -> Result<Frame> {
        let config = self.camera.config();
        let frame_time = self.camera.capabilities().frame_time(&config)?;
        let patience = (frame_time.saturating_mul(2))
            .saturating_add(config.exposure)
            .saturating_add(SLACK);
        let since = self.ctx.now();
        if !self.camera.is_streaming() {
            match self.ctx.snap(patience) {
                // The preview started meanwhile: its frames, then.
                Err(e) if e.kind() == ErrorKind::Busy && self.camera.is_streaming() => {}
                taken => return taken,
            }
        }
        self.ctx.latest_frame(since, patience)
    }

    /// The stage's reading, once it is still.
    pub fn still(&self) -> Result<StageReading> {
        waited(self.ctx, self.stage.wait(STAGE_WAIT, self.ctx.cancel()))
    }

    /// Moves the stage `by` µm along `axis`: its reading once it is still and has settled.
    fn shift(&self, axis: Axis, by: f64) -> Result<StageReading> {
        self.ctx.check()?;
        self.stage.move_by(along(axis, by), None)?;
        let reading = self.still()?;
        if !self.settle.is_zero() {
            self.ctx.sleep(self.settle)?;
        }
        Ok(reading)
    }

    /// Moves the stage to `to`, and waits until it is still.
    pub fn go_to(&self, to: StagePos) -> Result<()> {
        self.stage.move_to(to, None)?;
        self.still().map(drop)
    }

    /// Halts the stage where it is, and waits until it is still, as a run cancelled does. A
    /// stage that doesn't halt is said in the run's log.
    pub fn halt(&self) {
        let halted = (self.stage.halt()).and_then(|()| self.stage.wait(STAGE_WAIT, &Cancel::new()));
        if let Err(e) = halted {
            self.ctx.warn(format!("the stage didn't halt: {e}"));
        }
    }

    /// How far `second`'s content has moved from `first`'s.
    fn register(&self, first: &Frame, second: &Frame) -> Result<Shift> {
        register::register(first, second, &self.options)
    }
}

/// Both axes measured, each about `start`, where the stage stood.
pub(crate) fn measure(rig: &Rig, start: StagePos) -> Result<Measured> {
    let first = rig.frame()?;
    let layout = first.layout();
    let target = rig.share * f64::from(layout.width.min(layout.height));
    let mut measured = Measured {
        axes: Vec::new(),
        moves: Vec::new(),
    };
    for (index, axis) in [Axis::X, Axis::Y].into_iter().enumerate() {
        let (on_axis, moves) = measure_axis(rig, axis, target, index)?;
        // Each axis is measured about the start.
        rig.go_to(start)?;
        if on_axis.kept < LEAST_KEPT {
            return Err(too_few(&on_axis, moves.len()));
        }
        rig.ctx.info(format!(
            "Along {}: moves of {:.2} µm, {} of {} kept, {} unsure, {} taking up play{}",
            name(axis),
            on_axis.move_um,
            on_axis.kept,
            moves.len(),
            on_axis.unsure,
            on_axis.play,
            (on_axis.backlash_um).map_or(String::new(), |b| format!("; backlash {b:.2} µm")),
        ));
        measured.axes.push(on_axis);
        measured.moves.extend(moves);
    }
    Ok(measured)
}

/// One axis measured: the step sized, then the runs.
fn measure_axis(
    rig: &Rig,
    axis: Axis,
    target: f64,
    index: usize,
) -> Result<(AxisMeasured, Vec<Move>)> {
    let runs = 2 * RUNS as usize;
    let fraction = |run: usize| (index * RUNS as usize + run) as f64 / runs as f64;
    rig.ctx.progress(
        Progress::new(format!("Sizing the step along {}", name(axis))).with_fraction(fraction(0)),
    );
    let step = size_step(rig, axis, target)?;
    let mut moves = Vec::with_capacity(RUNS as usize * MOVES);
    let mut backlashes = Vec::new();
    for run in 0..RUNS {
        rig.ctx.progress(
            Progress::new(format!("Run {} of {RUNS} along {}", run + 1, name(axis)))
                .with_fraction(fraction(run as usize)),
        );
        let sign = if run % 2 == 0 { 1.0 } else { -1.0 };
        let mut before = rig.still()?.position;
        let mut previous = rig.frame()?;
        let mut measured = Vec::with_capacity(MOVES);
        for _ in 0..MOVES {
            let after = rig.shift(axis, sign * step)?.position;
            let next = rig.frame()?;
            let shift = rig.register(&previous, &next)?;
            measured.push((displacement(before, after), shift));
            (before, previous) = (after, next);
        }
        let followed: Vec<Option<[f64; 2]>> = (measured.iter())
            .map(|(_, shift)| shift.is_sure().then_some([shift.x, shift.y]))
            .collect();
        // Each run after the first starts by reversing.
        let short = if run > 0 {
            let taken = run_backlash(&followed, step);
            backlashes.extend(taken.backlash);
            taken.short
        } else {
            vec![false; MOVES]
        };
        for ((stage, shift), short) in measured.into_iter().zip(short) {
            let left_out = match (shift.is_sure(), short) {
                (false, _) => Some(LeftOut::Unsure),
                (true, true) => Some(LeftOut::Play),
                (true, false) => None,
            };
            moves.push(Move {
                axis,
                run,
                stage,
                shift: VectorPx::new(finite(shift.x), finite(shift.y)),
                ratio: finite(shift.ratio),
                left_out,
            });
        }
    }
    let count = |why: Option<LeftOut>| moves.iter().filter(|m| m.left_out == why).count() as u32;
    let measured = AxisMeasured {
        axis,
        move_um: step,
        kept: count(None),
        unsure: count(Some(LeftOut::Unsure)),
        play: count(Some(LeftOut::Play)),
        backlash_um: (!backlashes.is_empty())
            .then(|| backlashes.iter().sum::<f64>() / backlashes.len() as f64),
    };
    Ok((measured, moves))
}

/// Moves along `axis` by the stage's step, then two, four, doubling, until the image has
/// moved half of `target` pixels or more from where it was before the first: the move, µm in
/// the stage's whole steps, that would move it `target`. So the search moves the image less
/// than `target`, within registration's range as the runs' moves are. A registration that
/// isn't sure ends the search, and the last one that saw the image move at least
/// [`LEAST_MOTION_PX`] sizes the step. The moves asked go no further than [`SEARCH_UM`] in
/// all.
fn size_step(rig: &Rig, axis: Axis, target: f64) -> Result<f64> {
    let from = rig.still()?.position;
    let before = rig.frame()?;
    let (mut asked, mut increment, mut sized) = (0.0_f64, rig.step_um, None);
    while SEARCH_UM - asked >= rig.step_um / 2.0 {
        let by = increment.min(SEARCH_UM - asked);
        let at = rig.shift(axis, by)?.position;
        asked += by;
        let moved = component(displacement(from, at), axis).abs();
        let shift = rig.register(&before, &rig.frame()?)?;
        if !shift.is_sure() {
            return sized.ok_or_else(|| too_little_detail(axis));
        }
        let distance = shift.x.hypot(shift.y);
        let step = whole(moved * target / distance, rig.step_um);
        if distance >= target / 2.0 {
            return Ok(step);
        }
        if distance >= LEAST_MOTION_PX {
            sized = Some(step);
        }
        increment *= 2.0;
    }
    Err(no_motion(axis))
}

/// `um` in the stage's whole steps of `step` µm, one at the least.
fn whole(um: f64, step: f64) -> f64 {
    (um / step).round().max(1.0) * step
}

/// `v`, or the nearest a record's JSON can hold: a number that isn't one is 0.
fn finite(v: f64) -> f64 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(f64::MIN, f64::MAX)
    }
}

/// A move of `by` µm along `axis`.
fn along(axis: Axis, by: f64) -> StagePos {
    let along = |a: Axis| Um(if a == axis { by } else { 0.0 });
    StagePos::new(along(Axis::X), along(Axis::Y), along(Axis::Z))
}

/// The stage's displacement from `before` to `after`, x and y.
fn displacement(before: StagePos, after: StagePos) -> VectorUm {
    VectorUm::new(after.x.0 - before.x.0, after.y.0 - before.y.0)
}

/// `v` along `axis`, x or y.
fn component(v: VectorUm, axis: Axis) -> f64 {
    if axis == Axis::Y { v.y } else { v.x }
}

/// `axis` as a message says it.
pub(crate) fn name(axis: Axis) -> &'static str {
    match axis {
        Axis::X => "x",
        Axis::Y => "y",
        Axis::Z => "z",
    }
}

/// `result`, of a wait given the job's cancel: if the cancel ended it, the job's error,
/// saying why.
fn waited<T>(ctx: &Context, result: Result<T>) -> Result<T> {
    match result {
        Err(e) if e.kind() == ErrorKind::Cancelled => Err(ctx.check().err().unwrap_or(e)),
        result => result,
    }
}

/// The refusal of a search whose registrations were never sure.
fn too_little_detail(axis: Axis) -> Error {
    Error::invalid_argument(format!(
        "the image has too little detail to follow as the stage moves along {}: check that \
         a specimen is in focus, with detail across the field",
        name(axis)
    ))
}

/// The refusal of a search that never saw the image move far enough.
fn no_motion(axis: Axis) -> Error {
    Error::invalid_argument(format!(
        "the image didn't move as the stage moved {} mm along {}: check that a specimen is in \
         focus, and that the stage moves",
        SEARCH_UM / 1e3,
        name(axis)
    ))
}

/// The refusal of an axis that kept too few of its `all` moves.
fn too_few(on_axis: &AxisMeasured, all: usize) -> Error {
    Error::invalid_argument(format!(
        "too few of the moves along {} were followed to fit: {} of {all} kept, {} unsure, {} \
         taking up the stage's play, where {LEAST_KEPT} are needed: check that a specimen is \
         in focus, with detail across the field",
        name(on_axis.axis),
        on_axis.kept,
        on_axis.unsure,
        on_axis.play
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_is_in_whole_steps_one_at_the_least() {
        assert_eq!(whole(28.8, 0.3125), 92.0 * 0.3125);
        assert_eq!(whole(0.01, 0.3125), 0.3125);
        assert_eq!(whole(f64::INFINITY, 1.0), f64::INFINITY);
    }

    #[test]
    fn a_move_is_along_its_axis_alone() {
        assert_eq!(
            along(Axis::Y, -2.5),
            StagePos::new(Um(0.0), Um(-2.5), Um(0.0))
        );
        let (a, b) = (
            StagePos::new(Um(1.0), Um(2.0), Um(3.0)),
            StagePos::new(Um(4.0), Um(0.5), Um(9.0)),
        );
        assert_eq!(displacement(a, b), VectorUm::new(3.0, -1.5));
        assert_eq!(component(displacement(a, b), Axis::Y), -1.5);
    }

    #[test]
    fn a_number_a_record_cant_hold_is_held_as_the_nearest() {
        assert_eq!(finite(f64::INFINITY), f64::MAX);
        assert_eq!(finite(f64::NEG_INFINITY), f64::MIN);
        assert_eq!(finite(f64::NAN), 0.0);
        assert_eq!(finite(2.5), 2.5);
    }
}
