//! The device provider `sim-stage` (ADR-0015): its settings, its panel, and the simulated
//! stage it makes on the instrument's clock.

use crate::config::{MOST_PLAY_UM, MOST_STEPS_PER_UM, VirtualAxis, VirtualStageConfig};
use crate::motion::AxisLimits;
use crate::stage::VirtualStage;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tetera_ext_api::core::units::{duration_from_ms, duration_ms};
use tetera_ext_api::hal::span::Span;
use tetera_ext_api::prelude::*;
use tetera_ext_api::ui::{Group, Number, Toggle};

/// The kind of device it provides.
pub const KIND: &str = "sim-stage";

/// The version of its settings.
pub const VERSION: u32 = 1;

/// The simulated stage's settings: each axis's travel, speed, acceleration, scale and play;
/// where it homes, and how; and where it starts. Positions are in µm, speeds in µm/s,
/// accelerations in µm/s².
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SimStageSettings {
    /// x's travel, from: its lower soft limit, µm.
    pub x_min_um: f64,
    /// x's travel, to: its upper soft limit, µm.
    pub x_max_um: f64,
    /// x's fastest speed, µm/s.
    pub x_speed_um_s: f64,
    /// x's acceleration, µm/s².
    pub x_acceleration_um_s2: f64,
    /// x's scale: its motor's steps per µm, above 0, to 1,000.
    pub x_steps_per_um: f64,
    /// The play in x's drive, µm: from 0 to 1,000.
    pub x_play_um: f64,
    /// y's travel, from, µm.
    pub y_min_um: f64,
    /// y's travel, to, µm.
    pub y_max_um: f64,
    /// y's fastest speed, µm/s.
    pub y_speed_um_s: f64,
    /// y's acceleration, µm/s².
    pub y_acceleration_um_s2: f64,
    /// y's scale: its motor's steps per µm.
    pub y_steps_per_um: f64,
    /// The play in y's drive, µm.
    pub y_play_um: f64,
    /// z's travel, from, µm: z is the focus.
    pub z_min_um: f64,
    /// z's travel, to, µm.
    pub z_max_um: f64,
    /// z's fastest speed, µm/s.
    pub z_speed_um_s: f64,
    /// z's acceleration, µm/s².
    pub z_acceleration_um_s2: f64,
    /// z's scale: its motor's steps per µm.
    pub z_steps_per_um: f64,
    /// The play in z's drive, µm.
    pub z_play_um: f64,
    /// Where homing takes it in x, µm.
    pub home_x_um: f64,
    /// Where homing takes it in y, µm.
    pub home_y_um: f64,
    /// Where homing takes it in z, µm.
    pub home_z_um: f64,
    /// How fast it seeks its home, µm/s, each axis kept to its own fastest.
    pub homing_speed_um_s: f64,
    /// How long it takes to locate its switches once there, ms: at most a minute.
    pub homing_locate_ms: f64,
    /// Where it starts in x, µm.
    pub start_x_um: f64,
    /// Where it starts in y, µm.
    pub start_y_um: f64,
    /// Where it starts in z, µm.
    pub start_z_um: f64,
    /// Whether it starts in alarm, to be homed before it moves.
    pub starts_in_alarm: bool,
}

impl Default for SimStageSettings {
    /// The simulated stage's own defaults ([`VirtualStageConfig::default`]).
    fn default() -> Self {
        Self::of(&VirtualStageConfig::default())
    }
}

impl SimStageSettings {
    /// The settings that make a stage as `config` says.
    pub fn of(config: &VirtualStageConfig) -> Self {
        let [x, y, z] = config.axes;
        Self {
            x_min_um: x.travel.min,
            x_max_um: x.travel.max,
            x_speed_um_s: x.limits.max_speed,
            x_acceleration_um_s2: x.limits.acceleration,
            x_steps_per_um: x.steps_per_um,
            x_play_um: x.play_um,
            y_min_um: y.travel.min,
            y_max_um: y.travel.max,
            y_speed_um_s: y.limits.max_speed,
            y_acceleration_um_s2: y.limits.acceleration,
            y_steps_per_um: y.steps_per_um,
            y_play_um: y.play_um,
            z_min_um: z.travel.min,
            z_max_um: z.travel.max,
            z_speed_um_s: z.limits.max_speed,
            z_acceleration_um_s2: z.limits.acceleration,
            z_steps_per_um: z.steps_per_um,
            z_play_um: z.play_um,
            home_x_um: config.home.x.um(),
            home_y_um: config.home.y.um(),
            home_z_um: config.home.z.um(),
            homing_speed_um_s: config.homing_speed,
            homing_locate_ms: duration_ms(config.homing_locate),
            start_x_um: config.start.x.um(),
            start_y_um: config.start.y.um(),
            start_z_um: config.start.z.um(),
            starts_in_alarm: config.starts_in_alarm,
        }
    }

    /// The stage they make: [`ErrorKind::InvalidArgument`] naming each setting it can't
    /// take, if it can't.
    pub fn config(&self) -> Result<VirtualStageConfig> {
        let axis = |min, max, max_speed, acceleration, steps_per_um, play_um| VirtualAxis {
            travel: Span { min, max },
            limits: AxisLimits {
                max_speed,
                acceleration,
            },
            steps_per_um,
            play_um,
        };
        let at = |x, y, z| StagePos::new(Um(x), Um(y), Um(z));
        let mut problems = Vec::new();
        let homing_locate = duration_from_ms(self.homing_locate_ms).unwrap_or_else(|e| {
            problems.push(format!("locating its switches: {}", e.message()));
            Default::default()
        });
        let config = VirtualStageConfig {
            axes: [
                axis(
                    self.x_min_um,
                    self.x_max_um,
                    self.x_speed_um_s,
                    self.x_acceleration_um_s2,
                    self.x_steps_per_um,
                    self.x_play_um,
                ),
                axis(
                    self.y_min_um,
                    self.y_max_um,
                    self.y_speed_um_s,
                    self.y_acceleration_um_s2,
                    self.y_steps_per_um,
                    self.y_play_um,
                ),
                axis(
                    self.z_min_um,
                    self.z_max_um,
                    self.z_speed_um_s,
                    self.z_acceleration_um_s2,
                    self.z_steps_per_um,
                    self.z_play_um,
                ),
            ],
            home: at(self.home_x_um, self.home_y_um, self.home_z_um),
            homing_speed: self.homing_speed_um_s,
            homing_locate,
            start: at(self.start_x_um, self.start_y_um, self.start_z_um),
            starts_in_alarm: self.starts_in_alarm,
        };
        problems.extend(config.problems());
        if problems.is_empty() {
            Ok(config)
        } else {
            Err(Error::invalid_argument(format!(
                "the simulated stage's settings: {}",
                problems.join("; ")
            )))
        }
    }
}

/// The provider of simulated stages.
pub struct SimStages {
    descriptor: DeviceDescriptor,
    settings: Settings,
}

impl SimStages {
    /// The provider, its settings read as [`SimStageSettings`].
    pub fn new() -> Result<Self> {
        let settings = Settings::typed::<SimStageSettings>(VERSION)?;
        let descriptor = DeviceDescriptor::new(
            KIND,
            Role::Stage,
            "Simulated stage",
            settings.schema().clone(),
        )
        .blurb(
            "A stage that moves as a grblHAL one does, in time: trapezoidal moves, homing, \
             soft limits, whole steps and play in its drive, with its faults on demand.",
        )
        .panel(panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

/// Its settings' panel: a section for each axis, then homing and where it starts.
fn panel() -> Panel {
    let axis = |name: &str, title: &str| {
        let bind = |what: &str| format!("{name}_{what}");
        Group::section(
            title,
            vec![
                Number::new(bind("min_um").as_str(), "Travel from")
                    .unit("µm")
                    .into(),
                Number::new(bind("max_um").as_str(), "Travel to")
                    .unit("µm")
                    .into(),
                Number::new(bind("speed_um_s").as_str(), "Fastest speed")
                    .unit("µm/s")
                    .range(1.0, 1_000_000.0)
                    .into(),
                Number::new(bind("acceleration_um_s2").as_str(), "Acceleration")
                    .unit("µm/s²")
                    .range(1.0, 100_000_000.0)
                    .into(),
                Number::new(bind("steps_per_um").as_str(), "Steps")
                    .unit("steps/µm")
                    .range(0.001, MOST_STEPS_PER_UM)
                    .into(),
                Number::new(bind("play_um").as_str(), "Play")
                    .unit("µm")
                    .range(0.0, MOST_PLAY_UM)
                    .step(0.1)
                    .into(),
            ],
        )
        .into()
    };
    let at = |prefix: &str, suffix: &str, label: &str| {
        Number::new(format!("{prefix}{suffix}").as_str(), label)
            .unit("µm")
            .into()
    };
    Panel::new(vec![
        axis("x", "X"),
        axis("y", "Y"),
        axis("z", "Z, the focus"),
        Group::section(
            "Homing",
            vec![
                at("home_", "x_um", "Home x"),
                at("home_", "y_um", "Home y"),
                at("home_", "z_um", "Home z"),
                Number::new("homing_speed_um_s", "Homing speed")
                    .unit("µm/s")
                    .range(1.0, 1_000_000.0)
                    .into(),
                Number::new("homing_locate_ms", "Locating its switches")
                    .unit("ms")
                    .range(0.0, 60_000.0)
                    .into(),
            ],
        )
        .into(),
        Group::section(
            "Start",
            vec![
                at("start_", "x_um", "Start x"),
                at("start_", "y_um", "Start y"),
                at("start_", "z_um", "Start z"),
                Toggle::new("starts_in_alarm", "Starts in alarm, to be homed").into(),
            ],
        )
        .into(),
    ])
}

impl DeviceProvider for SimStages {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    /// A simulated stage on the instrument's clock, as its settings say. It needs no other
    /// device, and starts no thread until it moves.
    fn create(&self, setup: &Setup) -> Result<Device> {
        let settings: SimStageSettings = parse(setup.settings.clone())?;
        let stage = VirtualStage::new(setup.clock.clone(), settings.config()?)?;
        Ok(Device::Stage(Arc::new(stage)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tetera_ext_api::devices;
    use tetera_ext_api::hal::stage::{Axis, StageState};

    /// The settings `value`, an object, as a store gives them.
    fn values(value: Value) -> Values {
        match value {
            Value::Object(values) => values,
            other => panic!("not an object: {other}"),
        }
    }

    fn make(provider: &SimStages, clock: &Arc<dyn Clock>, settings: Values) -> Result<Device> {
        provider.create(&Setup {
            clock: clock.clone(),
            settings,
            devices: &Devices::new(),
        })
    }

    #[test]
    fn the_provider_keeps_the_rules_for_devices_and_registers_as_sim_stage() {
        let provider = SimStages::new().unwrap();
        devices::check(&provider).unwrap();
        let d = provider.descriptor();
        assert_eq!((d.kind.as_str(), d.role), (KIND, Role::Stage));
        assert_eq!(d.settings.version, VERSION);
        let mut registrar = Registrar::new();
        let about = About::new("tetera.sim-stage", "Simulated stage", Version::new(0, 1, 0));
        (registrar.install(&extension::from_fn(about, crate::register))).unwrap();
        assert!(registrar.devices().get(KIND).is_some());
    }

    #[test]
    fn its_settings_default_to_the_stages_and_read_back() {
        let provider = SimStages::new().unwrap();
        let defaults = provider.settings().schema().defaults.clone();
        let read: SimStageSettings = parse(defaults).unwrap();
        assert_eq!(read, SimStageSettings::default());
        assert_eq!(read.config().unwrap(), VirtualStageConfig::default());
        let some = values(json!({"z_play_um": 3.0, "starts_in_alarm": true}));
        let read: SimStageSettings = parse(some).unwrap();
        let config = read.config().unwrap();
        assert_eq!(config.play(), [0.0, 0.0, 3.0]);
        assert!(config.starts_in_alarm);
        assert_eq!(config.axes[0], VirtualStageConfig::default().axes[0]);
        let unknown = parse::<SimStageSettings>(values(json!({"w_play_um": 1.0})));
        assert_eq!(unknown.unwrap_err().kind(), ErrorKind::InvalidArgument);
    }

    #[test]
    fn settings_it_cant_take_are_refused_naming_each() {
        let bad = SimStageSettings {
            x_min_um: 10.0,
            x_max_um: -10.0,
            y_speed_um_s: -1.0,
            z_steps_per_um: 0.0,
            z_play_um: 1_001.0,
            homing_speed_um_s: 0.0,
            homing_locate_ms: -5.0,
            ..SimStageSettings::default()
        };
        let e = bad.config().unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        let said = e.message();
        assert!(
            said.starts_with("the simulated stage's settings: "),
            "{said}"
        );
        for each in [
            "locating its switches: a duration must be zero or more milliseconds, not -5",
            "x: a travel from 10 to -10 µm",
            "y: a fastest speed of -1 µm/s",
            "z: 0 steps a µm",
            "z: a play of 1001 µm",
            "homing at 0 µm/s",
        ] {
            assert!(said.contains(each), "{each:?} in {said:?}");
        }
        let astray = SimStageSettings {
            home_y_um: 40_000.0,
            ..SimStageSettings::default()
        };
        let said = astray.config().unwrap_err().message().to_owned();
        assert!(said.contains("its home: y: 40000 µm is beyond"), "{said}");
        // And the provider makes no stage of them.
        let provider = SimStages::new().unwrap();
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let settings = values(json!({"x_steps_per_um": 2_000.0}));
        let Err(e) = make(&provider, &clock, settings) else {
            panic!("a stage of settings it can't take");
        };
        assert!(e.message().contains("x: 2000 steps a µm"), "{e}");
    }

    #[test]
    fn it_makes_a_simulated_stage_on_the_instruments_clock_as_its_settings_say() {
        let provider = SimStages::new().unwrap();
        let clock = ManualClock::default();
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let settings = values(json!({"x_max_um": 20_000.0, "starts_in_alarm": true}));
        let Device::Stage(stage) = make(&provider, &shared, settings).unwrap() else {
            panic!("not a stage");
        };
        let x = stage.capabilities().axis(Axis::X).unwrap().travel;
        assert_eq!((x.min, x.max), (-50_000.0, 20_000.0));
        let reading = stage.reading().unwrap();
        assert_eq!(reading.state, StageState::Alarm);
        assert_eq!(reading.at.mono, clock.now());
        // The simulation's controls reach it as its own type.
        let virtual_stage = (stage.as_any())
            .and_then(|any| any.downcast_ref::<VirtualStage>())
            .expect("the simulated stage, as its own type");
        assert!(virtual_stage.config().starts_in_alarm);
    }
}
