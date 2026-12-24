//! Faults on demand: each of the simulated stage's and camera's, by name, as `inject` takes
//! them, and what `faults` shows of them.
//!
//! - **The stage's** come at once (a hard limit, a disconnection, a reconnection), or with
//!   its next move (a stall, a refusal, a soft limit), as [`StageFault`] says. One that waits
//!   for a move can't be seen or called off: the stage has no way to.
//! - **The camera's** come at once. Its connection and its stall are as this Thing told it:
//!   the camera doesn't say whether it is connected, and says it has stalled only once a
//!   stream has. It says what it has lost.
//! - **`clear` undoes what can be undone without moving anything:** it reconnects what has
//!   gone and resumes a stalled camera. A stage back from a disconnection is in alarm, as
//!   one in alarm stays, until it is homed, through the `stage` Thing's `home`: clearing
//!   never moves the stage.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::{Error, Result};
use tetera_sim_camera::CameraFault;
use tetera_sim_stage::{Alarm, GrblState, StageFault};

/// The most frames one `camera_drop_frames` loses.
pub const MOST_DROPPED: u64 = 10_000;

/// A fault, as `inject` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    /// The stage's next move stalls halfway through its time, in alarm: a motor fault,
    /// grblHAL's alarm 17.
    StageStall,
    /// The stage's next move, jog or homing is refused, as a hardware error: nothing moves.
    StageRefuseMove,
    /// The stage's next move is past the controller's soft limits: it doesn't start, and
    /// the stage is in alarm where it is, grblHAL's alarm 2.
    StageSoftLimit,
    /// A hard limit switch, now: the stage stops dead where it is, in alarm, grblHAL's
    /// alarm 1.
    StageHardLimit,
    /// The stage stops answering, now: every call that needs it fails, until it is back.
    StageDisconnect,
    /// The stage answers again, in alarm until it is homed, as it can't vouch for where it
    /// is: grblHAL's alarm 11.
    StageReconnect,
    /// The camera's stream stalls, as a camera whose link has hung: it gives nothing, and
    /// says nothing, until it resumes.
    CameraStall,
    /// The camera's stream goes on from a stall.
    CameraResume,
    /// The camera's stream loses its next frames, `frames` of them, each said as missed.
    CameraDropFrames,
    /// The camera goes: every call that needs it fails, and its stream gives nothing, until
    /// it is back.
    CameraDisconnect,
    /// The camera is back, and a stream that ran gives frames again.
    CameraReconnect,
}

impl Fault {
    /// Every fault, the stage's first.
    pub const ALL: [Fault; 11] = [
        Fault::StageStall,
        Fault::StageRefuseMove,
        Fault::StageSoftLimit,
        Fault::StageHardLimit,
        Fault::StageDisconnect,
        Fault::StageReconnect,
        Fault::CameraStall,
        Fault::CameraResume,
        Fault::CameraDropFrames,
        Fault::CameraDisconnect,
        Fault::CameraReconnect,
    ];

    /// Its name, as it serialises.
    pub fn name(self) -> &'static str {
        match self {
            Fault::StageStall => "stage_stall",
            Fault::StageRefuseMove => "stage_refuse_move",
            Fault::StageSoftLimit => "stage_soft_limit",
            Fault::StageHardLimit => "stage_hard_limit",
            Fault::StageDisconnect => "stage_disconnect",
            Fault::StageReconnect => "stage_reconnect",
            Fault::CameraStall => "camera_stall",
            Fault::CameraResume => "camera_resume",
            Fault::CameraDropFrames => "camera_drop_frames",
            Fault::CameraDisconnect => "camera_disconnect",
            Fault::CameraReconnect => "camera_reconnect",
        }
    }

    /// The stage's fault it is, if it is one of the stage's.
    pub(crate) fn stage(self) -> Option<StageFault> {
        Some(match self {
            Fault::StageStall => StageFault::Stall,
            Fault::StageRefuseMove => StageFault::RefuseMove,
            Fault::StageSoftLimit => StageFault::SoftLimit,
            Fault::StageHardLimit => StageFault::HardLimit,
            Fault::StageDisconnect => StageFault::Disconnect,
            Fault::StageReconnect => StageFault::Reconnect,
            _ => return None,
        })
    }

    /// The camera's fault it is, losing `frames` frames if it drops them, if it is one of the
    /// camera's.
    pub(crate) fn camera(self, frames: u64) -> Option<CameraFault> {
        Some(match self {
            Fault::CameraStall => CameraFault::Stall,
            Fault::CameraResume => CameraFault::Resume,
            Fault::CameraDropFrames => CameraFault::DropFrames(frames),
            Fault::CameraDisconnect => CameraFault::Disconnect,
            Fault::CameraReconnect => CameraFault::Reconnect,
            _ => return None,
        })
    }
}

/// What `inject` takes: a fault, and for `camera_drop_frames`, how many frames it loses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inject {
    /// The fault.
    pub fault: Fault,
    /// For `camera_drop_frames` alone: how many frames are lost, from 1 to 10,000; 1 if
    /// not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 10_000))]
    pub frames: Option<u64>,
}

impl Inject {
    /// The frames it drops: [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) for a
    /// count out of its range, or one given for another fault.
    pub(crate) fn frames(&self) -> Result<u64> {
        match (self.fault, self.frames) {
            (Fault::CameraDropFrames, None) => Ok(1),
            (Fault::CameraDropFrames, Some(n)) if (1..=MOST_DROPPED).contains(&n) => Ok(n),
            (Fault::CameraDropFrames, Some(n)) => Err(Error::invalid_argument(format!(
                "dropping {n} frames: from 1 to {MOST_DROPPED}"
            ))),
            (fault, Some(_)) => Err(Error::invalid_argument(format!(
                "`frames` is for `camera_drop_frames`, not `{}`",
                fault.name()
            ))),
            (_, None) => Ok(0),
        }
    }
}

/// What the stage's controller is doing, as grblHAL names its states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Controller {
    /// Still, and ready.
    Idle,
    /// Moving to a target.
    Run,
    /// A move slowing to rest after a feed hold.
    Hold,
    /// Jogging.
    Jog,
    /// Homing.
    Home,
    /// Stopped by an alarm: it must be homed before it moves again.
    Alarm,
}

impl From<GrblState> for Controller {
    fn from(state: GrblState) -> Self {
        match state {
            GrblState::Idle => Controller::Idle,
            GrblState::Run => Controller::Run,
            GrblState::Hold => Controller::Hold,
            GrblState::Jog => Controller::Jog,
            GrblState::Home => Controller::Home,
            GrblState::Alarm => Controller::Alarm,
        }
    }
}

/// Why the stage is in alarm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlarmInfo {
    /// grblHAL's number for it, as `ALARM:<n>` reports it.
    pub code: u8,
    /// What brought it, in words.
    pub cause: String,
}

impl From<Alarm> for AlarmInfo {
    fn from(alarm: Alarm) -> Self {
        Self {
            code: alarm.code(),
            cause: alarm.cause().to_owned(),
        }
    }
}

/// The simulated stage's faults, as they show now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StageFaults {
    /// Whether it answers.
    pub connected: bool,
    /// What its controller is doing.
    pub state: Controller,
    /// Why it is in alarm, if it is: until it is homed.
    pub alarm: Option<AlarmInfo>,
}

/// The simulated camera's faults, as they show now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CameraFaults {
    /// Whether it is there: not from a disconnection until a reconnection, as this Thing
    /// told it.
    pub connected: bool,
    /// Whether it was told to stall, and not yet to resume: its stream gives nothing while
    /// it runs.
    pub stalled: bool,
    /// The frames its streams have lost since it was made, those dropped on demand among
    /// them.
    pub lost_frames: u64,
}

/// The simulated devices' faults, as they show now: each of a device that is the
/// simulator's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Faults {
    /// The stage's, if it is the simulator's.
    pub stage: Option<StageFaults>,
    /// The camera's, if it is the simulator's.
    pub camera: Option<CameraFaults>,
}

/// The camera's connection and stall, as this Thing told it, which the camera doesn't say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Told {
    /// Whether it is there.
    pub(crate) connected: bool,
    /// Whether it was told to stall, and not yet to resume.
    pub(crate) stalled: bool,
}

impl Default for Told {
    /// There, and streaming: as the camera starts.
    fn default() -> Self {
        Self {
            connected: true,
            stalled: false,
        }
    }
}

impl Told {
    /// As it is once the camera has been told `fault`.
    pub(crate) fn after(self, fault: CameraFault) -> Self {
        match fault {
            CameraFault::Stall => Self {
                stalled: true,
                ..self
            },
            CameraFault::Resume => Self {
                stalled: false,
                ..self
            },
            CameraFault::Disconnect => Self {
                connected: false,
                ..self
            },
            CameraFault::Reconnect => Self {
                connected: true,
                ..self
            },
            CameraFault::DropFrames(_) => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tetera_core::ErrorKind;

    #[test]
    fn every_fault_is_named_as_it_serialises_and_is_one_devices() {
        for fault in Fault::ALL {
            assert_eq!(serde_json::to_value(fault).unwrap(), json!(fault.name()));
            let read: Fault = serde_json::from_value(json!(fault.name())).unwrap();
            assert_eq!(read, fault);
            // The stage's or the camera's, never both.
            assert_ne!(
                fault.stage().is_some(),
                fault.camera(1).is_some(),
                "{fault:?}"
            );
            assert_eq!(fault.stage().is_some(), fault.name().starts_with("stage_"));
        }
        assert_eq!(
            Fault::CameraDropFrames.camera(7),
            Some(CameraFault::DropFrames(7))
        );
    }

    #[test]
    fn frames_are_for_dropping_frames_alone() {
        let inject = |v| serde_json::from_value::<Inject>(v).unwrap();
        let drop = inject(json!({"fault": "camera_drop_frames"}));
        assert_eq!(drop.frames().unwrap(), 1);
        let five = inject(json!({"fault": "camera_drop_frames", "frames": 5}));
        assert_eq!(five.frames().unwrap(), 5);
        for wrong in [
            json!({"fault": "camera_drop_frames", "frames": 0}),
            json!({"fault": "camera_drop_frames", "frames": MOST_DROPPED + 1}),
            json!({"fault": "camera_stall", "frames": 5}),
        ] {
            let e = inject(wrong.clone()).frames().unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{wrong}");
        }
        assert_eq!(inject(json!({"fault": "stage_stall"})).frames().unwrap(), 0);
        assert!(serde_json::from_value::<Inject>(json!({"fault": "gremlins"})).is_err());
        assert!(serde_json::from_value::<Inject>(json!({"fault": "stage_stall", "x": 1})).is_err());
    }

    #[test]
    fn what_the_camera_was_told_follows_each_fault() {
        let told = Told::default();
        assert_eq!(
            told,
            Told {
                connected: true,
                stalled: false
            }
        );
        let gone = told
            .after(CameraFault::Disconnect)
            .after(CameraFault::Stall);
        assert_eq!(
            gone,
            Told {
                connected: false,
                stalled: true
            }
        );
        assert_eq!(gone.after(CameraFault::DropFrames(3)), gone);
        let back = gone
            .after(CameraFault::Reconnect)
            .after(CameraFault::Resume);
        assert_eq!(back, told);
    }

    #[test]
    fn the_controllers_states_and_alarms_read_as_grblhal_names_them() {
        assert_eq!(
            serde_json::to_value(Controller::from(GrblState::Alarm)).unwrap(),
            "alarm"
        );
        assert_eq!(Controller::from(GrblState::Hold), Controller::Hold);
        let alarm = AlarmInfo::from(Alarm::HomingRequired);
        assert_eq!(alarm.code, 11);
        assert_eq!(alarm.cause, Alarm::HomingRequired.cause());
    }
}
