//! The device provider `sim-camera` (ADR-0015): its settings, its panel, and the camera it
//! makes on the instrument's stage, through its objective turret and in its light where it
//! has them.

use crate::camera::{MOST_NOISE, Rig, VirtualCamera};
use crate::light::Light;
use crate::optics::Optics;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tetera_ext_api::prelude::*;
use tetera_ext_api::ui::{Group, Integer, Number, Select, TextField};
use tetera_sim_sample::{BlobConfig, GlassConfig, SpecimenConfig, TissueConfig};

/// The kind of device it provides.
pub const KIND: &str = "sim-camera";

/// The version of its settings.
pub const VERSION: u32 = 1;

/// The sensor's sites each way: from this few.
pub const LEAST_SITES: u32 = 64;

/// The sensor's sites each way: to this many.
pub const MOST_SITES: u32 = 4_096;

/// The simulated camera's settings: its sensor, the specimen on the slide and where it is in
/// focus, its own objective and light, for an instrument that has none, and its noise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SimCameraSettings {
    /// The sensor's sites across: a multiple of 8, from 64 to 4,096.
    pub width: u32,
    /// The sensor's sites down: a multiple of 8, from 64 to 4,096.
    pub height: u32,
    /// The sites' pitch, µm: from 0.5 to 50.
    pub pixel_um: f64,
    /// Its full frames' fastest rate, frames a second: from 0.1 to 500; its binned modes'
    /// twice and four times it.
    pub max_fps: f64,
    /// The specimen on the slide.
    pub specimen: SpecimenConfig,
    /// The stage's z, µm, at which the focal plane lies at the slide's plane: the specimen's
    /// lower face, where it is flat.
    pub focus_z_um: f64,
    /// Its own objective's magnification, for an instrument with no objective turret.
    pub magnification: f64,
    /// Its own objective's numerical aperture.
    pub numerical_aperture: f64,
    /// The refractive index between its own objective and the specimen: 1 for air.
    pub immersion_index: f64,
    /// How much darker the field's corners are than its middle, from 0 to 1, through any
    /// objective.
    pub vignetting: f32,
    /// Its light at its fullest: photoelectrons a ms through bare glass at the field's
    /// middle, on a green site of quantum efficiency 1.
    pub light_intensity: f32,
    /// Its light's colour temperature, K, where the illumination sets none.
    pub colour_temperature_k: f32,
    /// How uneven its light is: the largest difference from even, as a share, up to 0.5.
    pub light_unevenness: f32,
    /// The illumination's channel that lights the slide: its first, if empty.
    pub light_channel: String,
    /// How noisy its sensor is, as a share of the model's read noise and dark current: from
    /// 0 to 10.
    pub noise: f32,
    /// The seed of its sensor's noise and fixed pattern.
    pub seed: u64,
}

impl Default for SimCameraSettings {
    /// A sensor of 1,600 × 1,200 sites 2.4 µm apart, at 15 full frames a second; blobs, in
    /// focus at a z of 0; Mitutoyo's 10× NA 0.28, dry; Tetera's light and noise.
    fn default() -> Self {
        let (optics, light) = (Optics::default(), Light::default());
        Self {
            width: 1_600,
            height: 1_200,
            pixel_um: 2.4,
            max_fps: 15.0,
            specimen: SpecimenConfig::default(),
            focus_z_um: 0.0,
            magnification: optics.magnification,
            numerical_aperture: optics.numerical_aperture,
            immersion_index: optics.immersion_index,
            vignetting: optics.vignetting,
            light_intensity: light.intensity,
            colour_temperature_k: light.colour_temperature,
            light_unevenness: light.unevenness,
            light_channel: String::new(),
            noise: 1.0,
            seed: 1,
        }
    }
}

impl SimCameraSettings {
    /// Its own objective's optics.
    pub fn optics(&self) -> Optics {
        Optics {
            magnification: self.magnification,
            numerical_aperture: self.numerical_aperture,
            immersion_index: self.immersion_index,
            vignetting: self.vignetting,
        }
    }

    /// Its own light, at its fullest.
    pub fn light(&self) -> Light {
        Light {
            intensity: self.light_intensity,
            colour_temperature: self.colour_temperature_k,
            unevenness: self.light_unevenness,
        }
    }

    /// Whether they are settings the camera takes: [`ErrorKind::InvalidArgument`] naming
    /// each that isn't. The specimen is checked as it is built.
    pub fn check(&self) -> Result<()> {
        let mut problems = Vec::new();
        for (what, sites) in [("width", self.width), ("height", self.height)] {
            if !(LEAST_SITES..=MOST_SITES).contains(&sites) || sites % 8 != 0 {
                problems.push(format!(
                    "a {what} of {sites} sites: a multiple of 8, from {LEAST_SITES} to \
                     {MOST_SITES}"
                ));
            }
        }
        if !(0.5..=50.0).contains(&self.pixel_um) {
            problems.push(format!("a pitch of {} µm: from 0.5 to 50", self.pixel_um));
        }
        if !(0.1..=500.0).contains(&self.max_fps) {
            problems.push(format!(
                "a rate of {} frames a second: from 0.1 to 500",
                self.max_fps
            ));
        }
        if !self.focus_z_um.is_finite() {
            problems.push(format!("a z in focus of {} µm", self.focus_z_um));
        }
        if !(0.0..=MOST_NOISE).contains(&self.noise) {
            problems.push(format!("a noise of {}: from 0 to {MOST_NOISE}", self.noise));
        }
        for e in [self.optics().check(), self.light().check()]
            .into_iter()
            .filter_map(Result::err)
        {
            problems.push(e.message().to_owned());
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Error::invalid_argument(format!(
                "the simulated camera's settings: {}",
                problems.join("; ")
            )))
        }
    }
}

/// The provider of simulated cameras.
pub struct SimCameras {
    descriptor: DeviceDescriptor,
    settings: Settings,
}

impl SimCameras {
    /// The provider, its settings read as [`SimCameraSettings`].
    pub fn new() -> Result<Self> {
        let settings = Settings::typed::<SimCameraSettings>(VERSION)?;
        let descriptor = DeviceDescriptor::new(
            KIND,
            Role::Camera,
            "Simulated camera",
            settings.schema().clone(),
        )
        .blurb(
            "A camera that draws the simulated slide under the stage, through the objective \
             in place, in the instrument's light, onto a noisy Bayer sensor.",
        )
        .panel(panel()?);
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

/// Its settings' panel.
fn panel() -> Result<Panel> {
    let specimen = |label, config: SpecimenConfig| {
        serde_json::to_value(config)
            .map(|value| (label, value))
            .map_err(|e| Error::internal(format!("a specimen doesn't serialise: {e}")))
    };
    let specimens = [
        specimen("Blobs", SpecimenConfig::Blobs(BlobConfig::default()))?,
        specimen("Tissue", SpecimenConfig::Tissue(TissueConfig::default()))?,
        specimen("Clear glass", SpecimenConfig::Glass(GlassConfig::default()))?,
    ];
    let sites = |bind, label| {
        Integer::new(bind, label)
            .unit("px")
            .range(i64::from(LEAST_SITES), i64::from(MOST_SITES))
            .step(8)
    };
    Ok(Panel::new(vec![
        Group::section(
            "Sensor",
            vec![
                sites("width", "Width").into(),
                sites("height", "Height").into(),
                Number::new("pixel_um", "Pixel pitch")
                    .unit("µm")
                    .range(0.5, 50.0)
                    .into(),
                Number::new("max_fps", "Fastest full frames")
                    .unit("fps")
                    .range(0.1, 500.0)
                    .into(),
                Number::new("noise", "Noise")
                    .range(0.0, f64::from(MOST_NOISE))
                    .step(0.1)
                    .into(),
                Integer::new("seed", "Noise seed")
                    .range(0, (1 << 53) - 1)
                    .into(),
            ],
        )
        .into(),
        Group::section(
            "Slide",
            vec![
                Select::new("specimen", "Specimen", specimens).into(),
                Number::new("focus_z_um", "Stage z in focus")
                    .unit("µm")
                    .into(),
            ],
        )
        .into(),
        Group::section(
            "Objective, with no turret",
            vec![
                Number::new("magnification", "Magnification")
                    .unit("×")
                    .range(0.1, Optics::MOST_MAGNIFICATION)
                    .into(),
                Number::new("numerical_aperture", "Numerical aperture")
                    .range(0.01, 1.99)
                    .step(0.01)
                    .into(),
                Number::new("immersion_index", "Immersion index")
                    .range(1.0, 2.0)
                    .step(0.01)
                    .into(),
                Number::new("vignetting", "Vignetting")
                    .range(0.0, 1.0)
                    .step(0.01)
                    .into(),
            ],
        )
        .into(),
        Group::section(
            "Light",
            vec![
                TextField::new("light_channel", "Illumination channel").into(),
                Number::new("light_intensity", "Fullest light")
                    .unit("e⁻/ms")
                    .range(0.0, f64::from(Light::MOST_INTENSITY))
                    .into(),
                Number::new("colour_temperature_k", "Colour temperature")
                    .unit("K")
                    .range(1_000.0, 20_000.0)
                    .into(),
                Number::new("light_unevenness", "Unevenness")
                    .range(0.0, 0.5)
                    .step(0.01)
                    .into(),
            ],
        )
        .into(),
    ]))
}

impl DeviceProvider for SimCameras {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    /// A camera on the instrument's stage, which it needs; through its objective turret and
    /// in its illumination's channel where it has them. It draws nothing, and starts no
    /// thread, until it is asked for a frame.
    fn create(&self, setup: &Setup) -> Result<Device> {
        let settings: SimCameraSettings = parse(setup.settings.clone())?;
        let stage = (setup.devices.stage())
            .map_err(|e| e.context("the simulated camera draws the slide on the stage"))?
            .clone();
        let turret = setup.devices.objective().ok().cloned();
        let light = match setup.devices.illumination() {
            Ok(light) if settings.light_channel.is_empty() => {
                let first = light
                    .capabilities()
                    .channels
                    .first()
                    .map(|c| c.name.clone());
                first.map(|channel| (light.clone(), channel))
            }
            Ok(light) => Some((light.clone(), settings.light_channel.clone())),
            Err(_) => None,
        };
        let rig = Rig {
            stage,
            turret,
            light,
        };
        let camera = VirtualCamera::new(setup.clock.clone(), rig, &settings)?;
        Ok(Device::Camera(Arc::new(camera)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::VirtualCamera;
    use tetera_ext_api::devices;
    use tetera_ext_api::hal::fake::illumination::FakeIllumination;
    use tetera_ext_api::hal::fake::objective::FakeTurret;
    use tetera_ext_api::hal::fake::stage::{FakeStage, Pace};
    use tetera_ext_api::serde_json::{Value, json};
    use tetera_sim_sample::Kind;

    /// The settings `value`, an object, as a store gives them.
    fn values(value: Value) -> Values {
        match value {
            Value::Object(values) => values,
            other => panic!("not an object: {other}"),
        }
    }

    fn make(
        provider: &SimCameras,
        clock: &Arc<dyn Clock>,
        settings: Values,
        devices: &Devices,
    ) -> Result<Device> {
        provider.create(&Setup {
            clock: clock.clone(),
            settings,
            devices,
        })
    }

    #[test]
    fn the_provider_keeps_the_rules_for_devices_and_registers_as_sim_camera() {
        let provider = SimCameras::new().unwrap();
        devices::check(&provider).unwrap();
        let d = provider.descriptor();
        assert_eq!((d.kind.as_str(), d.role), (KIND, Role::Camera));
        assert_eq!(d.settings.version, VERSION);
        let mut registrar = Registrar::new();
        let about = About::new(
            "tetera.sim-camera",
            "Simulated camera",
            Version::new(0, 1, 0),
        );
        (registrar.install(&extension::from_fn(about, crate::register))).unwrap();
        assert!(registrar.devices().get(KIND).is_some());
    }

    #[test]
    fn its_settings_default_to_the_cameras_and_read_back() {
        let provider = SimCameras::new().unwrap();
        let defaults = provider.settings().schema().defaults.clone();
        let read: SimCameraSettings = parse(defaults).unwrap();
        assert_eq!(read, SimCameraSettings::default());
        read.check().unwrap();
        assert_eq!(
            (read.optics(), read.light()),
            (Optics::default(), Light::default())
        );
        let some = values(json!({"width": 640, "height": 480, "specimen": {"kind": "tissue"}}));
        let read: SimCameraSettings = parse(some).unwrap();
        assert_eq!(
            (read.width, read.height, read.specimen.kind(), read.max_fps),
            (640, 480, Kind::Tissue, 15.0)
        );
        let unknown = parse::<SimCameraSettings>(values(json!({"colour": "red"})));
        assert_eq!(unknown.unwrap_err().kind(), ErrorKind::InvalidArgument);
    }

    #[test]
    fn settings_it_cant_take_are_refused_naming_each() {
        assert!(SimCameraSettings::default().check().is_ok());
        let bad = SimCameraSettings {
            width: 100,
            height: 8_200,
            pixel_um: 0.0,
            max_fps: 0.0,
            focus_z_um: f64::NAN,
            noise: 11.0,
            numerical_aperture: 1.5,
            light_intensity: -1.0,
            ..SimCameraSettings::default()
        };
        let e = bad.check().unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        let said = e.message();
        let each = [
            "a width of 100 sites",
            "a height of 8200 sites",
            "a pitch of 0 µm",
            "a rate of 0 frames",
            "a z in focus of NaN",
            "a noise of 11",
            "NA 1.5",
            "a light of -1",
        ];
        for what in each {
            assert!(said.contains(what), "{what:?} in {said}");
        }
    }

    #[test]
    fn it_makes_a_camera_on_the_instruments_stage_through_its_turret_and_in_its_light() {
        let provider = SimCameras::new().unwrap();
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let defaults = provider.settings().schema().defaults.clone();
        let e = make(&provider, &clock, defaults.clone(), &Devices::new()).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
        assert!(e.to_string().contains("stage"), "{e}");
        let devices = Devices::new()
            .with(Device::Stage(Arc::new(FakeStage::new(
                clock.clone(),
                Pace::Instant,
            ))))
            .with(Device::Objective(Arc::new(FakeTurret::new(clock.clone()))))
            .with(Device::Illumination(Arc::new(FakeIllumination::new(
                clock.clone(),
            ))));
        let Device::Camera(camera) = make(&provider, &clock, defaults.clone(), &devices).unwrap()
        else {
            panic!("a camera")
        };
        assert!(!camera.is_streaming());
        let caps = camera.capabilities();
        assert_eq!((caps.modes[0].width, caps.modes[0].height), (1_600, 1_200));
        let sim = (camera.as_any())
            .and_then(|a| a.downcast_ref::<VirtualCamera>())
            .expect("the simulated camera");
        let truth = sim.truth().unwrap();
        assert_eq!(
            truth.optics.map(|o| o.magnification),
            Some(5.0),
            "the turret's"
        );
        let mut unlit = defaults;
        unlit.insert("light_channel".into(), json!("ultraviolet"));
        let e = make(&provider, &clock, unlit, &devices).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
    }
}
