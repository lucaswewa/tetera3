//! grblHAL's ways, as the simulated stage keeps them: its controller's states, and the alarms
//! that stop it, each by grblHAL's number (ADR-0024, and P0.06's reading of grblHAL in
//! `docs/hal-walkthrough/stage.md`).

use std::fmt;
use tetera_hal::stage::StageState;

/// The states of grblHAL's controller that the stage passes through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GrblState {
    /// Still, and ready.
    Idle,
    /// Moving to a target.
    Run,
    /// A move slowing to rest after a feed hold: how a halt stills a move.
    Hold,
    /// Jogging, or a jog slowing to rest after its cancel.
    Jog,
    /// Homing.
    Home,
    /// Stopped by an alarm: it must be homed before it moves again.
    Alarm,
}

impl GrblState {
    /// The state as the HAL knows it: a hold is a move slowing to rest.
    pub fn hal(self) -> StageState {
        match self {
            GrblState::Idle => StageState::Idle,
            GrblState::Run | GrblState::Hold => StageState::Moving,
            GrblState::Jog => StageState::Jogging,
            GrblState::Home => StageState::Homing,
            GrblState::Alarm => StageState::Alarm,
        }
    }
}

/// Why the stage is in alarm: the grblHAL alarms it raises, each with grblHAL's number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Alarm {
    /// A hard limit switch was hit, during a move: grblHAL's alarm 1.
    HardLimit,
    /// A move's target was past the controller's soft limits: the feed held, and the
    /// position was kept. grblHAL's alarm 2.
    SoftLimit,
    /// A homing was reset before it ended: grblHAL's alarm 6.
    HomingReset,
    /// It doesn't know where it is, at its start or back from a disconnection, and must be
    /// homed: grblHAL's alarm 11.
    HomingRequired,
    /// A motor stalled: its driver's fault, grblHAL's alarm 17.
    MotorFault,
}

impl Alarm {
    /// grblHAL's number for it, as `ALARM:<n>` reports it.
    pub fn code(self) -> u8 {
        match self {
            Alarm::HardLimit => 1,
            Alarm::SoftLimit => 2,
            Alarm::HomingReset => 6,
            Alarm::HomingRequired => 11,
            Alarm::MotorFault => 17,
        }
    }

    /// What brought it, in words.
    pub fn cause(self) -> &'static str {
        match self {
            Alarm::HardLimit => "it hit a hard limit",
            Alarm::SoftLimit => "its target was past its soft limits",
            Alarm::HomingReset => "its homing was halted",
            Alarm::HomingRequired => "it can't vouch for where it is",
            Alarm::MotorFault => "it stalled, a motor fault",
        }
    }
}

impl fmt::Display for Alarm {
    /// Its cause, and grblHAL's number for it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (grblHAL's alarm {})", self.cause(), self.code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grblhal_states_are_the_hals_and_its_alarms_keep_grblhals_numbers() {
        use GrblState::*;
        let hal: Vec<StageState> = [Idle, Run, Hold, Jog, Home, Alarm]
            .iter()
            .map(|s| s.hal())
            .collect();
        assert_eq!(
            hal,
            [
                StageState::Idle,
                StageState::Moving,
                StageState::Moving,
                StageState::Jogging,
                StageState::Homing,
                StageState::Alarm
            ]
        );
        let codes: Vec<u8> = [
            super::Alarm::HardLimit,
            super::Alarm::SoftLimit,
            super::Alarm::HomingReset,
            super::Alarm::HomingRequired,
            super::Alarm::MotorFault,
        ]
        .iter()
        .map(|a| a.code())
        .collect();
        assert_eq!(codes, [1, 2, 6, 11, 17]);
        assert_eq!(
            super::Alarm::HomingReset.to_string(),
            "its homing was halted (grblHAL's alarm 6)"
        );
    }
}
