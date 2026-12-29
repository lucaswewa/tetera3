//! The simulated light (ADR-0016), the device `sim-light`: one channel, `transmitted`,
//! dimmable, its colour temperature set from 2,700 to 6,500 K or left to the camera's own.
//! It keeps and checks its state as the HAL's manual light does ([`ManualIllumination`]),
//! and doesn't flash. Ported from Tetera's simulator (`light.rs`, its P1.12a's).
//!
//! - **It starts on, at full,** its colour temperature unset. The simulated camera follows
//!   the instrument's light ([`Rig::light`](crate::Rig::light)), and keeps its own colour where
//!   the light's state sets none ([`Light::as_set`](crate::light::Light::as_set)). So in this
//!   light it draws what it draws without one, to the bit, until the light is changed.
//! - **Off,** the camera's sensor sees no light: its frames are its dark signal alone, its
//!   offset, dark current and noise, with its fixed pattern where it has one.
//! - **Its level** scales the camera's own light, and a colour temperature set on it is the
//!   colour the camera sees, from the next frame.
//! - **Its provider,** [`SimLights`], has no settings: how bright the light is, how warm and
//!   how evenly it fills the field are the camera's to say, in its own settings.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_ext_api::prelude::*;
use tetera_hal::illumination::{
    IlluminationCapabilities, IlluminationEvent, LightChannel, LightState, ManualIllumination,
};
use tetera_hal::span::Span;

/// The kind of device its provider provides.
pub const KIND: &str = "sim-light";

/// The version of its provider's settings.
pub const VERSION: u32 = 1;

/// Its one channel, which lights the slide from below.
pub const CHANNEL: &str = "transmitted";

/// The colour temperatures its channel can be set to, K.
pub const KELVINS: Span = Span {
    min: 2_700.0,
    max: 6_500.0,
};

/// How its channel is set to begin with: on, at full, its colour temperature the camera's
/// own.
pub const AT_FULL: LightState = LightState {
    on: true,
    level: 1.0,
    colour_temperature_k: None,
};

/// The simulated light: what it is set to, kept and checked as a light set by hand keeps it.
#[derive(Debug)]
pub struct VirtualIllumination {
    light: ManualIllumination,
}

impl VirtualIllumination {
    /// The light, on at full ([`AT_FULL`]).
    pub fn new() -> Result<Self> {
        let light = ManualIllumination::new(IlluminationCapabilities {
            model: "Tetera simulated light".into(),
            channels: vec![LightChannel {
                name: CHANNEL.into(),
                dimmable: true,
                colour_temperature_k: Some(KELVINS),
                flash_ms: None,
            }],
        });
        light.set(CHANNEL, AT_FULL)?;
        Ok(Self { light })
    }
}

impl Illumination for VirtualIllumination {
    fn capabilities(&self) -> IlluminationCapabilities {
        self.light.capabilities()
    }

    fn state(&self, channel: &str) -> Result<LightState> {
        self.light.state(channel)
    }

    fn set(&self, channel: &str, state: LightState) -> Result<()> {
        self.light.set(channel, state)
    }

    fn flash(&self, channel: &str, level: f64, duration: Duration) -> Result<()> {
        self.light.flash(channel, level, duration)
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<Vec<LightState>> {
        self.light.wait(timeout, cancel)
    }

    fn subscribe(&self) -> Receiver<IlluminationEvent> {
        self.light.subscribe()
    }

    /// Itself: the simulator's own crates know it by its type.
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

/// The settings of the simulated light's provider: none, since the camera's settings say
/// what its light gives.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SimLightSettings {}

/// The provider of simulated lights.
pub struct SimLights {
    descriptor: DeviceDescriptor,
    settings: Settings,
}

impl SimLights {
    /// The provider, its settings read as [`SimLightSettings`].
    pub fn new() -> Result<Self> {
        let settings = Settings::typed::<SimLightSettings>(VERSION)?;
        let descriptor = DeviceDescriptor::new(
            KIND,
            Role::Illumination,
            "Simulated light",
            settings.schema().clone(),
        )
        .blurb(
            "A dimmable light under the simulated slide, which the simulated camera images in. \
             It starts on, at full.",
        );
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl DeviceProvider for SimLights {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The light, on at full. It needs no other device: the host makes it before the camera,
    /// which finds it among the devices made before it.
    fn create(&self, setup: &Setup) -> Result<Device> {
        let SimLightSettings {} = parse(setup.settings.clone())?;
        Ok(Device::Illumination(Arc::new(VirtualIllumination::new()?)))
    }
}

#[cfg(test)]
mod tests;
