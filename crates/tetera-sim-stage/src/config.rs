//! What the simulated stage is made of: three axes, each with its travel, its fastest speed
//! and acceleration, its scale in steps per µm and the play in its drive; where it homes and
//! where it starts; and how it homes.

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
}
