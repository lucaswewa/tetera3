//! A fixture for the ABI's tests (P2.25): the extension `org.example.devices`, a third party's
//! devices from a library, and `tetera-ext-sdk`'s worked example of a device extension. It is
//! written against `tetera-ext-api` as a provider built into the server is, and exported as
//! a library with `tetera_ext_sdk::export!`. Its devices are the HAL's fakes, made across the
//! boundary on the server's clock:
//!
//! - `example-camera`: a camera, its frame rate a setting, which the server streams as it
//!   streams its own;
//! - `example-stage`: a stage, whose moves take the time its speeds say;
//! - `example-light`: a light of two channels;
//! - `example-panics`: a camera that says what it can do, and panics in every other call:
//!   the server fails it, saying why, and goes on.
//!
//! Its package's manifest, `manifest.toml` beside this crate, names the four kinds, as the
//! server checks it against what the library registers.

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_ext_api::hal::fake::{FakeCamera, FakeIllumination, FakeStage, Pace};
use tetera_ext_api::hal::{CameraCapabilities, CameraConfig, CameraEvent, Feature, FrameSink};
use tetera_ext_api::prelude::*;
use tetera_ext_api::schemars::JsonSchema;
use tetera_ext_api::serde::{Deserialize, Serialize};
use tetera_ext_api::ui::Number;

/// The extension's ID, as its package's manifest says it.
pub const ID: &str = "org.example.devices";

/// Registers the fixture's device providers, as the server registers its own.
pub fn register(r: &mut Registrar) -> Result<()> {
    r.device(Arc::new(Fake::new("example-camera", Role::Camera, camera)?))?;
    r.device(Arc::new(Fake::new("example-stage", Role::Stage, stage)?))?;
    r.device(Arc::new(Fake::new(
        "example-light",
        Role::Illumination,
        light,
    )?))?;
    r.device(Arc::new(Fake::new("example-panics", Role::Camera, panics)?))
}

tetera_ext_sdk::export!(About::new(ID, "Devices", Version::new(0, 1, 0)), register);

/// A device's settings, as the server's configuration gives them, checked by their schema
/// and by reading them as this type.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", default, deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Rate {
    /// A camera's most frames a second.
    #[schemars(range(min = 1, max = 120))]
    max_fps: f64,
}

impl Default for Rate {
    fn default() -> Self {
        Self { max_fps: 30.0 }
    }
}

/// A provider of one of the fixture's devices: its descriptor and settings, and how it makes
/// its device, on the clock and with the settings it is given.
struct Fake {
    descriptor: DeviceDescriptor,
    settings: Settings,
    make: fn(Arc<dyn Clock>, Rate) -> Device,
}

impl Fake {
    /// The provider of `kind`, for `role`, that makes its devices with `make`.
    fn new(kind: &str, role: Role, make: fn(Arc<dyn Clock>, Rate) -> Device) -> Result<Self> {
        let settings = Settings::typed::<Rate>(1)?;
        let panel = Panel::new(vec![
            Number::new("max_fps", "Frame rate").unit("fps").into(),
        ]);
        let descriptor = DeviceDescriptor::new(
            kind,
            role,
            format!("Example {role}"),
            settings.schema().clone(),
        )
        .blurb(format!(
            "The HAL's fake {role}, from a third party's library."
        ))
        .panel(panel);
        Ok(Self {
            descriptor,
            settings,
            make,
        })
    }
}

impl DeviceProvider for Fake {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn create(&self, setup: &Setup) -> Result<Device> {
        let rate: Rate = parse(setup.settings.clone())?;
        Ok((self.make)(setup.clock.clone(), rate))
    }
}

fn camera(clock: Arc<dyn Clock>, rate: Rate) -> Device {
    Device::Camera(Arc::new(FakeCamera::new(clock, rate.max_fps)))
}

fn stage(clock: Arc<dyn Clock>, _: Rate) -> Device {
    Device::Stage(Arc::new(FakeStage::new(clock, Pace::Timed)))
}

fn light(clock: Arc<dyn Clock>, _: Rate) -> Device {
    Device::Illumination(Arc::new(FakeIllumination::new(clock)))
}

fn panics(clock: Arc<dyn Clock>, rate: Rate) -> Device {
    Device::Camera(Arc::new(Panics(FakeCamera::new(clock, rate.max_fps))))
}

/// A camera that says what it can do, and whose events can be followed, but panics in every
/// other call.
struct Panics(FakeCamera);

/// Panics, as `Panics` does in `call`.
fn panic_in(call: &str) -> ! {
    panic!("the example camera panics in `{call}`, on purpose")
}

impl Camera for Panics {
    fn capabilities(&self) -> CameraCapabilities {
        self.0.capabilities()
    }

    fn config(&self) -> CameraConfig {
        panic_in("config")
    }

    fn configure(&self, _: &CameraConfig) -> Result<()> {
        panic_in("configure")
    }

    fn start(&self, _: Arc<dyn FrameSink>) -> Result<()> {
        panic_in("start")
    }

    fn stop(&self) -> Result<()> {
        panic_in("stop")
    }

    fn is_streaming(&self) -> bool {
        panic_in("is_streaming")
    }

    fn snap(&self, _: Duration, _: &Cancel) -> Result<Frame> {
        panic_in("snap")
    }

    fn trigger(&self) -> Result<()> {
        panic_in("trigger")
    }

    fn wait(&self, _: Duration, _: &Cancel) -> Result<CameraConfig> {
        panic_in("wait")
    }

    fn features(&self) -> Vec<Feature> {
        panic_in("features")
    }

    fn feature(&self, _: &str) -> Result<tetera_ext_api::serde_json::Value> {
        panic_in("feature")
    }

    fn set_feature(&self, _: &str, _: &tetera_ext_api::serde_json::Value) -> Result<()> {
        panic_in("set_feature")
    }

    fn subscribe(&self) -> Receiver<CameraEvent> {
        self.0.subscribe()
    }
}
