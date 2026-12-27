//! What crosses ABI 1 in a device's calls, as JSON (ADR-0037, P2.25): each [`Ask`] the host
//! makes of a library's device through the extension's `call`. Both sides build them from
//! this type, so that they can't drift apart.
//!
//! - **An ask** names its call, `"call": "camera.snap"`, and gives its arguments by name, as
//!   a run's call of the same device does ([`crate::calls::Request`]): with the calls a run
//!   doesn't make added, each device's `capabilities` and the camera's `start`. A field the
//!   library doesn't know is let through, as a later 1.x may add one (ADR-0035); a call it
//!   doesn't know is refused. One whose values JSON can't carry, as a number that
//!   isn't finite, which would cross as `null`, is refused before it crosses, as an invalid
//!   argument, as the HAL's devices refuse such a value.
//! - **Its answer** is the HAL's call's, as JSON, through the host's `answer`: `null` for a
//!   call that answers nothing. A snap's frame crosses beside it, through the host's `frame`
//!   and `deliver`.

use serde::{Deserialize, Serialize};
use std::time::Duration;
use tetera_ext_api::core::{Error, StagePos};
use tetera_ext_api::hal::{Backlash, CameraConfig, LightState, Velocity};

/// One call the host makes of a library's device, as the HAL's trait would be called.
// Each is made, and read, once: never kept, nor many at a time.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "call")]
pub(crate) enum Ask {
    /// What the camera can do.
    #[serde(rename = "camera.capabilities")]
    CameraCapabilities,
    /// How the camera is configured.
    #[serde(rename = "camera.config")]
    CameraConfig,
    /// Configures the camera.
    #[serde(rename = "camera.configure")]
    CameraConfigure {
        /// As what.
        config: CameraConfig,
    },
    /// Starts the camera's stream: its frames, given for this call, go to the host's sink.
    #[serde(rename = "camera.start")]
    CameraStart,
    /// Stops the camera's stream.
    #[serde(rename = "camera.stop")]
    CameraStop,
    /// Whether the camera streams.
    #[serde(rename = "camera.is_streaming")]
    CameraIsStreaming,
    /// Takes one frame, given for this call.
    #[serde(rename = "camera.snap")]
    CameraSnap {
        /// How long to wait for it.
        timeout: Duration,
    },
    /// Triggers the camera.
    #[serde(rename = "camera.trigger")]
    CameraTrigger,
    /// Waits until the camera's automatic settings have settled.
    #[serde(rename = "camera.wait")]
    CameraWait {
        /// How long.
        timeout: Duration,
    },
    /// The camera's vendor features.
    #[serde(rename = "camera.features")]
    CameraFeatures,
    /// A vendor feature's value.
    #[serde(rename = "camera.feature")]
    CameraFeature {
        /// Which.
        name: String,
    },
    /// Sets a vendor feature.
    #[serde(rename = "camera.set_feature")]
    CameraSetFeature {
        /// Which.
        name: String,
        /// To what.
        value: serde_json::Value,
    },
    /// What the stage can do.
    #[serde(rename = "stage.capabilities")]
    StageCapabilities,
    /// The stage's reading.
    #[serde(rename = "stage.reading")]
    StageReading,
    /// Moves the stage to `target`.
    #[serde(rename = "stage.move_to")]
    StageMoveTo {
        /// Where to.
        target: StagePos,
        /// How fast, if not as fast as it goes.
        speed: Option<f64>,
    },
    /// Moves the stage by `delta`.
    #[serde(rename = "stage.move_by")]
    StageMoveBy {
        /// How far.
        delta: StagePos,
        /// How fast, if not as fast as it goes.
        speed: Option<f64>,
    },
    /// Jogs the stage.
    #[serde(rename = "stage.jog")]
    StageJog {
        /// How fast, along each axis.
        velocity: Velocity,
    },
    /// Stops the stage's jog.
    #[serde(rename = "stage.stop_jog")]
    StageStopJog,
    /// Halts the stage.
    #[serde(rename = "stage.halt")]
    StageHalt,
    /// Homes the stage.
    #[serde(rename = "stage.home")]
    StageHome,
    /// Waits until the stage is still.
    #[serde(rename = "stage.wait")]
    StageWait {
        /// How long.
        timeout: Duration,
    },
    /// The stage's backlash compensation.
    #[serde(rename = "stage.backlash")]
    StageBacklash,
    /// Sets the stage's backlash compensation.
    #[serde(rename = "stage.set_backlash")]
    StageSetBacklash {
        /// To what.
        backlash: Backlash,
    },
    /// What the light can do.
    #[serde(rename = "light.capabilities")]
    LightCapabilities,
    /// A channel's state.
    #[serde(rename = "light.state")]
    LightState {
        /// Which.
        channel: String,
    },
    /// Sets a channel's state.
    #[serde(rename = "light.set")]
    LightSet {
        /// Which.
        channel: String,
        /// To what.
        state: LightState,
    },
    /// Turns a channel on.
    #[serde(rename = "light.on")]
    LightOn {
        /// Which.
        channel: String,
    },
    /// Turns a channel off.
    #[serde(rename = "light.off")]
    LightOff {
        /// Which.
        channel: String,
    },
    /// Sets a channel's level.
    #[serde(rename = "light.set_level")]
    LightSetLevel {
        /// Which.
        channel: String,
        /// To what.
        level: f64,
    },
    /// Flashes a channel.
    #[serde(rename = "light.flash")]
    LightFlash {
        /// Which.
        channel: String,
        /// How bright.
        level: f64,
        /// For how long.
        duration: Duration,
    },
    /// Waits until the light's work has ended.
    #[serde(rename = "light.wait")]
    LightWait {
        /// How long.
        timeout: Duration,
    },
}

impl Ask {
    /// Its call's name, as it crosses: `camera.snap`.
    pub fn name(&self) -> String {
        let json = serde_json::to_value(self).unwrap_or_default();
        (json.get("call").and_then(|call| call.as_str()))
            .unwrap_or("a call")
            .to_owned()
    }

    /// As JSON, which reads back as it: or, as an invalid argument, why not, as a number that
    /// isn't finite, which JSON can't carry, and the HAL's devices refuse.
    pub fn to_json(&self) -> Result<String, Error> {
        let json = serde_json::to_string(self)
            .map_err(|e| Error::internal(format!("a device's call won't serialise: {e}")))?;
        let back: Option<Ask> = serde_json::from_str(&json).ok();
        if back.as_ref() != Some(self) {
            return Err(Error::invalid_argument(format!(
                "`{}` is given a value that JSON can't carry across ABI 1, such as a number \
                 that isn't finite",
                self.name()
            )));
        }
        Ok(json)
    }
}
