//! What the simulated stage is made of: three axes, each with its travel, its fastest speed
//! and acceleration, its scale in steps per µm and the play in its drive; where it homes and
//! where it starts; and how it homes.
//!
//! **Its conditions, for calibration to find** (P3.08), each off by default: an axis may have
//! an end of travel within its travel, as a flexure stage's, which holds its carriage while
//! its motors count on past it; may run the other way, its carriage moving against its
//! motors' count; and may creep, its carriage moving on its own on the clock. None of them
//! shows in its reading: only in where it truly is ([`VirtualAxis::truly`]).

use crate::motion::AxisLimits;
use std::time::Duration;
use tetera_core::{Error, Result, StagePos, Um};
use tetera_hal::span::Span;
use tetera_hal::stage::{Axis, AxisCapabilities, StageCapabilities};

/// Its maker and model, as its capabilities say.
pub const MODEL: &str = "Tetera simulated stage (grblHAL-like)";

/// The finest scale an axis takes, in steps per µm: a nanometre a step.
pub const MOST_STEPS_PER_UM: f64 = 1_000.0;

/// The most play an axis takes, in µm.
pub const MOST_PLAY_UM: f64 = 1_000.0;

/// The longest its homing takes to locate its switches, once there.
pub const LONGEST_LOCATE: Duration = Duration::from_secs(60);

/// The fastest an axis creeps, in µm a minute, either way.
pub const MOST_CREEP_UM_MIN: f64 = 100.0;

/// One axis of the simulated stage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VirtualAxis {
    /// Its travel, in µm: its soft limits.
    pub travel: Span,
    /// Its fastest speed and its acceleration.
    pub limits: AxisLimits,
    /// Its scale: its motor's steps per µm, as grblHAL's `$100`–`$102` are per mm. Its
    /// motor stops on whole steps, and it reports itself on them.
    pub steps_per_um: f64,
    /// The play in its drive, in µm: how far its motor turns, once it turns back, before the
    /// carriage follows. None is 0.
    pub play_um: f64,
    /// Its end of travel, if it has one within its travel, µm as its motors count: there its
    /// carriage stops, as a flexure stage's does against its end, with no alarm, while its
    /// motors count on past it; and it stays until they come back within it, as a drive that
    /// stretches against the end and gives back what it took. None has none.
    pub end: Option<Span>,
    /// Whether it runs the other way: its carriage moves against its motors' count, about its
    /// home, where the two agree.
    pub reversed: bool,
    /// How fast its carriage creeps on its own, µm a minute as its motors count, on the
    /// clock: from when the stage is made, and from when each homing ends, which finds where
    /// it is. 0 is still.
    pub creep_um_min: f64,
}

impl VirtualAxis {
    /// One step, in µm.
    pub fn step(&self) -> f64 {
        1.0 / self.steps_per_um
    }

    /// `um` on its nearest whole step, kept within its travel.
    pub fn snap(&self, um: f64) -> f64 {
        let step = self.step();
        let snapped = (um / step).round() * step;
        if snapped > self.travel.max {
            (self.travel.max / step).floor() * step
        } else if snapped < self.travel.min {
            (self.travel.min / step).ceil() * step
        } else {
            snapped
        }
    }

    /// Where its carriage truly is, from where its play alone would put it, `carriage`, µm as
    /// its motors count, once it has crept for `minutes`, `home` its home: crept, held at its
    /// end, and the other way about its home if it runs so. And whether its end holds it.
    pub fn truly(&self, carriage: f64, minutes: f64, home: f64) -> (f64, bool) {
        let crept = carriage + self.creep_um_min * minutes;
        let (held, at_end) = match self.end {
            Some(end) if crept > end.max => (end.max, true),
            Some(end) if crept < end.min => (end.min, true),
            _ => (crept, false),
        };
        let truly = if self.reversed {
            home - (held - home)
        } else {
            held
        };
        (truly, at_end)
    }

    /// Whether each of its conditions is off: no end within its travel, its own way, still.
    pub fn is_plain(&self) -> bool {
        self.end.is_none() && !self.reversed && self.creep_um_min == 0.0
    }

    /// Everything wrong with it, as `axis`.
    fn problems(&self, axis: Axis, problems: &mut Vec<String>) {
        let name = axis.name();
        let Span { min, max } = self.travel;
        let travels = min.is_finite() && max.is_finite() && min < max;
        if !travels {
            problems.push(format!(
                "{name}: a travel from {min} to {max} µm: from below to above"
            ));
        }
        if let Some(problem) = self.limits.problem(axis) {
            problems.push(problem);
        }
        let steps = self.steps_per_um;
        if !(steps.is_finite() && steps > 0.0 && steps <= MOST_STEPS_PER_UM) {
            problems.push(format!(
                "{name}: {steps} steps a µm: above 0, to {MOST_STEPS_PER_UM}"
            ));
        } else if travels && max - min < self.step() {
            problems.push(format!(
                "{name}: a travel of {} µm, shorter than a step of {} µm",
                max - min,
                self.step()
            ));
        }
        let play = self.play_um;
        if !(0.0..=MOST_PLAY_UM).contains(&play) {
            problems.push(format!(
                "{name}: a play of {play} µm: from 0 to {MOST_PLAY_UM}"
            ));
        }
        if let Some(Span { min: from, max: to }) = self.end {
            let within = from.is_finite() && to.is_finite() && from < to;
            if !(within && (!travels || (min <= from && to <= max))) {
                problems.push(format!(
                    "{name}: an end of travel from {from} to {to} µm: from below to above, \
                     within its travel"
                ));
            }
        }
        let creep = self.creep_um_min;
        if !(creep.is_finite() && creep.abs() <= MOST_CREEP_UM_MIN) {
            problems.push(format!(
                "{name}: a creep of {creep} µm a minute: from -{MOST_CREEP_UM_MIN} to \
                 {MOST_CREEP_UM_MIN}"
            ));
        }
    }
}

/// What the simulated stage is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct VirtualStageConfig {
    /// Its x, y and z axes.
    pub axes: [VirtualAxis; 3],
    /// Where homing takes it, on whole steps.
    pub home: StagePos,
    /// How fast it seeks its home, in µm/s, each axis kept to its own fastest.
    pub homing_speed: f64,
    /// How long it takes to locate its switches, once there.
    pub homing_locate: Duration,
    /// Where it is when it starts, on whole steps.
    pub start: StagePos,
    /// Whether it starts in alarm, to be homed, as a grblHAL stage that must be homed at its
    /// start does: grblHAL's alarm 11.
    pub starts_in_alarm: bool,
}

impl Default for VirtualStageConfig {
    /// Tetera's virtual stage, its travel about the origin: 100 × 75 mm in x and y at 20 mm/s
    /// and 200 mm/s², 10 mm in z, the focus, at 2 mm/s and 20 mm/s²; 3.2 steps a µm, so
    /// 0.3125 µm a step, and no play; homing at 5 mm/s to the origin, where it starts, idle,
    /// and a quarter of a second to locate its switches there.
    fn default() -> Self {
        let axis = |half: f64, max_speed, acceleration| VirtualAxis {
            travel: Span {
                min: -half,
                max: half,
            },
            limits: AxisLimits {
                max_speed,
                acceleration,
            },
            steps_per_um: 3.2,
            play_um: 0.0,
            end: None,
            reversed: false,
            creep_um_min: 0.0,
        };
        Self {
            axes: [
                axis(50_000.0, 20_000.0, 200_000.0),
                axis(37_500.0, 20_000.0, 200_000.0),
                axis(5_000.0, 2_000.0, 20_000.0),
            ],
            home: StagePos::default(),
            homing_speed: 5_000.0,
            homing_locate: Duration::from_millis(250),
            start: StagePos::default(),
            starts_in_alarm: false,
        }
    }
}

impl VirtualStageConfig {
    /// `axis`'s.
    pub fn axis(&self, axis: Axis) -> &VirtualAxis {
        match axis {
            Axis::X => &self.axes[0],
            Axis::Y => &self.axes[1],
            Axis::Z => &self.axes[2],
        }
    }

    /// Each axis's fastest speed and acceleration.
    pub fn limits(&self) -> [AxisLimits; 3] {
        self.axes.map(|a| a.limits)
    }

    /// Each axis's play, in µm.
    pub fn play(&self) -> [f64; 3] {
        self.axes.map(|a| a.play_um)
    }

    /// Where its carriage truly is, from where its play alone would put it, `carriage`, once
    /// it has crept for `minutes`: each axis as [`VirtualAxis::truly`] says. And whether each
    /// axis's end holds it.
    pub fn truly(&self, carriage: StagePos, minutes: f64) -> (StagePos, [bool; 3]) {
        let mut at_end = [false; 3];
        let mut truly = carriage;
        for (k, &axis) in Axis::ALL.iter().enumerate() {
            let a = self.axis(axis);
            let (at, held) = a.truly(axis.of(&carriage).um(), minutes, axis.of(&self.home).um());
            truly = axis.with(truly, Um(at));
            at_end[k] = held;
        }
        (truly, at_end)
    }

    /// Whether every axis's conditions are off: where it truly is, its play alone says.
    pub fn is_plain(&self) -> bool {
        self.axes.iter().all(VirtualAxis::is_plain)
    }

    /// `pos` on each axis's nearest whole step, kept within its travel: where its motors stop
    /// for it, and how it reports it.
    pub fn snap(&self, pos: StagePos) -> StagePos {
        Axis::ALL.iter().fold(pos, |at, &axis| {
            axis.with(at, Um(self.axis(axis).snap(axis.of(&pos).um())))
        })
    }

    /// What a stage made this way can do: its resolution is its coarsest step.
    pub fn capabilities(&self) -> StageCapabilities {
        StageCapabilities {
            model: MODEL.into(),
            axes: Axis::ALL
                .iter()
                .zip(&self.axes)
                .map(|(&axis, a)| AxisCapabilities {
                    axis,
                    travel: a.travel,
                    max_speed: a.limits.max_speed,
                    acceleration: a.limits.acceleration,
                })
                .collect(),
            resolution: Um(self.axes.iter().map(VirtualAxis::step).fold(0.0, f64::max)),
            home: Some(self.home),
        }
    }

    /// Everything wrong with it, each in its own words; none if it makes a stage.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (&axis, a) in Axis::ALL.iter().zip(&self.axes) {
            a.problems(axis, &mut problems);
        }
        if problems.is_empty() {
            // Its axes are sound, so its capabilities can check where it homes and starts.
            let caps = self.capabilities();
            for (what, at) in [("its home", self.home), ("where it starts", self.start)] {
                if let Err(e) = caps.check_target(&at) {
                    problems.push(format!("{what}: {}", e.message()));
                }
                // Its carriage is where its motors are as it homes, and where it starts.
                for (&axis, a) in Axis::ALL.iter().zip(&self.axes) {
                    let um = axis.of(&at).um();
                    if let Some(end) = a.end.filter(|end| !(end.min..=end.max).contains(&um)) {
                        problems.push(format!(
                            "{what}: {}: {um} µm is past its end of travel, {} to {} µm",
                            axis.name(),
                            end.min,
                            end.max
                        ));
                    }
                }
            }
        }
        if !(self.homing_speed.is_finite() && self.homing_speed > 0.0) {
            problems.push(format!(
                "homing at {} µm/s: a speed above zero",
                self.homing_speed
            ));
        }
        if self.homing_locate > LONGEST_LOCATE {
            problems.push(format!(
                "locating its switches in {:?}: at most {LONGEST_LOCATE:?}",
                self.homing_locate
            ));
        }
        problems
    }

    /// Whether it makes a stage: [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind)
    /// naming everything wrong with it, if not.
    pub fn check(&self) -> Result<()> {
        let problems = self.problems();
        if problems.is_empty() {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "the simulated stage: {}",
            problems.join("; ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::ErrorKind;

    fn at(x: f64, y: f64, z: f64) -> StagePos {
        StagePos::new(Um(x), Um(y), Um(z))
    }

    #[test]
    fn the_default_is_tetera_s_virtual_stage_about_the_origin() {
        let config = VirtualStageConfig::default();
        config.check().unwrap();
        let caps = config.capabilities();
        assert_eq!(caps.model, MODEL);
        assert_eq!(caps.resolution, Um(0.3125));
        assert_eq!(caps.home, Some(StagePos::default()));
        let x = caps.axis(Axis::X).unwrap();
        assert_eq!(
            (x.travel, x.max_speed, x.acceleration),
            (
                Span {
                    min: -50_000.0,
                    max: 50_000.0
                },
                20_000.0,
                200_000.0
            )
        );
        let z = caps.axis(Axis::Z).unwrap();
        assert_eq!(
            (z.travel.min, z.travel.max, z.max_speed),
            (-5_000.0, 5_000.0, 2_000.0)
        );
        assert_eq!(config.play(), [0.0; 3]);
    }

    #[test]
    fn positions_snap_to_the_nearest_whole_step_within_the_travel() {
        let mut config = VirtualStageConfig::default();
        config.axes[0].steps_per_um = 1.0;
        config.axes[0].travel = Span {
            min: -10.6,
            max: 10.6,
        };
        let snapped = config.snap(at(3.4, 0.2, -0.2));
        assert_eq!(snapped, at(3.0, 0.3125, -0.3125));
        assert_eq!(
            config.snap(at(3.5, 0.0, 0.0)).x,
            Um(4.0),
            "half away from zero"
        );
        // Rounded past the travel's end, it is the last step within it.
        assert_eq!(config.snap(at(10.6, 0.0, 0.0)).x, Um(10.0));
        assert_eq!(config.snap(at(-10.6, 0.0, 0.0)).x, Um(-10.0));
        // Whole steps stay exactly where they are.
        let step = config.axes[2].step();
        for n in [-16_000.0, -1.0, 0.0, 7.0, 16_000.0] {
            assert_eq!(config.snap(at(0.0, 0.0, n * step)).z.um(), n * step);
        }
        assert_eq!(
            config.capabilities().resolution,
            Um(1.0),
            "the coarsest step"
        );
    }

    #[test]
    fn each_thing_wrong_with_a_configuration_is_said() {
        let mut bad = VirtualStageConfig::default();
        bad.axes[0].travel = Span { min: 5.0, max: 1.0 };
        bad.axes[1].limits.max_speed = 0.0;
        bad.axes[2].steps_per_um = f64::NAN;
        bad.axes[2].play_um = -1.0;
        bad.homing_speed = f64::INFINITY;
        bad.homing_locate = Duration::from_secs(61);
        let e = bad.check().unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        let said = e.message();
        assert!(said.starts_with("the simulated stage: "), "{said}");
        for each in [
            "x: a travel from 5 to 1 µm",
            "y: a fastest speed of 0 µm/s",
            "z: NaN steps a µm",
            "z: a play of -1 µm",
            "homing at inf µm/s",
            "locating its switches in 61s",
        ] {
            assert!(said.contains(each), "{each:?} in {said:?}");
        }
        // Where it homes and starts is checked against a sound travel.
        let mut astray = VirtualStageConfig {
            home: at(60_000.0, 0.0, 0.0),
            start: at(0.0, 0.0, -6_000.0),
            ..VirtualStageConfig::default()
        };
        let said = astray.check().unwrap_err().message().to_owned();
        assert!(said.contains("its home: x: 60000 µm is beyond"), "{said}");
        assert!(
            said.contains("where it starts: z: -6000 µm is beyond"),
            "{said}"
        );
        astray.axes[2].travel = Span { min: 0.0, max: 0.1 };
        let said = astray.check().unwrap_err().message().to_owned();
        assert!(
            said.contains("z: a travel of 0.1 µm, shorter than a step of 0.3125 µm"),
            "{said}"
        );
    }

    #[test]
    fn its_conditions_are_off_by_default_and_its_play_alone_says_where_it_is() {
        let config = VirtualStageConfig::default();
        assert!(config.is_plain());
        let carriage = at(1_234.5, -77.0, 3.25);
        assert_eq!(config.truly(carriage, 60.0), (carriage, [false; 3]));
    }

    #[test]
    fn an_axis_creeps_then_stops_at_its_end_and_runs_the_other_way_about_its_home() {
        let x = VirtualAxis {
            end: Some(Span {
                min: -100.0,
                max: 200.0,
            }),
            ..VirtualStageConfig::default().axes[0]
        };
        assert!(!x.is_plain());
        // Within its end: where its play puts it. Past it: held there, however far.
        assert_eq!(x.truly(150.0, 0.0, 0.0), (150.0, false));
        assert_eq!(x.truly(200.0, 0.0, 0.0), (200.0, false));
        assert_eq!(x.truly(250.0, 0.0, 0.0), (200.0, true));
        assert_eq!(x.truly(9_000.0, 0.0, 0.0), (200.0, true));
        assert_eq!(x.truly(-101.0, 0.0, 0.0), (-100.0, true));
        // Creeping 2 µm a minute, for 30 minutes: 60 µm on, and held at its end too.
        let creeping = VirtualAxis {
            creep_um_min: 2.0,
            ..x
        };
        assert_eq!(creeping.truly(100.0, 30.0, 0.0), (160.0, false));
        assert_eq!(creeping.truly(190.0, 30.0, 0.0), (200.0, true));
        // The other way about its home, at 50: 50 + d as its motors count is 50 - d truly.
        let reversed = VirtualAxis {
            reversed: true,
            ..creeping
        };
        assert_eq!(reversed.truly(50.0, 0.0, 50.0), (50.0, false));
        assert_eq!(reversed.truly(80.0, 0.0, 50.0), (20.0, false));
        assert_eq!(
            reversed.truly(250.0, 0.0, 50.0),
            (-100.0, true),
            "its end, mirrored"
        );
        assert_eq!(
            reversed.truly(50.0, 10.0, 50.0),
            (30.0, false),
            "its creep, as counted"
        );
        let mut config = VirtualStageConfig::default();
        config.axes[2] = VirtualAxis {
            reversed: true,
            ..config.axes[2]
        };
        assert_eq!(
            config.truly(at(1.0, 2.0, 3.0), 0.0),
            (at(1.0, 2.0, -3.0), [false; 3])
        );
    }

    #[test]
    fn an_end_past_its_travel_a_creep_too_fast_and_a_home_past_its_end_are_refused() {
        let mut bad = VirtualStageConfig::default();
        bad.axes[0].end = Some(Span {
            min: -60_000.0,
            max: 0.0,
        });
        bad.axes[1].end = Some(Span { min: 5.0, max: 5.0 });
        bad.axes[2].creep_um_min = 101.0;
        let said = bad.check().unwrap_err().message().to_owned();
        for each in [
            "x: an end of travel from -60000 to 0 µm",
            "y: an end of travel from 5 to 5 µm",
            "z: a creep of 101 µm a minute",
        ] {
            assert!(said.contains(each), "{each:?} in {said:?}");
        }
        let mut astray = VirtualStageConfig {
            start: at(0.0, 100.0, 0.0),
            ..VirtualStageConfig::default()
        };
        astray.axes[0].end = Some(Span {
            min: 10.0,
            max: 40_000.0,
        });
        astray.axes[1].end = Some(Span {
            min: -50.0,
            max: 50.0,
        });
        let said = astray.check().unwrap_err().message().to_owned();
        assert!(
            said.contains("its home: x: 0 µm is past its end of travel, 10 to 40000 µm"),
            "{said}"
        );
        assert!(
            said.contains("where it starts: y: 100 µm is past its end of travel"),
            "{said}"
        );
        astray.axes[0].end = Some(Span {
            min: -10.0,
            max: 40_000.0,
        });
        astray.start = at(0.0, 0.0, 0.0);
        astray.check().unwrap();
    }
}
